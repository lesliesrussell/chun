// chun-q6d
//! Installing locked packages into .chun/deps/lib, Akku-style:
//!
//! * archives are fetched (cached by sha256) and verified before extraction;
//! * each package tree is copied under the library-name prefix it implies, so
//!   files found through `include` paths (e.g. chez-srfi's `%3a1/...`) stay
//!   where the package expects them;
//! * every R6RS library also gets a copy at the path Chez derives from its
//!   name (`(srfi :1 lists)` -> `srfi/:1/lists.sls`), since Akku-style
//!   `%3a` file names are not decoded by Chez;
//! * files for other Scheme implementations (`x.guile.sls`) are not placed.
//!
//! The tree is rebuilt from scratch on every install, in lock order, so the
//! same lockfile always yields the same tree.

use super::fetch::{fetch, sha256_hex};
use super::lock::Locked;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Implementation tags Akku uses in `name.<impl>.sls`. Only chezscheme is ours.
const OTHER_IMPLS: &[&str] = &[
    "capy",
    "chibi",
    "chicken",
    "digamma",
    "gauche",
    "guile",
    "ikarus",
    "ironscheme",
    "larceny",
    "loko",
    "mosh",
    "mzscheme",
    "nmosh",
    "racket",
    "sagittarius",
    "vicare",
    "ypsilon",
];

struct Lib {
    rel: String,         // path inside the package
    name: Vec<String>,   // library name components
    chez_specific: bool, // name.chezscheme.sls
    // chun-ul5: where the file to install lives (the package, or the R7RS
    // conversion output) and, for converted R7RS libraries, the original name.
    src: PathBuf,
    r7_name: Option<String>,
}

pub fn install(state: &Path, cache: &Path, pkgs: &[Locked]) -> Result<(), String> {
    install_with_mode(state, cache, pkgs, false)
}

pub fn install_with_mode(
    state: &Path,
    cache: &Path,
    pkgs: &[Locked],
    offline: bool,
) -> Result<(), String> {
    // Check all Git sources before publishing snapshots or fetching Akku archives.
    let mut git_snapshots = pkgs
        .iter()
        .filter(|p| p.git.is_some())
        .map(|p| {
            let snapshot = super::git_cache::locked_snapshot(cache, p, offline).map_err(|e| {
                let required_by = pkgs
                    .iter()
                    .filter(|parent| parent.deps.contains(&p.name))
                    .map(|parent| parent.name.as_str())
                    .collect::<Vec<_>>();
                if required_by.is_empty() {
                    e
                } else {
                    format!("{e}\n  Required by {}", required_by.join(", "))
                }
            })?;
            Ok((p.name.as_str(), snapshot))
        })
        .collect::<Result<BTreeMap<_, _>, String>>()?;
    let deps = state.join("deps");
    let src_root = deps.join("src");
    let new_lib = deps.join("lib.new");
    let _ = fs::remove_dir_all(&src_root);
    let _ = fs::remove_dir_all(&new_lib);
    mkdir(&src_root)?;
    mkdir(&new_lib)?;
    // target path -> (package, is library file)
    let mut owners: BTreeMap<PathBuf, (String, bool)> = BTreeMap::new();
    let mut names: Vec<String> = Vec::new(); // chun-ul5: for (akku metadata)
    for (i, p) in pkgs.iter().enumerate() {
        let dir = src_root.join(i.to_string());
        let translation = src_root.join(format!("{i}~r7"));
        if let Some(git) = &p.git {
            let snapshot = git_snapshots.remove(p.name.as_str()).unwrap();
            snapshot.copy_to(&dir)?;
            snapshot.publish(cache)?;
            let root = super::git_cache::package_root(&dir, git.source.subdir.as_deref())?;
            let manifest = super::git_manifest::Manifest::read(&root, &p.url, Some(&p.name))?;
            let before = names.len();
            for (i, lib_root) in manifest.roots.iter().enumerate() {
                names.extend(place(
                    p,
                    lib_root,
                    &new_lib,
                    &translation.join(i.to_string()),
                    &mut owners,
                )?);
            }
            if names.len() == before {
                return Err(no_libraries(p));
            }
        } else {
            let bytes = archive(cache, p, offline)?;
            extract(&bytes, &p.url, &dir)
                .map_err(|e| format!("{}: cannot unpack {}: {e}", p.name, p.url))?;
            names.extend(place(p, &dir, &new_lib, &translation, &mut owners)?);
        }
    }
    write_metadata(&new_lib, &mut names, &owners)?;
    let lib = deps.join("lib");
    let _ = fs::remove_dir_all(&lib);
    fs::rename(&new_lib, &lib)
        .map_err(|e| format!("cannot move {} into place: {e}", lib.display()))?;
    Ok(())
}

pub fn remove_all(state: &Path) {
    let _ = fs::remove_dir_all(state.join("deps"));
}

fn mkdir(d: &Path) -> Result<(), String> {
    fs::create_dir_all(d).map_err(|e| format!("cannot create {}: {e}", d.display()))
}

/// The archive's bytes, from the cache or the network, verified.
fn archive(cache: &Path, p: &Locked, offline: bool) -> Result<Vec<u8>, String> {
    let dir = cache.join("akku").join("pkgs");
    let cached = dir.join(&p.sha256);
    if let Ok(b) = fs::read(&cached)
        && sha256_hex(&b) == p.sha256
    {
        return Ok(b);
    }
    if offline {
        return Err(format!(
            "{} ({}): archive missing or failed checksum verification in offline mode",
            p.name, p.url
        ));
    }
    let b = fetch(&p.url).map_err(|e| format!("{}@{}: {e}", p.name, p.version))?;
    let got = sha256_hex(&b);
    if got != p.sha256 {
        return Err(format!(
            "{}@{}: checksum mismatch for {}\n    expected sha256 {}\n    got      sha256 {got}\n  \
             hint: the archive changed upstream or the download was corrupted; nothing was installed",
            p.name, p.version, p.url, p.sha256
        ));
    }
    mkdir(&dir)?;
    let tmp = dir.join(format!("{}.tmp{}", p.sha256, std::process::id()));
    fs::write(&tmp, &b)
        .and_then(|_| fs::rename(&tmp, &cached))
        .map_err(|e| format!("cannot cache archive: {e}"))?;
    Ok(b)
}

fn extract(bytes: &[u8], url: &str, dest: &Path) -> Result<(), String> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let tar_bytes: Vec<u8> = if path.ends_with(".tar.xz") || path.ends_with(".txz") {
        let mut out = Vec::new();
        lzma_rs::xz_decompress(&mut &bytes[..], &mut out).map_err(|e| format!("xz: {e}"))?;
        out
    } else if path.ends_with(".tar.gz") || path.ends_with(".tgz") {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(bytes)
            .read_to_end(&mut out)
            .map_err(|e| format!("gzip: {e}"))?;
        out
    } else if path.ends_with(".tar") {
        bytes.to_vec()
    } else {
        return Err("unsupported archive type (want .tar.xz, .tar.gz/.tgz or .tar)".into());
    };
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    // tar's unpack_in refuses entries that would escape `dest` (absolute
    // paths, `..`). chun-3ie: links are not unpacked at all, so nothing read
    // later through the package tree (includes) can lead outside it.
    let mut ar = tar::Archive::new(&tar_bytes[..]);
    for entry in ar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let t = entry.header().entry_type();
        // Directory entries are skipped too: unpack_in creates parents with
        // normal permissions, so a read-only directory in the archive can
        // neither block its own files nor the next install's cleanup.
        if t.is_symlink() || t.is_hard_link() || t.is_dir() {
            continue;
        }
        entry.unpack_in(dest).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn walk(
    root: &Path,
    dir: &Path,
    out: &mut Vec<String>,
    follow_links: bool,
    ancestors: &mut BTreeSet<PathBuf>,
) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    // Git links were confined to the package before placement. Avoid cycles
    // while allowing files under a linked directory to keep their alias paths.
    let real = if follow_links {
        let Ok(real) = fs::canonicalize(dir) else {
            return;
        };
        if !ancestors.insert(real.clone()) {
            return;
        }
        Some(real)
    } else {
        None
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let p = entry.path();
        let kind = if follow_links {
            fs::metadata(&p).map(|m| m.file_type())
        } else {
            entry.file_type()
        };
        match kind {
            Ok(t) if t.is_dir() => walk(root, &p, out, follow_links, ancestors),
            Ok(t) if t.is_file() => out.push(
                p.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            ),
            _ => {}
        }
    }
    if let Some(real) = real {
        ancestors.remove(&real);
    }
}

/// Splits `dir/name.impl.sls` into (path parts without extension, impl tag).
fn split_lib_path(rel: &str) -> (Vec<String>, Option<String>) {
    let mut parts: Vec<String> = rel.split('/').map(str::to_string).collect();
    let file = parts.pop().unwrap_or_default();
    let stem = file.trim_end_matches(".sls").trim_end_matches(".sld");
    let (base, tag) = match stem.rsplit_once('.') {
        Some((b, t)) if t == "chezscheme" || OTHER_IMPLS.contains(&t) => {
            (b.to_string(), Some(t.to_string()))
        }
        _ => (stem.to_string(), None),
    };
    parts.push(base);
    (parts, tag)
}

/// Percent-decoding as Akku encodes file names (`%3a` -> `:`).
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && b[i + 1].is_ascii_hexdigit()
            && b[i + 2].is_ascii_hexdigit()
        {
            let hex = |c: u8| (c as char).to_digit(16).unwrap() as u8;
            out.push(hex(b[i + 1]) * 16 + hex(b[i + 2]));
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Places one package; returns the Scheme spelling of every library it
/// installed (for `(akku metadata)`).
fn place(
    p: &Locked,
    dir: &Path,
    lib: &Path,
    translation: &Path,
    owners: &mut BTreeMap<PathBuf, (String, bool)>,
) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    walk(dir, dir, &mut files, p.git.is_some(), &mut BTreeSet::new());
    let candidates: Vec<&String> = files
        .iter()
        .filter(|f| f.ends_with(".sls") || f.ends_with(".sld"))
        .collect();
    let (libs, r7) = scan(p, dir, &candidates)?;
    let ours_tag = |rel: &str| {
        split_lib_path(rel)
            .1
            .as_deref()
            .is_none_or(|t| t == "chezscheme")
    };
    let mut ours: Vec<&Lib> = libs.iter().filter(|l| ours_tag(&l.rel)).collect();
    // chun-ul5: R7RS libraries are converted to R6RS (an R6RS library of the
    // same name in the package wins, as it was written for R6RS systems).
    let r7_ours: Vec<&String> = r7.iter().filter(|r| ours_tag(r)).collect();
    let converted = translate(p, dir, translation, &r7_ours)?;
    for l in &converted {
        if !ours.iter().any(|o| o.name == l.name) {
            ours.push(l);
        }
    }
    // chun-icx: library names come from the package and become paths, so
    // every component must be a plain file name (no `/`, `..`, absolute).
    for l in &ours {
        if let Some(bad) = l.name.iter().find(|c| !safe_component(c)) {
            return Err(format!(
                "{}@{}: library name in {} has a component that is not a plain file name: {bad:?}\n  \
                 hint: refusing to install a package whose library names would write outside .chun/deps",
                p.name, p.version, l.rel
            ));
        }
    }
    if ours.is_empty() && p.git.is_none() {
        return Err(no_libraries(p));
    }

    // 1. Copy the package tree under each prefix its library paths imply.
    let mut trees: BTreeMap<(String, Vec<String>), ()> = BTreeMap::new();
    for l in ours.iter().filter(|l| l.r7_name.is_none()) {
        let (parts, _) = split_lib_path(&l.rel);
        let decoded: Vec<String> = parts.iter().map(|x| decode(x)).collect();
        let mut k = 0;
        while k < decoded.len()
            && k < l.name.len()
            && decoded[decoded.len() - 1 - k] == l.name[l.name.len() - 1 - k]
        {
            k += 1;
        }
        if k == 0 {
            continue;
        }
        let root = parts[..parts.len() - k].join("/");
        let offset = l.name[..l.name.len() - k].to_vec();
        trees.insert((root, offset), ());
    }
    let lib_rels: std::collections::BTreeSet<&str> = libs.iter().map(|l| l.rel.as_str()).collect();
    for (root, offset) in trees.keys() {
        let prefix = if root.is_empty() {
            String::new()
        } else {
            format!("{root}/")
        };
        let mut dst = lib.to_path_buf();
        for o in offset {
            dst.push(o);
        }
        // chun-icx: files for other implementations are not placed at all.
        let other_impl =
            |f: &str| f.ends_with(".sls") && split_lib_path(f).1.is_some_and(|t| t != "chezscheme");
        for f in files
            .iter()
            .filter(|f| f.starts_with(&prefix) && !other_impl(f))
        {
            let target = dst.join(&f[prefix.len()..]);
            inside(lib, &target)?;
            copy(
                p,
                &dir.join(f),
                &target,
                lib_rels.contains(f.as_str()),
                owners,
            )?;
        }
    }

    // 2. Make every library reachable at the path Chez computes from its name.
    for l in &ours {
        let mut target = lib.to_path_buf();
        for c in &l.name[..l.name.len() - 1] {
            target.push(c);
        }
        let ext = if l.chez_specific {
            ".chezscheme.sls"
        } else {
            ".sls"
        };
        target.push(format!("{}{ext}", l.name[l.name.len() - 1]));
        inside(lib, &target)?;
        copy(p, &l.src.join(&l.rel), &target, true, owners)?;
    }
    Ok(ours
        .iter()
        .map(|l| l.r7_name.clone().unwrap_or_else(|| scheme_name(&l.name)))
        .collect())
}

fn no_libraries(p: &Locked) -> String {
    format!(
        "{}@{} contains no R6RS or R7RS libraries chun can install",
        p.name, p.version
    )
}

/// chun-ul5: `(a b c)` written as R6RS identifiers: characters outside the
/// plain identifier set become `\xHH;` escapes (the file may be read in
/// `#!r6rs` mode, which has no `|symbol|` syntax).
fn scheme_name(parts: &[String]) -> String {
    let sym = |c: &str| -> String {
        let mut out = String::new();
        for (i, ch) in c.chars().enumerate() {
            let plain = ch.is_ascii_alphabetic()
                || "!$%&*/:<=>?^_~".contains(ch)
                || (i > 0 && (ch.is_ascii_digit() || "+-.@".contains(ch)));
            if plain {
                out.push(ch);
            } else {
                out.push_str(&format!("\\x{:X};", ch as u32));
            }
        }
        out
    };
    let syms: Vec<String> = parts.iter().map(|c| sym(c)).collect();
    format!("({})", syms.join(" "))
}

/// chun-ul5: Akku generates `(akku metadata)` for every install, and the
/// akku-r7rs runtime imports it. Library-level includes are inlined when chun
/// converts R7RS libraries, so `installed-assets` is empty.
fn write_metadata(
    lib: &Path,
    names: &mut Vec<String>,
    owners: &BTreeMap<PathBuf, (String, bool)>,
) -> Result<(), String> {
    let target = lib.join("akku").join("metadata.sls");
    // chun-3ie: any akku/metadata.* (e.g. .chezscheme.sls, which Chez would
    // prefer) from a package would shadow or replace the generated library.
    let shadow = owners.iter().find(|(path, _)| {
        path.parent() == Some(lib.join("akku").as_path())
            && path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("metadata."))
    });
    if let Some((path, (owner, _))) = shadow {
        return Err(format!(
            "package `{owner}` provides {}, which would replace the (akku metadata) library chun generates\n  hint: remove `{owner}` from chun.toml",
            path.display()
        ));
    }
    names.sort();
    names.dedup();
    let text = format!(
        ";; Generated by chun; do not edit.\n\
         (library (akku metadata)\n  \
         (export main-package-name main-package-version installed-libraries installed-assets)\n  \
         (import (only (rnrs) define quote))\n  \
         (define main-package-name #f)\n  \
         (define main-package-version #f)\n  \
         (define installed-libraries '({}))\n  \
         (define installed-assets '()))\n",
        names.join("\n    ")
    );
    mkdir(&lib.join("akku"))?;
    fs::write(&target, text).map_err(|e| format!("cannot write {}: {e}", target.display()))
}

/// chun-ul5: converts R7RS `define-library` files with the driver. A file
/// that cannot be converted is skipped with a warning naming it (packages
/// often carry tests or files for other systems); if that leaves the package
/// with no libraries at all, `place` fails.
fn translate(p: &Locked, dir: &Path, out_dir: &Path, rels: &[&String]) -> Result<Vec<Lib>, String> {
    if rels.is_empty() {
        return Ok(vec![]);
    }
    let exe = std::env::current_exe().map_err(|e| format!("cannot locate chun: {e}"))?;
    let mut libs = Vec::new();
    for chunk in rels.chunks(200) {
        let out = Command::new(&exe)
            .args(["__driver", "r7-translate", "--"])
            .arg(dir)
            .arg(out_dir)
            .args(chunk.iter().map(|s| s.as_str()))
            .output()
            .map_err(|e| format!("converting R7RS libraries in {}: {e}", dir.display()))?;
        if !out.status.success() {
            return Err(format!(
                "converting R7RS libraries in {} failed:\n{}",
                dir.display(),
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let f: Vec<&str> = line.split('\t').collect();
            match f.as_slice() {
                ["R", rel, orig, name @ ..] if !name.is_empty() => {
                    let (_, tag) = split_lib_path(rel);
                    let out_rel = format!("{rel}.sls"); // chun-3ie: as the driver writes it
                    libs.push(Lib {
                        rel: out_rel,
                        name: name.iter().map(|s| s.to_string()).collect(),
                        chez_specific: tag.is_some(),
                        src: out_dir.to_path_buf(),
                        r7_name: Some(orig.to_string()),
                    })
                }
                ["E", rel, msg @ ..] => eprintln!(
                    "warning: {}@{}: skipped R7RS library {rel}: {}",
                    p.name,
                    p.version,
                    msg.join(" ")
                ),
                _ => {}
            }
        }
    }
    Ok(libs)
}

/// chun-icx: a library-name component usable as one path segment.
fn safe_component(c: &str) -> bool {
    !c.is_empty() && c != "." && c != ".." && !c.contains(['/', '\\', '\0'])
}

/// chun-icx: defense in depth: `target` must stay lexically inside `root`.
fn inside(root: &Path, target: &Path) -> Result<(), String> {
    let ok = target.strip_prefix(root).is_ok_and(|r| {
        r.components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    });
    if ok {
        Ok(())
    } else {
        Err(format!(
            "refusing to write {} outside {}",
            target.display(),
            root.display()
        ))
    }
}

fn copy(
    p: &Locked,
    from: &Path,
    to: &Path,
    is_lib: bool,
    owners: &mut BTreeMap<PathBuf, (String, bool)>,
) -> Result<(), String> {
    let bytes = fs::read(from).map_err(|e| format!("cannot read {}: {e}", from.display()))?;
    if let Some((owner, owner_lib)) = owners.get(to) {
        if fs::read(to).is_ok_and(|cur| cur == bytes) {
            return Ok(());
        }
        if owner == &p.name {
            // Same package placing the same path twice (tree copy + name copy).
            if !is_lib {
                return Ok(());
            }
        } else if is_lib || *owner_lib {
            return Err(format!(
                "packages `{owner}` and `{}` both provide {}\n  hint: remove one of them from chun.toml",
                p.name,
                to.display()
            ));
        } else {
            // Two packages ship the same non-library file (README, LICENSE...).
            // First in lock order wins, deterministically.
            return Ok(());
        }
    }
    if let Some(d) = to.parent() {
        mkdir(d)?;
    }
    fs::write(to, &bytes).map_err(|e| format!("cannot write {}: {e}", to.display()))?;
    owners.insert(to.to_path_buf(), (p.name.clone(), is_lib));
    Ok(())
}

/// Asks Chez to read each candidate's first form. Returns R6RS libraries and
/// the R7RS `define-library` files.
fn scan(p: &Locked, dir: &Path, rels: &[&String]) -> Result<(Vec<Lib>, Vec<String>), String> {
    if rels.is_empty() {
        return Ok((vec![], vec![]));
    }
    let exe = std::env::current_exe().map_err(|e| format!("cannot locate chun: {e}"))?;
    let mut libs = Vec::new();
    let mut r7 = Vec::new();
    for chunk in rels.chunks(500) {
        let out = Command::new(&exe)
            .args(["__driver", "scan-libs", "--"])
            .arg(dir)
            .args(chunk.iter().map(|s| s.as_str()))
            .output()
            .map_err(|e| format!("scanning {}: {e}", dir.display()))?;
        if !out.status.success() {
            return Err(format!(
                "scanning {} failed:\n{}",
                dir.display(),
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let f: Vec<&str> = line.split('\t').collect();
            match f.as_slice() {
                ["L", rel, name @ ..] if !name.is_empty() => libs.push(Lib {
                    rel: rel.to_string(),
                    name: name.iter().map(|s| s.to_string()).collect(),
                    chez_specific: rel.ends_with(".chezscheme.sls"),
                    src: dir.to_path_buf(),
                    r7_name: None,
                }),
                ["R7", rel] => r7.push(rel.to_string()),
                // chun-3ie
                ["E", rel, msg @ ..] => eprintln!(
                    "warning: {}@{}: skipped {rel}: {}",
                    p.name,
                    p.version,
                    msg.join(" ")
                ),
                _ => {}
            }
        }
    }
    libs.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok((libs, r7))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scheme_names_are_r6rs_identifiers() {
        let n = |v: &[&str]| scheme_name(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(n(&["srfi", ":1", "lists"]), "(srfi :1 lists)");
        assert_eq!(n(&["a b", "2x", "-"]), "(a\\x20;b \\x32;x \\x2D;)");
    }

    #[test]
    fn decoding_and_splitting() {
        assert_eq!(decode("%3a1"), ":1");
        assert_eq!(decode("100%"), "100%");
        assert_eq!(
            split_lib_path("%3a1/lists.sls"),
            (vec!["%3a1".into(), "lists".into()], None)
        );
        assert_eq!(
            split_lib_path("a/b.guile.sls"),
            (vec!["a".into(), "b".into()], Some("guile".into()))
        );
        assert_eq!(
            split_lib_path("a/b.chezscheme.sls").1,
            Some("chezscheme".into())
        );
        assert_eq!(
            split_lib_path("a/b.c.sls").0,
            vec!["a".to_string(), "b.c".into()]
        );
    }
}

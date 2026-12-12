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
use std::collections::BTreeMap;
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
}

pub fn install(state: &Path, cache: &Path, pkgs: &[Locked]) -> Result<(), String> {
    let deps = state.join("deps");
    let src_root = deps.join("src");
    let new_lib = deps.join("lib.new");
    let _ = fs::remove_dir_all(&src_root);
    let _ = fs::remove_dir_all(&new_lib);
    mkdir(&src_root)?;
    mkdir(&new_lib)?;
    // target path -> (package, is library file)
    let mut owners: BTreeMap<PathBuf, (String, bool)> = BTreeMap::new();
    for p in pkgs {
        let bytes = archive(cache, p)?;
        let dir = src_root.join(dir_name(p));
        extract(&bytes, &p.url, &dir)
            .map_err(|e| format!("{}: cannot unpack {}: {e}", p.name, p.url))?;
        place(p, &dir, &new_lib, &mut owners)?;
    }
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

fn dir_name(p: &Locked) -> String {
    let safe: String = p
        .name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("{}@{}", safe.trim_matches('-'), p.version)
}

/// The archive's bytes, from the cache or the network, verified.
fn archive(cache: &Path, p: &Locked) -> Result<Vec<u8>, String> {
    let dir = cache.join("akku").join("pkgs");
    let cached = dir.join(&p.sha256);
    if let Ok(b) = fs::read(&cached)
        && sha256_hex(&b) == p.sha256
    {
        return Ok(b);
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
    // tar's unpack refuses entries that would escape `dest` (absolute paths, `..`).
    tar::Archive::new(&tar_bytes[..])
        .unpack(dest)
        .map_err(|e| e.to_string())
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut es: Vec<_> = rd.flatten().collect();
    es.sort_by_key(|e| e.file_name());
    for e in es {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(root, &p, out),
            Ok(t) if t.is_file() => out.push(
                p.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            ),
            _ => {} // symlinks inside packages are ignored
        }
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

fn place(
    p: &Locked,
    dir: &Path,
    lib: &Path,
    owners: &mut BTreeMap<PathBuf, (String, bool)>,
) -> Result<(), String> {
    let mut files = Vec::new();
    walk(dir, dir, &mut files);
    let candidates: Vec<&String> = files
        .iter()
        .filter(|f| f.ends_with(".sls") || f.ends_with(".sld"))
        .collect();
    let (libs, r7) = scan(dir, &candidates)?;
    let mut ours: Vec<&Lib> = Vec::new();
    for l in &libs {
        let (_, tag) = split_lib_path(&l.rel);
        if tag.as_deref().is_none_or(|t| t == "chezscheme") {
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
    if ours.is_empty() {
        return Err(if r7 > 0 {
            format!(
                "{}@{} provides only R7RS libraries (define-library); chun currently installs R6RS packages\n  \
                 hint: see DECISIONS.md (R7RS support is an open item)",
                p.name, p.version
            )
        } else {
            format!(
                "{}@{} contains no R6RS libraries chun can install",
                p.name, p.version
            )
        });
    }

    // 1. Copy the package tree under each prefix its library paths imply.
    let mut trees: BTreeMap<(String, Vec<String>), ()> = BTreeMap::new();
    for l in &ours {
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
        copy(p, &dir.join(&l.rel), &target, true, owners)?;
    }
    Ok(())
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
/// the number of R7RS `define-library` files.
fn scan(dir: &Path, rels: &[&String]) -> Result<(Vec<Lib>, usize), String> {
    if rels.is_empty() {
        return Ok((vec![], 0));
    }
    let exe = std::env::current_exe().map_err(|e| format!("cannot locate chun: {e}"))?;
    let mut libs = Vec::new();
    let mut r7 = 0;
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
                }),
                ["R7", _] => r7 += 1,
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

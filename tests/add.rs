// chun-q6d
//! Outcome 3: `chun add` resolves from an Akku-format index, writes a
//! deterministic lockfile, and installs a deterministic tree. Uses a local
//! fixture registry (file:// URLs), so no network is needed.
mod common;
use common::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

fn tarball(files: &[(&str, &str)]) -> Vec<u8> {
    let mut b = tar::Builder::new(Vec::new());
    for (path, body) in files {
        let mut h = tar::Header::new_gnu();
        h.set_size(body.len() as u64);
        h.set_mode(0o644);
        h.set_mtime(0);
        h.set_cksum();
        b.append_data(&mut h, path, body.as_bytes()).unwrap();
    }
    b.into_inner().unwrap()
}

fn gz(t: Vec<u8>) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(&t).unwrap();
    e.finish().unwrap()
}

fn xz(t: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    lzma_rs::xz_compress(&mut &t[..], &mut out).unwrap();
    out
}

fn hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

struct Pkg<'a> {
    name: &'a str,
    version: &'a str,
    archive: Vec<u8>,
    ext: &'a str,
    deps: &'a [(&'a str, &'a str)],
    bad_sum: bool,
}

fn alpha(v: &str) -> Pkg<'static> {
    let src = format!(
        "(library (alpha core) (export alpha-version) (import (chezscheme)) (define alpha-version \"{v}\"))"
    );
    Pkg {
        name: "alpha",
        version: Box::leak(v.to_string().into_boxed_str()),
        archive: gz(tarball(&[("alpha/core.sls", &src)])),
        ext: "tgz",
        deps: &[],
        bad_sum: false,
    }
}

/// Writes archives + an Akku-format index under <sandbox>/registry. Returns
/// the index path.
fn registry(s: &Sandbox, pkgs: &[Pkg]) -> String {
    let dir = s.path("registry");
    std::fs::create_dir_all(&dir).unwrap();
    let mut by: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for p in pkgs {
        let file = dir.join(format!("{}_{}.{}", p.name, p.version, p.ext));
        std::fs::write(&file, &p.archive).unwrap();
        let sum = if p.bad_sum {
            "0".repeat(64)
        } else {
            hex(&p.archive)
        };
        let deps: String = p
            .deps
            .iter()
            .map(|(n, r)| format!(" (\"{n}\" \"{r}\")"))
            .collect();
        by.entry(p.name).or_default().push(format!(
            "((version \"{}\") (synopsis \"fixture\") (lock (location (url \"file://{}\")) (content (sha256 \"{sum}\"))) (depends{deps}))",
            p.version,
            file.display()
        ));
    }
    let mut idx = String::from("#!r6rs ; fixture\n(import (akku format index))\n");
    for (n, vs) in by {
        idx += &format!("(package (name \"{n}\") (versions {}))\n", vs.join(" "));
    }
    let path = dir.join("Akku-index.scm");
    std::fs::write(&path, idx).unwrap();
    path.display().to_string()
}

fn fixture(s: &Sandbox) -> String {
    let beta_util = "#!r6rs\n(library (beta :7 util) (export beta-util) (import (chezscheme) (alpha core))\n  (define (beta-util) (string-append \"beta+\" alpha-version)))";
    let beta_guile = "(library (beta :7 util) (export beta-util) (import (rnrs)) (define (beta-util) \"guile\"))";
    let gamma = "(define-library (gamma) (export g) (import (scheme base)) (begin (define g 1)))";
    let delta = |v: &'static str| Pkg {
        name: "delta",
        version: v,
        archive: gz(tarball(&[(
            "delta.sls",
            "(library (delta) (export d) (import (chezscheme)) (define d 1))",
        )])),
        ext: "tar.gz",
        deps: &[],
        bad_sum: false,
    };
    registry(
        s,
        &[
            alpha("1.0.0"),
            alpha("1.1.0"),
            alpha("2.0.0"),
            Pkg {
                name: "beta",
                version: "0.3.0",
                archive: xz(tarball(&[
                    ("%3a7/util.sls", beta_util),
                    ("%3a7/util.guile.sls", beta_guile),
                    ("%3a7/data.scm", "data"),
                    ("README", "beta"),
                ])),
                ext: "tar.xz",
                deps: &[("alpha", "^1.0.0")],
                bad_sum: false,
            },
            Pkg {
                name: "gamma",
                version: "1.0.0",
                archive: gz(tarball(&[("gamma.sld", gamma)])),
                ext: "tgz",
                deps: &[],
                bad_sum: false,
            },
            Pkg {
                name: "badsum",
                version: "1.0.0",
                archive: alpha("9.9.9").archive,
                ext: "tgz",
                deps: &[],
                bad_sum: true,
            },
            delta("0.0.0-akku.5"),
            delta("0.0.0-akku.12"),
        ],
    )
}

fn add(s: &Sandbox, cwd: &str, index: &str, args: &[&str]) -> std::process::Output {
    let mut a = vec!["add"];
    a.extend_from_slice(args);
    s.cmd_env(chun(), cwd, &a, &[("CHUN_AKKU_INDEX", index)])
}

fn read(s: &Sandbox, rel: &str) -> String {
    std::fs::read_to_string(s.path(rel)).unwrap()
}

/// Every file under `dir` with a hash of its content, sorted.
fn tree(dir: &Path) -> Vec<(String, String)> {
    fn go(root: &Path, d: &Path, out: &mut Vec<(String, String)>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                go(root, &p, out)
            } else {
                out.push((
                    p.strip_prefix(root).unwrap().display().to_string(),
                    hex(&std::fs::read(&p).unwrap()),
                ));
            }
        }
    }
    let mut v = vec![];
    go(dir, dir, &mut v);
    v.sort();
    v
}

#[test]
fn add_resolves_installs_runs_and_builds() {
    let s = Sandbox::new("add");
    let idx = fixture(&s);
    ok(&s.chun(".", &["init", "demo"]));
    let out = ok(&add(&s, "demo", &idx, &["beta"]));
    assert!(out.contains("added beta ^0.3.0"), "{out}");
    assert!(read(&s, "demo/chun.toml").contains("beta = \"^0.3.0\""));
    let lock = read(&s, "demo/chun.lock");
    // alpha: highest version allowed by beta's ^1.0.0, not the newer 2.0.0.
    assert!(
        lock.contains("name = \"alpha\"\nversion = \"1.1.0\""),
        "{lock}"
    );
    assert!(
        lock.contains("name = \"beta\"\nversion = \"0.3.0\""),
        "{lock}"
    );
    assert!(lock.contains("dependencies = [\"alpha\"]"), "{lock}");
    // Akku layout: tree kept (include assets stay), plus the Chez-name copy.
    assert!(s.path("demo/.chun/deps/lib/beta/%3a7/data.scm").is_file());
    assert!(s.path("demo/.chun/deps/lib/beta/:7/util.sls").is_file());
    assert!(
        !s.path("demo/.chun/deps/lib/beta/:7/util.guile.sls")
            .exists()
    );
    s.write(
        "demo/src/main.ss",
        "(import (chezscheme) (beta :7 util))\n(display (beta-util))\n",
    );
    assert_eq!(ok(&s.chun("demo", &["run"])), "beta+1.1.0");
    ok(&s.chun("demo", &["build"]));
    let exe = s.path("demo/build/demo");
    assert_eq!(ok(&s.cmd(exe.to_str().unwrap(), ".", &[])), "beta+1.1.0");
}

#[test]
fn same_manifest_gives_identical_lockfile_and_tree() {
    let s = Sandbox::new("determinism");
    let idx = fixture(&s);
    for d in ["one", "two"] {
        ok(&s.chun(".", &["init", d]));
    }
    ok(&add(&s, "one", &idx, &["beta", "delta"]));
    ok(&add(&s, "two", &idx, &["delta"]));
    ok(&add(&s, "two", &idx, &["beta"]));
    let manifest =
        |d: &str| read(&s, &format!("{d}/chun.toml")).replace("name = \"two\"", "name = \"one\"");
    assert_eq!(manifest("one"), manifest("two"));
    assert_eq!(read(&s, "one/chun.lock"), read(&s, "two/chun.lock"));
    assert_eq!(
        tree(&s.path("one/.chun/deps/lib")),
        tree(&s.path("two/.chun/deps/lib"))
    );
    // Re-installing from scratch reproduces the same tree and lockfile.
    let before = (
        read(&s, "one/chun.lock"),
        tree(&s.path("one/.chun/deps/lib")),
    );
    std::fs::remove_dir_all(s.path("one/.chun")).unwrap();
    ok(&s.cmd_env(chun(), "one", &["install"], &[("CHUN_AKKU_INDEX", &idx)]));
    assert_eq!(
        before,
        (
            read(&s, "one/chun.lock"),
            tree(&s.path("one/.chun/deps/lib"))
        )
    );
}

#[test]
fn install_uses_lock_without_index_and_keeps_pins() {
    let s = Sandbox::new("lockpins");
    let idx = fixture(&s);
    ok(&s.chun(".", &["init", "demo"]));
    ok(&add(&s, "demo", &idx, &["beta"]));
    std::fs::remove_dir_all(s.path("demo/.chun")).unwrap();
    // The index is unreachable: install must work from chun.lock alone.
    let o = s.cmd_env(
        chun(),
        "demo",
        &["install"],
        &[("CHUN_AKKU_INDEX", "/nonexistent/index.scm")],
    );
    assert!(ok(&o).contains("from chun.lock"));
    // A newer alpha 1.2.0 appears; adding another package keeps alpha pinned.
    let mut pkgs_idx = std::fs::read_to_string(&idx).unwrap();
    let a12 = alpha("1.2.0");
    let f = s.path("registry/alpha_1.2.0.tgz");
    std::fs::write(&f, &a12.archive).unwrap();
    pkgs_idx = pkgs_idx.replacen(
        "(package (name \"alpha\") (versions ",
        &format!(
            "(package (name \"alpha\") (versions ((version \"1.2.0\") (lock (location (url \"file://{}\")) (content (sha256 \"{}\"))) (depends)) ",
            f.display(),
            hex(&a12.archive)
        ),
        1,
    );
    std::fs::write(&idx, pkgs_idx).unwrap();
    ok(&add(&s, "demo", &idx, &["delta"]));
    assert!(read(&s, "demo/chun.lock").contains("name = \"alpha\"\nversion = \"1.1.0\""));
}

#[test]
fn conflicts_and_bad_packages_fail_loudly_without_side_effects() {
    let s = Sandbox::new("addfail");
    let idx = fixture(&s);
    ok(&s.chun(".", &["init", "demo"]));
    ok(&add(&s, "demo", &idx, &["alpha@^2.0.0"]));
    let manifest = read(&s, "demo/chun.toml");
    let lock = read(&s, "demo/chun.lock");

    let o = add(&s, "demo", &idx, &["beta"]);
    assert_eq!(o.status.code(), Some(1));
    let e = stderr(&o);
    assert!(
        e.contains("no version of `alpha` satisfies")
            && e.contains("^2.0.0")
            && e.contains("^1.0.0  (required by beta)"),
        "{e}"
    );

    let o = add(&s, "demo", &idx, &["gamma"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("only R7RS libraries"), "{}", stderr(&o));

    let o = add(&s, "demo", &idx, &["badsum"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("checksum mismatch"), "{}", stderr(&o));

    let o = add(&s, "demo", &idx, &["alph"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("not in the akku index") && stderr(&o).contains("did you mean: alpha"),
        "{}",
        stderr(&o)
    );

    assert_eq!(
        read(&s, "demo/chun.toml"),
        manifest,
        "manifest changed by a failed add"
    );
    assert_eq!(
        read(&s, "demo/chun.lock"),
        lock,
        "lockfile changed by a failed add"
    );
}

#[test]
fn latest_of_prerelease_only_package_compares_numerically() {
    let s = Sandbox::new("prerel");
    let idx = fixture(&s);
    ok(&s.chun(".", &["init", "demo"]));
    assert!(ok(&add(&s, "demo", &idx, &["delta"])).contains("added delta ^0.0.0-akku.12"));
}

/// Real Akku archive over the network. Run with `just test-network`.
#[test]
#[ignore = "needs network"]
fn real_akku_chez_srfi() {
    let s = Sandbox::new("realakku");
    ok(&s.chun(".", &["init", "demo"]));
    ok(&s.chun("demo", &["add", "chez-srfi"]));
    s.write(
        "demo/src/main.ss",
        "(import (chezscheme) (only (srfi :1 lists) fold) (only (srfi :13 strings) string-pad))\n(display (list (fold + 0 '(1 2 3)) (string-pad \"7\" 3 #\\0)))\n",
    );
    assert_eq!(ok(&s.chun("demo", &["run"])), "(6 007)");
    ok(&s.chun("demo", &["build"]));
    assert_eq!(
        ok(&s.cmd(s.path("demo/build/demo").to_str().unwrap(), ".", &[])),
        "(6 007)"
    );
}

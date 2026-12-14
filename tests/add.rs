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
        // chun-3ie: a body "<rodir>" makes a read-only directory entry.
        if *body == "<rodir>" {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(tar::EntryType::Directory);
            h.set_size(0);
            h.set_mode(0o555);
            h.set_mtime(0);
            h.set_cksum();
            b.append_data(&mut h, path, &[][..]).unwrap();
            continue;
        }
        // chun-3ie: a body "->TARGET" makes a symlink entry.
        if let Some(target) = body.strip_prefix("->") {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(tar::EntryType::Symlink);
            h.set_size(0);
            h.set_mode(0o777);
            h.set_mtime(0);
            b.append_link(&mut h, path, target).unwrap();
            continue;
        }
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

// chun-6gw: fixture indexes are signed like Akku's, with a test key that
// tests trust through CHUN_AKKU_KEY.
fn fixture_key(which: &str) -> String {
    format!(
        "{}/tests/fixtures/test-{which}.pub.gpg",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn sign(data: &[u8], which: &str) -> Vec<u8> {
    sign_with(data, which, None)
}

/// chun-3ie: signs with the primary key, or with secret subkey `sub`.
fn sign_with(data: &[u8], which: &str, sub: Option<usize>) -> Vec<u8> {
    use pgp::composed::{Deserializable, SignedSecretKey, StandaloneSignature};
    use pgp::crypto::hash::HashAlgorithm;
    use pgp::packet::{SignatureConfig, SignatureType, Subpacket, SubpacketData};
    use pgp::ser::Serialize;
    use pgp::types::{KeyDetails, Password, SecretKeyTrait};
    let path = format!(
        "{}/tests/fixtures/test-{which}.sec.gpg",
        env!("CARGO_MANIFEST_DIR")
    );
    let key = SignedSecretKey::from_bytes(&std::fs::read(path).unwrap()[..]).unwrap();
    fn sign_by<K: SecretKeyTrait + KeyDetails>(k: &K, data: &[u8]) -> pgp::packet::Signature {
        let mut cfg =
            SignatureConfig::v4(SignatureType::Binary, k.algorithm(), HashAlgorithm::Sha256);
        cfg.hashed_subpackets = vec![
            Subpacket::regular(SubpacketData::SignatureCreationTime(
                chrono::SubsecRound::trunc_subsecs(chrono::Utc::now(), 0),
            ))
            .unwrap(),
            Subpacket::regular(SubpacketData::IssuerFingerprint(k.fingerprint())).unwrap(),
        ];
        cfg.sign(k, &Password::empty(), data).unwrap()
    }
    let sig = match sub {
        None => sign_by(&key.primary_key, data),
        Some(i) => sign_by(&key.secret_subkeys[i].key, data),
    };
    StandaloneSignature::new(sig).to_bytes().unwrap()
}

/// Writes the detached signature where chun looks for it.
fn write_sig(index_path: &Path, which: &str) {
    use sha1::{Digest, Sha1};
    let data = std::fs::read(index_path).unwrap();
    let h: String = Sha1::digest(&data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let dir = index_path.parent().unwrap().join("by-sha1").join(&h[..2]);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{h}.sig")), sign(&data, which)).unwrap();
}

fn akku_env(index: &str) -> [(&'static str, String); 2] {
    [
        ("CHUN_AKKU_INDEX", index.to_string()),
        ("CHUN_AKKU_KEY", fixture_key("trusted")),
    ]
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
        let file = dir.join(format!(
            "{}_{}.{}",
            p.name,
            p.version.replace(['/', '+'], "_"),
            p.ext
        ));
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
    write_sig(&path, "trusted");
    path.display().to_string()
}

fn fixture(s: &Sandbox) -> String {
    let beta_util = "#!r6rs\n(library (beta :7 util) (export beta-util) (import (chezscheme) (alpha core))\n  (define (beta-util) (string-append \"beta+\" alpha-version)))";
    let beta_guile = "(library (beta :7 util) (export beta-util) (import (rnrs)) (define (beta-util) \"guile\"))";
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
                archive: gz(tarball(&[("README", "no libraries here")])),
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
    let env = akku_env(index);
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    s.cmd_env(chun(), cwd, &a, &env)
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
    write_sig(Path::new(&idx), "trusted");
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
    assert!(
        stderr(&o).contains("contains no R6RS or R7RS libraries"),
        "{}",
        stderr(&o)
    );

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

// chun-ul5: a real snow-fort R7RS package, through akku-r7rs.
#[test]
#[ignore = "needs network"]
fn real_akku_r7rs_package() {
    let s = Sandbox::new("realr7");
    ok(&s.chun(".", &["init", "demo"]));
    ok(&s.chun("demo", &["add", "(arvyy mustache)@1.0.2"]));
    s.write(
        "demo/src/main.ss",
        "(import (scheme base) (arvyy mustache))\n(execute (compile \"Hi {{n}} {{#xs}}<{{.}}>{{/xs}}\") '((n . \"R7\") (xs . #(\"a\" \"b\"))) (current-output-port))\n",
    );
    assert_eq!(ok(&s.chun("demo", &["run"])), "Hi R7 <a><b>");
    ok(&s.chun("demo", &["build"]));
    assert_eq!(
        ok(&s.cmd(s.path("demo/build/demo").to_str().unwrap(), ".", &[])),
        "Hi R7 <a><b>"
    );
}

// ---- chun-icx: regression tests for the independent review ----

fn simple(
    name: &'static str,
    version: &'static str,
    deps: &'static [(&'static str, &'static str)],
) -> Pkg<'static> {
    let src = format!(
        "(library ({name}) (export v) (import (chezscheme)) (define v \"{name}@{version}\"))"
    );
    let file = Box::leak(format!("{name}.sls").into_boxed_str());
    Pkg {
        name,
        version,
        archive: gz(tarball(&[(file, &src)])),
        ext: "tgz",
        deps,
        bad_sum: false,
    }
}

fn pkg_with(name: &'static str, files: &[(&str, &str)]) -> Pkg<'static> {
    Pkg {
        name,
        version: "1.0.0",
        archive: gz(tarball(files)),
        ext: "tgz",
        deps: &[],
        bad_sum: false,
    }
}

#[test]
fn library_names_cannot_write_outside_deps() {
    let s = Sandbox::new("r-escape");
    let victim = s.path("victim");
    let abs = format!(
        "(library (|{}| x) (export) (import (chezscheme)))",
        victim.display()
    );
    let idx = registry(
        &s,
        &[
            pkg_with("abs", &[("x.sls", &abs), ("payload.txt", "owned")]),
            pkg_with(
                "dots",
                &[(
                    "y.sls",
                    "(library (|..| |..| y) (export) (import (chezscheme)))",
                )],
            ),
        ],
    );
    ok(&s.chun(".", &["init", "demo"]));
    for p in ["abs", "dots"] {
        let o = add(&s, "demo", &idx, &[p]);
        assert_eq!(o.status.code(), Some(1), "{p}: {}", stderr(&o));
        assert!(
            stderr(&o).contains("not a plain file name"),
            "{}",
            stderr(&o)
        );
    }
    assert!(!victim.exists(), "package wrote outside the project");
    assert!(!s.path("y.sls").exists() && !s.path("demo/y.sls").exists());
}

#[test]
fn versions_cannot_escape_and_bad_locks_fail_loudly() {
    let s = Sandbox::new("r-version");
    let mut p = simple("pv", "1.0.0", &[]);
    p.version = "1.0.0+/../../../../esc";
    let idx = registry(&s, &[p, simple("ok", "1.0.0", &[])]);
    ok(&s.chun(".", &["init", "demo"]));
    let o = add(&s, "demo", &idx, &["pv"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("not in the akku index"),
        "{}",
        stderr(&o)
    );
    assert!(!s.path("esc").exists());

    ok(&add(&s, "demo", &idx, &["ok"]));
    let lock = read(&s, "demo/chun.lock");
    let evil = lock.replace("version = \"1.0.0\"", "version = \"../../../outside\"");
    std::fs::write(s.path("demo/chun.lock"), &evil).unwrap();
    let o = s.cmd_env(chun(), "demo", &["install"], &[("CHUN_AKKU_INDEX", &idx)]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("invalid version"), "{}", stderr(&o));
    assert!(!s.path("outside").exists());

    // An unreadable lock is an error, not "no lock": it is never discarded.
    std::fs::write(s.path("demo/chun.lock"), [0xff, 0xfe, 0x00]).unwrap();
    let o = s.cmd_env(chun(), "demo", &["install"], &[("CHUN_AKKU_INDEX", &idx)]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("cannot read"), "{}", stderr(&o));
    assert_eq!(
        std::fs::read(s.path("demo/chun.lock")).unwrap(),
        [0xff, 0xfe, 0x00]
    );
}

#[test]
fn removing_a_dependency_removes_it() {
    let s = Sandbox::new("r-remove");
    let idx = registry(&s, &[simple("a", "1.0.0", &[]), simple("b", "1.0.0", &[])]);
    ok(&s.chun(".", &["init", "demo"]));
    ok(&add(&s, "demo", &idx, &["a", "b"]));
    s.write(
        "demo/src/main.ss",
        "(import (chezscheme) (b))\n(display v)\n",
    );
    assert_eq!(ok(&s.chun("demo", &["run"])), "b@1.0.0");
    let m = read(&s, "demo/chun.toml").replace("b = \"^1.0.0\"\n", "");
    std::fs::write(s.path("demo/chun.toml"), m).unwrap();
    // Offline: removal must not need the index.
    let out = ok(&s.cmd_env(
        chun(),
        "demo",
        &["install"],
        &[("CHUN_AKKU_INDEX", "/nonexistent")],
    ));
    assert!(out.contains("removed 1 package"), "{out}");
    assert!(!read(&s, "demo/chun.lock").contains("name = \"b\""));
    let o = s.chun("demo", &["run"]);
    assert_eq!(
        o.status.code(),
        Some(1),
        "removed package still importable: {}",
        stdout(&o)
    );
    assert!(
        stderr(&o).contains("library (b) not found"),
        "{}",
        stderr(&o)
    );
}

#[test]
fn resolver_retracts_constraints_of_replaced_choices() {
    let s = Sandbox::new("r-resolve");
    let idx = registry(
        &s,
        &[
            simple("a", "1.0.0", &[]),
            simple("a", "2.0.0", &[("x", "^2.0.0")]),
            simple("x", "2.0.0", &[("zz", "^2.0.0")]),
            simple("z", "1.0.0", &[("a", "^1.0.0")]),
            simple("zz", "1.0.0", &[]),
            simple("zz", "2.0.0", &[]),
        ],
    );
    ok(&s.chun(".", &["init", "demo"]));
    ok(&add(&s, "demo", &idx, &["a@*", "z@*", "zz@^1.0.0"]));
    let lock = read(&s, "demo/chun.lock");
    assert!(lock.contains("name = \"a\"\nversion = \"1.0.0\""), "{lock}");
    assert!(!lock.contains("name = \"x\""), "{lock}");
}

#[test]
fn other_implementation_files_are_not_installed() {
    let s = Sandbox::new("r-impl");
    let idx = registry(
        &s,
        &[pkg_with(
            "p",
            &[
                ("p/x.sls", "(library (p x) (export) (import (chezscheme)))"),
                ("p/x.guile.sls", "(library (p x) (export) (import (rnrs)))"),
            ],
        )],
    );
    ok(&s.chun(".", &["init", "demo"]));
    ok(&add(&s, "demo", &idx, &["p"]));
    assert!(s.path("demo/.chun/deps/lib/p/x.sls").is_file());
    assert!(!s.path("demo/.chun/deps/lib/p/x.guile.sls").exists());
}

#[test]
fn malformed_dependency_drops_the_release() {
    let s = Sandbox::new("r-depends");
    let idx = registry(
        &s,
        &[
            simple("m", "1.0.0", &[("x", "^1.0.0")]),
            simple("x", "1.0.0", &[]),
        ],
    );
    let text = std::fs::read_to_string(&idx)
        .unwrap()
        .replace("(\"x\" \"^1.0.0\")", "(\"x\" (weird form))");
    std::fs::write(&idx, text).unwrap();
    write_sig(Path::new(&idx), "trusted");
    ok(&s.chun(".", &["init", "demo"]));
    let o = add(&s, "demo", &idx, &["m"]);
    assert_eq!(
        o.status.code(),
        Some(1),
        "release with unreadable depends was installed"
    );
}

// chun-6gw
#[test]
fn index_signature_is_required_and_checked() {
    let s = Sandbox::new("sig");
    let idx = registry(&s, &[simple("a", "1.0.0", &[])]);
    ok(&s.chun(".", &["init", "demo"]));
    let run = |env: &[(&str, &str)]| s.cmd_env(chun(), "demo", &["add", "a"], env);
    let trusted = fixture_key("trusted");
    let untrusted = fixture_key("untrusted");

    // Signed by a key we do not trust.
    write_sig(Path::new(&idx), "untrusted");
    let o = run(&[("CHUN_AKKU_INDEX", &idx), ("CHUN_AKKU_KEY", &trusted)]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("failed signature verification"),
        "{}",
        stderr(&o)
    );
    // ...which passes when that key is the trusted one.
    ok(&run(&[
        ("CHUN_AKKU_INDEX", &idx),
        ("CHUN_AKKU_KEY", &untrusted),
    ]));

    // Tampered after signing: the old signature is placed at the new hash.
    write_sig(Path::new(&idx), "trusted");
    let orig = std::fs::read(&idx).unwrap();
    let sig_of = |data: &[u8]| {
        use sha1::{Digest, Sha1};
        let h: String = Sha1::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        s.path(&format!("registry/by-sha1/{}/{h}.sig", &h[..2]))
    };
    let good_sig = std::fs::read(sig_of(&orig)).unwrap();
    let mut tampered = orig.clone();
    tampered.extend_from_slice(b"\n(package (name \"evil\") (versions))\n");
    std::fs::write(&idx, &tampered).unwrap();
    std::fs::create_dir_all(sig_of(&tampered).parent().unwrap()).unwrap();
    std::fs::write(sig_of(&tampered), &good_sig).unwrap();
    let o = run(&[("CHUN_AKKU_INDEX", &idx), ("CHUN_AKKU_KEY", &trusted)]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("no valid signature from a trusted key"),
        "{}",
        stderr(&o)
    );

    // No signature published at all.
    std::fs::remove_file(sig_of(&tampered)).unwrap();
    let o = run(&[("CHUN_AKKU_INDEX", &idx), ("CHUN_AKKU_KEY", &trusted)]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("cannot get the signature"),
        "{}",
        stderr(&o)
    );

    // Default trust (Akku's real key) rejects a fixture signed by the test key.
    std::fs::write(&idx, &orig).unwrap();
    let o = run(&[("CHUN_AKKU_INDEX", &idx)]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("8C52254751D42D9FE0529C296DDF761DFE42A1C3"),
        "{}",
        stderr(&o)
    );

    // A key file that cannot be read is an error, not "no key".
    let o = run(&[
        ("CHUN_AKKU_INDEX", &idx),
        ("CHUN_AKKU_KEY", "/nonexistent.gpg"),
    ]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("CHUN_AKKU_KEY"), "{}", stderr(&o));
}

// chun-ul5
#[test]
fn r7rs_packages_are_converted_and_usable() {
    let s = Sandbox::new("r7");
    // Stand-ins for akku-r7rs and chez-srfi, so the test runs offline.
    let base = pkg_with(
        "r7base",
        &[
            (
                "scheme/base.sls",
                "(library (scheme base) (export define begin quote lambda string-append bytevector-u8-ref char->integer symbol->string) (import (rnrs)))",
            ),
            (
                "srfi/%3a99.sls",
                "(library (srfi :99) (export ninety-nine) (import (rnrs)) (define ninety-nine 99))",
            ),
        ],
    );
    let hello = r#"(define-library (r7 hello)
  (export greet (rename greet hi) impl bv shout nine nul pipe)
  (import (scheme base) (srfi 99))
  (include "hello-impl.scm")
  (include-ci "upper.scm")
  (cond-expand
    (chibi (begin (define impl "chibi")))
    ((and chezscheme (library (scheme base))) (begin (define impl "chez")))
    (else (begin (define impl "other"))))
  (begin (define nine ninety-nine)))"#;
    let mut r7 = pkg_with(
        "r7demo",
        &[
            ("r7/hello.sld", hello),
            (
                "r7/hello-impl.scm",
                "; #u8( in a comment\n(define (greet n) (string-append \"hi \" n))\n(define bv (bytevector-u8-ref #u8(7 8) 1))\n(define nul (char->integer #\\null))\n(define s \"#u8(\")\n(define pipe (symbol->string '|a\\|b\\x41;|))\n",
            ),
            ("r7/upper.scm", "(DEFINE SHOUT (QUOTE x))"),
            (
                "r7/v/2.sld",
                "(define-library (r7 v 2) (export two) (import (scheme base)) (begin (define two 2)))",
            ),
            (
                "r7/v/2.chibi.sld",
                "(define-library (r7 v 2) (export two) (import (chibi)) (begin (define two 'chibi)))",
            ),
            (
                "r7/broken.sld",
                "(define-library (r7 broken) (export) (import (scheme base)) (include \"missing.scm\"))",
            ),
        ],
    );
    r7.deps = &[("r7base", "*")];
    let idx = registry(&s, &[base, r7]);
    ok(&s.chun(".", &["init", "demo"]));
    let o = add(&s, "demo", &idx, &["r7demo"]);
    ok(&o);
    assert!(
        stderr(&o).contains("warning: r7demo@1.0.0: skipped R7RS library r7/broken.sld"),
        "{}",
        stderr(&o)
    );
    let meta = read(&s, "demo/.chun/deps/lib/akku/metadata.sls");
    assert!(
        meta.contains("(r7 hello)") && meta.contains("(r7 v 2)") && meta.contains("(srfi :99)"),
        "{meta}"
    );
    s.write(
        "demo/src/main.ss",
        "(import (rnrs) (r7 hello) (r7 v :2))\n(display (list (hi \"x\") impl bv shout nine nul two pipe))\n",
    );
    assert_eq!(ok(&s.chun("demo", &["run"])), "(hi x chez 8 x 99 0 2 a|bA)");
    ok(&s.chun("demo", &["build"]));
    assert_eq!(
        ok(&s.cmd(s.path("demo/build/demo").to_str().unwrap(), ".", &[])),
        "(hi x chez 8 x 99 0 2 a|bA)"
    );
}

// chun-3ie: the real Akku key signs with a subkey; cover that path offline.
#[test]
fn index_signatures_by_subkeys_need_signing_flag() {
    use sha1::{Digest, Sha1};
    let s = Sandbox::new("sigsub");
    let idx = registry(&s, &[simple("a", "1.0.0", &[])]);
    ok(&s.chun(".", &["init", "demo"]));
    let data = std::fs::read(&idx).unwrap();
    let h: String = Sha1::digest(&data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let sig_path = s.path(&format!("registry/by-sha1/{}/{h}.sig", &h[..2]));
    let key = fixture_key("subkey");
    let run = || {
        s.cmd_env(
            chun(),
            "demo",
            &["add", "a"],
            &[("CHUN_AKKU_INDEX", &idx), ("CHUN_AKKU_KEY", &key)],
        )
    };

    // The auth-only subkey (index 1) makes a valid signature, but may not sign.
    std::fs::write(&sig_path, sign_with(&data, "subkey", Some(1))).unwrap();
    let o = run();
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("no valid signature from a trusted key"),
        "{}",
        stderr(&o)
    );

    // Several signatures: an unknown key's first, then the signing subkey's.
    let mut both = sign(&data, "untrusted");
    both.extend(sign_with(&data, "subkey", Some(0)));
    std::fs::write(&sig_path, both).unwrap();
    ok(&run());
}

// chun-3ie: regression tests for the second review.
#[test]
fn r7rs_conversion_review_fixes() {
    let s = Sandbox::new("r7fix");
    s.write("secret.scm", "(define leaked \"TOKEN-123\")");
    let secret = s.path("secret.scm").display().to_string();
    let link_target = format!("->{secret}");
    let abs_include = format!(
        "(define-library (r7 abs) (export leaked) (import (scheme base)) (include \"{secret}\"))"
    );
    let base = pkg_with(
        "r7base",
        &[
            (
                "scheme/base.sls",
                "(library (scheme base) (export define begin quote list) (import (rnrs)))",
            ),
            ("ro/", "<rodir>"),
            ("ro/notes.txt", "in a read-only dir"),
        ],
    );
    let mut r7 = pkg_with(
        "r7fix",
        &[
            // include escapes: `..`, absolute, and through a symlink
            (
                "r7/up.sld",
                "(define-library (r7 up) (export leaked) (import (scheme base)) (include \"../../../../../../../../secret.scm\"))",
            ),
            ("r7/abs.sld", &abs_include),
            ("r7/link.scm", &link_target),
            (
                "r7/via.sld",
                "(define-library (r7 via) (export leaked) (import (scheme base)) (include \"link.scm\"))",
            ),
            // `#;` must not swallow the rest of the line
            (
                "r7/dc.sld",
                "(define-library (r7 dc) (export dc) (import (library (scheme base)))\n  (begin (define dc (list #;1 \"a|b\" '|c\\|d| #\\null))))",
            ),
            // foo.sld and foo.sls, both define-library: no collision
            (
                "r7/c.sld",
                "(define-library (r7 c) (export c) (import (scheme base)) (begin (define c 'from-sld)))",
            ),
            (
                "r7/c.sls",
                "(define-library (r7 c2) (export c2) (import (scheme base)) (begin (define c2 'from-sls)))",
            ),
        ],
    );
    r7.deps = &[("r7base", "*")];
    let shadow = pkg_with(
        "shadow",
        &[(
            "akku/metadata.chezscheme.sls",
            "(library (akku metadata) (export installed-libraries) (import (rnrs)) (define installed-libraries '()))",
        )],
    );
    let idx = registry(&s, &[base, r7, shadow]);
    ok(&s.chun(".", &["init", "demo"]));
    let o = add(&s, "demo", &idx, &["r7fix"]);
    ok(&o);
    let e = stderr(&o);
    for f in ["r7/up.sld", "r7/abs.sld"] {
        assert!(
            e.contains(&format!("skipped R7RS library {f}"))
                && e.contains("include path must stay inside the package"),
            "{e}"
        );
    }
    assert!(e.contains("skipped R7RS library r7/via.sld"), "{e}");
    // Nothing from outside the package reached the install tree.
    let mut stack = vec![s.path("demo/.chun")];
    while let Some(d) = stack.pop() {
        for ent in std::fs::read_dir(&d).unwrap().flatten() {
            let p = ent.path();
            let md = std::fs::symlink_metadata(&p).unwrap();
            assert!(
                !md.file_type().is_symlink(),
                "symlink unpacked: {}",
                p.display()
            );
            if md.is_dir() {
                stack.push(p);
            } else {
                let body = std::fs::read(&p).unwrap();
                assert!(
                    !String::from_utf8_lossy(&body).contains("TOKEN-123"),
                    "leaked into {}",
                    p.display()
                );
            }
        }
    }
    s.write(
        "demo/src/main.ss",
        "(import (rnrs) (r7 dc) (r7 c) (r7 c2))\n(write (list dc c c2))\n",
    );
    assert_eq!(
        ok(&s.chun("demo", &["run"])),
        r#"(("a|b" c\x7C;d #\nul) from-sld from-sls)"#
    );

    // A read-only directory in an archive neither blocks unpacking nor the
    // rebuild of the tree on the next install.
    ok(&s.chun("demo", &["install"]));
    let o = add(&s, "demo", &idx, &["shadow"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("metadata.chezscheme.sls") && stderr(&o).contains("(akku metadata)"),
        "{}",
        stderr(&o)
    );
}

// chun-4lx
#[test]
fn registry_settings_in_chun_toml_with_env_override() {
    let s = Sandbox::new("regcfg");
    let _idx = registry(&s, &[simple("a", "1.0.0", &[])]);
    ok(&s.chun(".", &["init", "demo"]));
    std::fs::create_dir_all(s.path("demo/keys")).unwrap();
    std::fs::copy(fixture_key("trusted"), s.path("demo/keys/mirror.gpg")).unwrap();
    let manifest = read(&s, "demo/chun.toml");
    s.write(
        "demo/chun.toml",
        &format!("{manifest}\n[registry]\nindex = \"../registry/Akku-index.scm\"\nkey = \"keys/mirror.gpg\"\n"),
    );
    // No CHUN_AKKU_* variables: the manifest alone is enough.
    ok(&s.chun("demo", &["add", "a"]));
    assert!(read(&s, "demo/chun.lock").contains("Akku-index.scm"));

    // The environment wins over the manifest.
    let o = s.cmd_env(
        chun(),
        "demo",
        &["add", "a"],
        &[("CHUN_AKKU_INDEX", "/nonexistent/index.scm")],
    );
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("/nonexistent/index.scm"),
        "{}",
        stderr(&o)
    );
    let o = s.cmd_env(
        chun(),
        "demo",
        &["add", "a"],
        &[("CHUN_AKKU_KEY", &fixture_key("untrusted"))],
    );
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("failed signature verification"),
        "{}",
        stderr(&o)
    );

    // A wrong key path in the manifest, and unknown keys, are errors.
    let m = read(&s, "demo/chun.toml");
    s.write(
        "demo/chun.toml",
        &m.replace("keys/mirror.gpg", "keys/missing.gpg"),
    );
    let o = s.chun("demo", &["add", "a"]);
    assert!(
        stderr(&o).contains("[registry] key") && stderr(&o).contains("missing.gpg"),
        "{}",
        stderr(&o)
    );
    s.write("demo/chun.toml", &format!("{m}mirror = \"x\"\n"));
    let o = s.chun("demo", &["run"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("unknown key `mirror` in [registry]"),
        "{}",
        stderr(&o)
    );
}

// chun-5s2
#[test]
fn remove_and_update() {
    let s = Sandbox::new("rmupd");
    let idx = registry(&s, &[simple("a", "1.0.0", &[]), simple("c", "1.0.0", &[])]);
    ok(&s.chun(".", &["init", "demo"]));
    ok(&add(&s, "demo", &idx, &["a", "c"]));

    // A newer `a` (now depending on `b`) appears in the index.
    let idx = registry(
        &s,
        &[
            simple("a", "1.0.0", &[]),
            simple("a", "1.1.0", &[("b", "^1.0.0")]),
            simple("b", "1.0.0", &[]),
            simple("c", "1.0.0", &[]),
            simple("c", "2.0.0", &[]),
        ],
    );
    let manifest = read(&s, "demo/chun.toml");
    let env = [
        ("CHUN_AKKU_INDEX", idx.as_str()),
        ("CHUN_AKKU_KEY", &fixture_key("trusted")),
    ];
    let out = ok(&s.cmd_env(chun(), "demo", &["update", "a"], &env));
    assert!(
        out.contains("updated a 1.0.0 -> 1.1.0") && out.contains("added b 1.0.0"),
        "{out}"
    );
    assert!(!out.contains("c "), "only `a` was asked for: {out}");
    // c 2.0.0 is outside ^1.0.0: update stays within ranges; manifest untouched.
    let out = ok(&s.cmd_env(chun(), "demo", &["update"], &env));
    assert!(out.contains("everything is up to date"), "{out}");
    assert_eq!(read(&s, "demo/chun.toml"), manifest);
    let lock = read(&s, "demo/chun.lock");
    assert!(
        lock.contains("version = \"1.1.0\"") && lock.contains("name = \"b\""),
        "{lock}"
    );

    // remove: offline (index unreachable), drops `a` and what only it needed.
    let o = s.cmd_env(chun(), "demo", &["remove", "zz"], &[]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("`zz` is not a dependency")
            && stderr(&o).contains("dependencies: a, c"),
        "{}",
        stderr(&o)
    );
    let out = ok(&s.cmd_env(
        chun(),
        "demo",
        &["remove", "a"],
        &[("CHUN_AKKU_INDEX", "/nonexistent")],
    ));
    assert!(out.contains("removed a"), "{out}");
    let lock = read(&s, "demo/chun.lock");
    assert!(
        !lock.contains("name = \"a\"")
            && !lock.contains("name = \"b\"")
            && lock.contains("name = \"c\""),
        "{lock}"
    );
    assert!(!read(&s, "demo/chun.toml").contains("a = "));
    assert!(
        !s.path("demo/.chun/deps/lib/a.sls").exists()
            && s.path("demo/.chun/deps/lib/c.sls").exists()
    );
    // Removing the last dependency removes chun.lock and the tree.
    ok(&s.cmd_env(chun(), "demo", &["remove", "c"], &[]));
    assert!(!s.path("demo/chun.lock").exists() && !s.path("demo/.chun/deps").exists());
}

// chun-kgg
#[test]
fn resolver_backtracks_to_older_versions() {
    let s = Sandbox::new("backtrack");
    // Newest `a` needs c ^2, but `b` needs c ^1: only a 1.0.0 works.
    let idx = registry(
        &s,
        &[
            simple("a", "1.0.0", &[("c", "^1.0.0")]),
            simple("a", "1.1.0", &[("c", "^2.0.0")]),
            simple("b", "1.0.0", &[("c", "^1.0.0")]),
            simple("c", "1.0.0", &[]),
            simple("c", "2.0.0", &[]),
        ],
    );
    ok(&s.chun(".", &["init", "demo"]));
    ok(&add(&s, "demo", &idx, &["a@^1.0.0", "b"]));
    let lock = read(&s, "demo/chun.lock");
    let ver = |n: &str| {
        let i = lock.find(&format!("name = \"{n}\"")).unwrap();
        lock[i..].lines().nth(1).unwrap().to_string()
    };
    assert_eq!(ver("a"), "version = \"1.0.0\"", "{lock}");
    assert_eq!(ver("c"), "version = \"1.0.0\"", "{lock}");

    // With no solution at all, the conflict is still explained.
    let o = add(&s, "demo", &idx, &["c@^2.0.0"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("no version of `c` satisfies"),
        "{}",
        stderr(&o)
    );
}

// chun-01y
#[test]
fn update_named_holds_the_rest_and_says_why() {
    let s = Sandbox::new("updhold");
    let idx = registry(&s, &[simple("b", "1.0.0", &[]), simple("z", "1.0.0", &[])]);
    ok(&s.chun(".", &["init", "demo"]));
    ok(&add(&s, "demo", &idx, &["b@>=1.0.0", "z@>=1.0.0"]));
    let idx = registry(
        &s,
        &[
            simple("b", "1.0.0", &[]),
            simple("b", "2.0.0", &[]),
            simple("z", "1.0.0", &[]),
            simple("z", "2.0.0", &[("b", "^2.0.0")]),
        ],
    );
    let env = [
        ("CHUN_AKKU_INDEX", idx.as_str()),
        ("CHUN_AKKU_KEY", &fixture_key("trusted")),
    ];
    let out = ok(&s.cmd_env(chun(), "demo", &["update", "z"], &env));
    assert!(
        out.contains("note: z 2.0.0 is allowed") && !out.contains("updated b"),
        "{out}"
    );
    let out = ok(&s.cmd_env(chun(), "demo", &["update", "z", "b"], &env));
    assert!(
        out.contains("updated z 1.0.0 -> 2.0.0") && out.contains("updated b 1.0.0 -> 2.0.0"),
        "{out}"
    );

    // chun.lock records [registry] index as written, not an absolute path.
    let m = read(&s, "demo/chun.toml");
    s.write(
        "demo/chun.toml",
        &format!("{m}\n[registry]\nindex = \"../registry/Akku-index.scm\"\n"),
    );
    ok(&s.cmd_env(
        chun(),
        "demo",
        &["update"],
        &[("CHUN_AKKU_KEY", &fixture_key("trusted"))],
    ));
    let lock = read(&s, "demo/chun.lock");
    assert!(lock.contains("\"../registry/Akku-index.scm\""), "{lock}");

    // update NAME with no dependencies at all is an error.
    ok(&s.chun("demo", &["remove", "b", "z"]));
    let o = s.chun("demo", &["update", "b"]);
    assert_eq!(o.status.code(), Some(1));
}

#[test]
fn git_akku_manifest_depends_on_signed_akku_index() {
    let s = Sandbox::new("git-akku");
    let idx = registry(&s, &[alpha("1.0.0")]);
    s.write(
        "source/Akku.manifest",
        r#"#!r6rs
(import (akku format manifest))
(display "this manifest must not execute")
(akku-package ("from-git" "1.0.0")
  (depends ("alpha" "^1.0.0")))
"#,
    );
    s.write(
        "source/from-git.sls",
        r#"
(library (from-git) (export value) (import (chezscheme) (alpha core))
  (define value (string-append "git+" alpha-version)))
"#,
    );
    for args in [
        &["init", "-b", "main"][..],
        &["add", "."],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "--no-gpg-sign",
            "-m",
            "first",
        ],
        &["tag", "v1"],
    ] {
        ok(&s.cmd("git", "source", args));
    }
    ok(&s.cmd("git", ".", &["clone", "--bare", "source", "source.git"]));
    let url = format!("file://{}", s.path("source.git").display());
    ok(&s.chun(".", &["init", "demo"]));
    let env = [
        ("CHUN_AKKU_INDEX", idx.as_str()),
        ("CHUN_AKKU_KEY", &fixture_key("trusted")),
    ];
    ok(&s.cmd_env(
        chun(),
        "demo",
        &["add", "--yes", &format!("git:{url}@v1")],
        &env,
    ));
    s.write(
        "demo/src/main.ss",
        "(import (chezscheme) (from-git)) (display value)",
    );
    assert_eq!(ok(&s.chun("demo", &["run", "--offline"])), "git+1.0.0");
    let tree = ok(&s.chun("demo", &["tree"]));
    assert!(tree.contains("  alpha@1.0.0 [akku]"), "{tree}");
}

#[test]
fn named_akku_update_preserves_entire_untargeted_lock_entry() {
    let s = Sandbox::new("akku-lock-entry");
    let idx = registry(&s, &[simple("a", "1.0.0", &[]), simple("b", "1.0.0", &[])]);
    ok(&s.chun(".", &["init", "demo"]));
    ok(&add(&s, "demo", &idx, &["a@>=1.0.0", "b"]));
    let b_entry = |text: String| {
        text.split("[[package]]")
            .find(|entry| entry.contains("name = \"b\""))
            .unwrap()
            .to_owned()
    };
    let before = b_entry(read(&s, "demo/chun.lock"));
    let mut substituted = simple("b", "1.0.0", &[("c", "1.0.0")]);
    substituted.archive = gz(tarball(&[(
        "b.sls",
        "(library (b) (export v) (import (chezscheme)) (define v 'changed))",
    )]));
    let idx = registry(
        &s,
        &[
            simple("a", "2.0.0", &[]),
            substituted,
            simple("c", "1.0.0", &[]),
        ],
    );
    let env = [
        ("CHUN_AKKU_INDEX", idx.as_str()),
        ("CHUN_AKKU_KEY", &fixture_key("trusted")),
    ];
    ok(&s.cmd_env(chun(), "demo", &["update", "a"], &env));
    let after = read(&s, "demo/chun.lock");
    assert!(after.contains("version = \"2.0.0\""));
    assert_eq!(b_entry(after.clone()), before);
    let manifest = read(&s, "demo/chun.toml").replace("b = \"^1.0.0\"", "b = \"^2.0.0\"");
    s.write("demo/chun.toml", &manifest);
    let result = s.cmd_env(chun(), "demo", &["update", "a"], &env);
    assert_eq!(result.status.code(), Some(1));
    assert!(
        stderr(&result).contains("chun.toml") && stderr(&result).contains("held"),
        "{}",
        stderr(&result)
    );
    assert_eq!(read(&s, "demo/chun.lock"), after);
}

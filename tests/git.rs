mod common;

use common::{Sandbox, ok, stderr};
use std::fs;

fn git(s: &Sandbox, cwd: &str, args: &[&str]) -> String {
    ok(&s.cmd("git", cwd, args)).trim().to_owned()
}

fn commit(s: &Sandbox, cwd: &str, message: &str) -> String {
    git(s, cwd, &["add", "."]);
    git(
        s,
        cwd,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "--no-gpg-sign",
            "-m",
            message,
        ],
    );
    git(s, cwd, &["rev-parse", "HEAD"])
}

fn fixture(s: &Sandbox, name: &str, subdir: &str, deps: &str) -> (String, String) {
    let root = format!("{name}/{subdir}");
    s.write(
        &format!("{root}/chun.toml"),
        &format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\n[dependencies]\n{deps}\n"),
    );
    library(s, &root, name, "one");
    git(s, name, &["init", "-b", "main"]);
    let first = commit(s, name, "first");
    git(s, name, &["tag", "v1"]);
    git(s, ".", &["clone", "--bare", name, &format!("{name}.git")]);
    (
        format!("file://{}", s.path(&format!("{name}.git")).display()),
        first,
    )
}

fn library(s: &Sandbox, root: &str, name: &str, value: &str) {
    s.write(
        &format!("{root}/src/{name}.sls"),
        &format!(
            "(library ({name}) (export value) (import (chezscheme)) (define value \"{value}\"))\n"
        ),
    );
}

fn init(s: &Sandbox, name: &str) {
    ok(&s.chun(".", &["init", name]));
}

fn manifest(s: &Sandbox, project: &str, deps: &str) {
    s.write(
        &format!("{project}/chun.toml"),
        &format!("[package]\nname = \"{project}\"\nversion = \"1.0.0\"\n[dependencies]\n{deps}"),
    );
}

fn lock(s: &Sandbox, name: &str) -> String {
    fs::read_to_string(s.path(&format!("{name}/chun.lock"))).unwrap()
}

fn missing(o: &std::process::Output, parts: &[&str]) {
    assert!(!o.status.success(), "command unexpectedly succeeded");
    let err = stderr(o);
    for part in parts {
        assert!(err.contains(part), "{err}");
    }
}

#[test]
fn tag_add_run_build_and_offline_reinstall() {
    let s = Sandbox::new("git-tag");
    let (url, commit) = fixture(&s, "example-lib", "", "");
    init(&s, "demo");
    ok(&s.chun("demo", &["add", &format!("git:{url}@v1")]));
    assert!(lock(&s, "demo").contains(&commit));
    s.write(
        "demo/src/main.ss",
        "(import (chezscheme) (example-lib)) (display value)",
    );
    assert_eq!(ok(&s.chun("demo", &["run"])), "one");
    ok(&s.chun("demo", &["build"]));
    assert_eq!(
        ok(&s.cmd(s.path("demo/build/demo").to_str().unwrap(), "demo", &[])),
        "one"
    );
    fs::remove_dir_all(s.path("demo/.chun")).unwrap();
    fs::rename(s.path("example-lib.git"), s.path("remote-away")).unwrap();
    assert_eq!(ok(&s.chun("demo", &["run", "--offline"])), "one");
    fs::remove_dir_all(s.path(".cache/chun/git")).unwrap();
    missing(
        &s.chun("demo", &["run", "--offline"]),
        &["example-lib", &url, "offline", "missing"],
    );
}

#[test]
fn moved_tag_and_rewritten_branch_fail_on_cold_install_but_rev_stays_pinned() {
    let s = Sandbox::new("git-moved");
    let (url, first) = fixture(&s, "example-lib", "", "");
    for (project, selector) in [
        ("tagged", "tag = \"v1\"".to_owned()),
        ("branched", "branch = \"main\"".to_owned()),
        ("revision", format!("rev = \"{first}\"")),
    ] {
        init(&s, project);
        manifest(
            &s,
            project,
            &format!("example-lib = {{ git = \"{url}\", {selector} }}"),
        );
        ok(&s.chun(project, &["install"]));
        assert!(lock(&s, project).contains(&first));
    }
    git(&s, "example-lib", &["checkout", "--orphan", "rewritten"]);
    library(&s, "example-lib", "example-lib", "two");
    let second = commit(&s, "example-lib", "rewritten history");
    git(&s, "example-lib", &["tag", "-f", "v1"]);
    git(&s, "example-lib", &["tag", "keep-first", &first]);
    git(
        &s,
        "example-lib",
        &[
            "push",
            "--force",
            &url,
            "HEAD:refs/heads/main",
            "refs/tags/v1",
            "refs/tags/keep-first",
        ],
    );
    for project in ["tagged", "branched"] {
        ok(&s.chun(project, &["install"]));
        assert!(lock(&s, project).contains(&first));
    }
    fs::remove_dir_all(s.path(".cache/chun/git")).unwrap();
    for project in ["tagged", "branched"] {
        missing(
            &s.chun(project, &["install"]),
            &["moved", &first, &second, &url],
        );
        assert!(lock(&s, project).contains(&first));
    }
    ok(&s.chun("revision", &["install"]));
    assert!(lock(&s, "revision").contains(&first));
}

#[test]
fn subdir_mixed_git_graph_conflicts_and_targeted_updates() {
    let s = Sandbox::new("git-graph");
    let (leaf, leaf_commit) = fixture(&s, "leaf", "libs/leaf", "");
    let (parent, old_parent) = fixture(
        &s,
        "parent",
        "",
        &format!("leaf = {{ git = \"{leaf}\", branch = \"main\", subdir = \"libs/leaf\" }}"),
    );
    init(&s, "demo");
    manifest(
        &s,
        "demo",
        &format!(
            "parent = {{ git = \"{parent}\", branch = \"main\" }}\nleaf = {{ git = \"{leaf}\", tag = \"v1\", subdir = \"libs/leaf\" }}"
        ),
    );
    missing(
        &s.chun("demo", &["install"]),
        &["conflicting Git sources", "leaf", "parent", "chun.toml"],
    );
    manifest(
        &s,
        "demo",
        &format!("parent = {{ git = \"{parent}\", branch = \"main\" }}"),
    );
    ok(&s.chun("demo", &["install"]));
    let before = lock(&s, "demo");
    assert!(before.contains(&leaf_commit) && before.contains(&old_parent));
    library(&s, "parent", "parent", "two");
    let new_parent = commit(&s, "parent", "new parent");
    git(&s, "parent", &["push", &parent, "main"]);
    library(&s, "leaf/libs/leaf", "leaf", "two");
    let new_leaf = commit(&s, "leaf", "new leaf");
    git(&s, "leaf", &["push", &leaf, "main"]);
    ok(&s.chun("demo", &["update", "parent"]));
    let after = lock(&s, "demo");
    let prefix = |text: String| text.split("name = \"parent\"").next().unwrap().to_owned();
    assert_eq!(prefix(before), prefix(after.clone()));
    assert!(after.contains(&new_parent) && !after.contains(&new_leaf));
    ok(&s.chun("demo", &["update", "--all"]));
    assert!(lock(&s, "demo").contains(&new_leaf));
    ok(&s.chun("demo", &["remove", "parent"]));
    assert!(!s.path("demo/chun.lock").exists());
}

#[test]
fn tampered_cache_and_escaping_symlink_are_refused() {
    let s = Sandbox::new("git-safety");
    let (url, _) = fixture(&s, "example-lib", "", "");
    init(&s, "demo");
    ok(&s.chun("demo", &["add", &format!("git:{url}@v1")]));
    let trees = s.path(".cache/chun/git/trees");
    let tree = fs::read_dir(&trees)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(tree.join("src/example-lib.sls"), "tampered").unwrap();
    missing(
        &s.chun("demo", &["install"]),
        &["example-lib", "failed verification"],
    );
    std::os::unix::fs::symlink("../../outside", s.path("example-lib/src/escape")).unwrap();
    commit(&s, "example-lib", "escaping link");
    git(&s, "example-lib", &["push", &url, "main"]);
    init(&s, "unsafe-demo");
    missing(
        &s.chun("unsafe-demo", &["add", &format!("git:{url}")]),
        &["escape", "package root"],
    );
    assert!(!s.path("unsafe-demo/chun.lock").exists());
}

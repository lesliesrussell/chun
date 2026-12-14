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
    missing(
        &s.cmd_env(
            common::chun(),
            "demo",
            &["add", "--yes", &format!("git:{url}@v1")],
            &[("PATH", "/nonexistent")],
        ),
        &["system Git is required"],
    );
    ok(&s.chun("demo", &["add", "--yes", &format!("git:{url}@v1")]));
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
    assert_eq!(
        ok(&s.cmd_env(
            common::chun(),
            "demo",
            &["run", "--offline"],
            &[("PATH", "/nonexistent")]
        )),
        "one"
    );
    assert!(ok(&s.chun("demo", &["tree"])).contains(&format!("git {url} @ {}", &commit[..12])));
    assert!(ok(&s.chun("demo", &["cache", "list"])).contains("git "));
    ok(&s.chun("demo", &["cache", "clean"]));
    assert!(ok(&s.chun("demo", &["cache", "list"])).is_empty());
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
        ok(&s.chun(project, &["install", "--yes"]));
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
        ok(&s.chun(project, &["install", "--yes"]));
        assert!(lock(&s, project).contains(&first));
    }
    for project in ["tagged", "branched"] {
        let out = ok(&s.chun(project, &["outdated"]));
        assert!(
            out.contains(&first) && out.contains(&second) && out.contains("moved"),
            "{out}"
        );
    }
    fs::remove_dir_all(s.path(".cache/chun/git")).unwrap();
    for project in ["tagged", "branched"] {
        missing(
            &s.chun(project, &["install", "--yes"]),
            &["moved", &first, &second, &url],
        );
        assert!(lock(&s, project).contains(&first));
    }
    ok(&s.chun("revision", &["install", "--yes"]));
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
        &s.chun("demo", &["install", "--yes"]),
        &["conflicting Git sources", "leaf", "parent", "chun.toml"],
    );
    manifest(
        &s,
        "demo",
        &format!("parent = {{ git = \"{parent}\", branch = \"main\" }}"),
    );
    ok(&s.chun("demo", &["install", "--yes"]));
    let before = lock(&s, "demo");
    assert!(before.contains(&leaf_commit) && before.contains(&old_parent));
    library(&s, "parent", "parent", "two");
    let new_parent = commit(&s, "parent", "new parent");
    git(&s, "parent", &["push", &parent, "main"]);
    library(&s, "leaf/libs/leaf", "leaf", "two");
    let new_leaf = commit(&s, "leaf", "new leaf");
    git(&s, "leaf", &["push", &leaf, "main"]);
    ok(&s.chun("demo", &["update", "--yes", "parent"]));
    let after = lock(&s, "demo");
    let prefix = |text: String| text.split("name = \"parent\"").next().unwrap().to_owned();
    assert_eq!(prefix(before), prefix(after.clone()));
    assert!(after.contains(&new_parent) && !after.contains(&new_leaf));
    ok(&s.chun("demo", &["update", "--yes", "--all"]));
    assert!(lock(&s, "demo").contains(&new_leaf));
    ok(&s.chun("demo", &["remove", "parent"]));
    assert!(!s.path("demo/chun.lock").exists());
}

#[test]
fn tampered_cache_and_escaping_symlink_are_refused() {
    let s = Sandbox::new("git-safety");
    let (url, _) = fixture(&s, "example-lib", "", "");
    init(&s, "demo");
    ok(&s.chun("demo", &["add", "--yes", &format!("git:{url}@v1")]));
    let trees = s.path(".cache/chun/git/trees");
    let tree = fs::read_dir(&trees)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(tree.join("src/example-lib.sls"), "tampered").unwrap();
    missing(
        &s.chun("demo", &["install", "--yes"]),
        &["example-lib", "failed verification"],
    );
    std::os::unix::fs::symlink("../../outside", s.path("example-lib/src/escape")).unwrap();
    commit(&s, "example-lib", "escaping link");
    git(&s, "example-lib", &["push", &url, "main"]);
    init(&s, "unsafe-demo");
    missing(
        &s.chun("unsafe-demo", &["add", "--yes", &format!("git:{url}")]),
        &["escape", "package root"],
    );
    assert!(!s.path("unsafe-demo/chun.lock").exists());
}

#[test]
fn first_add_requires_trust_and_saves_the_exact_url() {
    let s = Sandbox::new("git-trust");
    let (url, commit) = fixture(&s, "example-lib", "", "");
    init(&s, "demo");
    let spec = format!("git:{url}@v1");
    let before = fs::read_to_string(s.path("demo/chun.toml")).unwrap();
    missing(
        &s.chun("demo", &["add", &spec]),
        &[&url, &commit, "tree sha256", "confirmation required"],
    );
    assert_eq!(
        fs::read_to_string(s.path("demo/chun.toml")).unwrap(),
        before
    );
    assert!(!s.path("demo/chun.lock").exists());
    ok(&s.chun("demo", &["add", "--yes", &spec]));
    let after = fs::read_to_string(s.path("demo/chun.toml")).unwrap();
    assert!(after.contains(&format!("[trust]\ngit = [\"{url}\"]")));
    let repeat = s.chun("demo", &["add", &spec]);
    ok(&repeat);
    assert!(!stderr(&repeat).contains("Git source "));
}

#[test]
fn verifies_ssh_signature_by_fingerprint() {
    let s = Sandbox::new("git-sign");
    let (url, _) = fixture(&s, "example-lib", "", "");
    let key = s.path("signing-key");
    let public = s.path("signing-key.pub");
    ok(&s.cmd(
        "ssh-keygen",
        ".",
        &["-q", "-t", "ed25519", "-N", "", "-f", key.to_str().unwrap()],
    ));
    let info = ok(&s.cmd("ssh-keygen", ".", &["-lf", public.to_str().unwrap()]));
    let fingerprint = info.split_whitespace().nth(1).unwrap();
    let pubkey = fs::read_to_string(public).unwrap();
    s.write("allowed-signers", &format!("test@example.org {pubkey}"));
    s.write(
        ".gitconfig",
        &format!(
            "[gpg \"ssh\"]\nallowedSignersFile = {}\n",
            s.path("allowed-signers").display()
        ),
    );
    git(
        &s,
        "example-lib",
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "-c",
            "gpg.format=ssh",
            "-c",
            &format!("user.signingkey={}", key.display()),
            "tag",
            "-s",
            "signed",
            "-m",
            "signed release",
        ],
    );
    git(&s, "example-lib", &["push", &url, "refs/tags/signed"]);
    init(&s, "demo");
    let requirement = |tag: &str, fingerprint: &str| {
        format!("example-lib = {{ git = \"{url}\", tag = \"{tag}\", verify = \"{fingerprint}\" }}")
    };
    manifest(&s, "demo", &requirement("v1", fingerprint));
    missing(
        &s.chun("demo", &["install", "--yes"]),
        &["requires a valid Git signature"],
    );
    manifest(
        &s,
        "demo",
        &requirement(
            "signed",
            "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ),
    );
    missing(
        &s.chun("demo", &["install", "--yes"]),
        &["requires a valid Git signature"],
    );
    manifest(&s, "demo", &requirement("signed", fingerprint));
    ok(&s.chun("demo", &["install", "--yes"]));
    assert!(lock(&s, "demo").contains(fingerprint));
    fs::remove_dir_all(s.path(".cache/chun/git")).unwrap();
    ok(&s.chun("demo", &["install"]));
}

#[test]
fn chez_json_strict_from_local_git_runs_and_builds() {
    let s = Sandbox::new("git-json-strict");
    fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let output = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &output);
            } else {
                fs::copy(entry.path(), output).unwrap();
            }
        }
    }
    copy_tree(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/chez-json-strict"),
        &s.path("source"),
    );
    git(&s, "source", &["init", "-b", "main"]);
    commit(&s, "source", "chez-json-strict fixture");
    git(&s, "source", &["tag", "v0.1.0"]);
    git(&s, ".", &["clone", "--bare", "source", "source.git"]);
    init(&s, "demo");
    let spec = format!("git:file://{}@v0.1.0", s.path("source.git").display());
    ok(&s.chun("demo", &["add", "--yes", &spec]));
    s.write(
        "demo/src/main.ss",
        r#"
(import (chezscheme) (json-strict))
(display (json->string (json-read-string "[1,true,null]")))
"#,
    );
    s.write(
        "demo/test/json.test.ss",
        r#"
(import (chezscheme) (chun test) (json-strict))
(test "reads and writes JSON from the locked Git dependency"
  (assert-equal "[1,true,null]" (json->string (json-read-string "[1,true,null]"))))
"#,
    );
    assert_eq!(ok(&s.chun("demo", &["run", "--offline"])), "[1,true,null]");
    ok(&s.chun("demo", &["test", "json.test.ss"]));
    ok(&s.chun("demo", &["build"]));
    assert_eq!(
        ok(&s.cmd(s.path("demo/build/demo").to_str().unwrap(), "demo", &[])),
        "[1,true,null]"
    );
}

#[test]
fn git_r7rs_and_manifestless_packages_use_library_install_pipeline() {
    let s = Sandbox::new("git-r7rs");
    s.write(
        "source/src/sample.sld",
        r#"
(define-library (sample)
  (export value)
  (import (rnrs))
  (begin (define value "converted")))
"#,
    );
    git(&s, "source", &["init", "-b", "main"]);
    commit(&s, "source", "manifestless R7RS");
    git(&s, ".", &["clone", "--bare", "source", "sample.git"]);
    init(&s, "demo");
    let added = s.chun(
        "demo",
        &[
            "add",
            "--yes",
            &format!("git:file://{}", s.path("sample.git").display()),
        ],
    );
    ok(&added);
    assert!(stderr(&added).contains("using src as its library root"));
    assert!(stderr(&added).contains("using the default branch"));
    s.write(
        "demo/src/main.ss",
        "(import (chezscheme) (sample)) (display value)",
    );
    assert_eq!(ok(&s.chun("demo", &["run"])), "converted");
}

#[test]
fn package_cli_cases_run_under_chun_test() {
    let s = Sandbox::new("git-cli-chun-test");
    let (url, commit) = fixture(&s, "example-lib", "", "");
    let (parent, _) = fixture(
        &s,
        "parent",
        "",
        &format!("example-lib = {{ git = \"{url}\", branch = \"main\" }}"),
    );
    s.write(
        ".gitconfig",
        &format!("[url \"{url}\"]\ninsteadOf = https://github.com/fixture/example-lib\n"),
    );
    for project in ["suite", "plain", "short", "conflict"] {
        init(&s, project);
    }
    manifest(
        &s,
        "conflict",
        &format!(
            "example-lib = {{ git = \"{url}\", tag = \"v1\" }}\nparent = {{ git = \"{parent}\", tag = \"v1\" }}"
        ),
    );
    s.write(
        "suite/test/git-cli.test.ss",
        include_str!("fixtures/git-cli.test.ss"),
    );
    ok(&s.cmd_env(
        common::chun(),
        "suite",
        &["test", "git-cli.test.ss"],
        &[
            ("CHUN_CLI", common::chun()),
            ("GIT_FIXTURE_URL", &url),
            ("GIT_FIXTURE_COMMIT", &commit),
        ],
    ));
}

fn submodule_commit(
    s: &Sandbox,
    repo: &str,
    target: &str,
    paths: &[&str],
    config: Option<&str>,
) -> String {
    if let Some(config) = config {
        s.write(&format!("{repo}/.gitmodules"), config);
        git(s, repo, &["add", ".gitmodules"]);
    }
    for path in paths {
        git(
            s,
            repo,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{target},{path}"),
            ],
        );
    }
    git(
        s,
        repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "--no-gpg-sign",
            "-m",
            "submodule fixture",
        ],
    );
    git(s, repo, &["push", &format!("../{repo}.git"), "main"]);
    git(s, repo, &["rev-parse", "HEAD"])
}

fn refused_submodules(
    s: &Sandbox,
    args: &[&str],
    url: &str,
    commit: &str,
    details: &[&str],
) -> String {
    let trace = s.path("git-trace");
    let output = s.cmd_env(
        common::chun(),
        "demo",
        args,
        &[("GIT_TRACE", trace.to_str().unwrap())],
    );
    assert_eq!(output.status.code(), Some(1));
    missing(
        &output,
        &[
            "example-lib",
            url,
            commit,
            "chun does not support Git submodules",
            "Depend on the submodule's repository directly",
            "files vendored in",
        ],
    );
    missing(&output, details);
    assert!(!s.path("demo/chun.lock").exists());
    assert!(!s.path(".cache/chun").exists());
    let trace = fs::read_to_string(trace).unwrap();
    assert!(
        !trace.contains("submodule-remote.git")
            && !trace.contains("submodule--helper")
            && !trace.contains("run_command: git submodule"),
        "{trace}"
    );
    stderr(&output)
}

#[test]
fn refuses_gitlinks_and_standalone_gitmodules() {
    for (has_link, has_file) in [(true, true), (true, false), (false, true)] {
        let s = Sandbox::new("git-submodule");
        let (remote, target) = fixture(&s, "submodule-remote", "", "");
        let (url, _) = fixture(&s, "example-lib", "", "");
        let config = format!("[submodule \"assets\"]\npath = assets\nurl = {remote}\n");
        let paths = ["assets"];
        let commit = submodule_commit(
            &s,
            "example-lib",
            &target,
            if has_link { &paths } else { &[] },
            has_file.then_some(&config),
        );
        init(&s, "demo");
        let mut details = vec!["assets"];
        if has_file {
            details.push(&remote);
        }
        refused_submodules(
            &s,
            &["add", "--yes", &format!("git:{url}@main")],
            &url,
            &commit,
            &details,
        );
    }
}

#[test]
fn scopes_gitlinks_to_the_package_subdir() {
    for inside in [false, true] {
        let s = Sandbox::new("git-submodule-scope");
        let (remote, target) = fixture(&s, "submodule-remote", "", "");
        let (url, _) = fixture(&s, "example-lib", "libs/package", "");
        let path = if inside {
            "libs/package/assets"
        } else {
            "libs/other/assets"
        };
        let config = format!("[submodule \"assets\"]\npath = {path}\nurl = {remote}\n");
        let commit = submodule_commit(&s, "example-lib", &target, &[path], Some(&config));
        init(&s, "demo");
        manifest(
            &s,
            "demo",
            &format!("example-lib = {{ git = \"{url}\", subdir = \"libs/package\" }}"),
        );
        if inside {
            refused_submodules(&s, &["install", "--yes"], &url, &commit, &[path, &remote]);
        } else {
            ok(&s.chun("demo", &["install", "--yes"]));
            ok(&s.chun("demo", &["install", "--offline"]));
            ok(&s.chun("demo", &["cache", "clean"]));
            ok(&s.chun("demo", &["install"]));
        }
    }
}

#[test]
fn refuses_subdir_gitmodules_even_without_gitlinks() {
    let s = Sandbox::new("git-submodule-local-marker");
    let (url, previous) = fixture(&s, "example-lib", "libs/package", "");
    s.write("example-lib/libs/package/.gitmodules", "[invalid section\n");
    git(&s, "example-lib", &["add", "libs/package/.gitmodules"]);
    let commit = submodule_commit(&s, "example-lib", &previous, &["unrelated"], None);
    init(&s, "demo");
    manifest(
        &s,
        "demo",
        &format!("example-lib = {{ git = \"{url}\", subdir = \"libs/package\" }}"),
    );
    let error = refused_submodules(
        &s,
        &["install", "--yes"],
        &url,
        &commit,
        &["libs/package/.gitmodules"],
    );
    assert!(!error.contains("unrelated"));
}

#[test]
fn rejects_transitive_submodules_before_caching_the_parent() {
    let s = Sandbox::new("git-submodule-transitive");
    let (remote, target) = fixture(&s, "submodule-remote", "", "");
    let (url, _) = fixture(&s, "example-lib", "", "");
    let config = format!("[submodule \"assets\"]\npath = assets\nurl = {remote}\n");
    let commit = submodule_commit(&s, "example-lib", &target, &["assets"], Some(&config));
    let (parent, _) = fixture(
        &s,
        "parent",
        "",
        &format!("example-lib = {{ git = \"{url}\" }}"),
    );
    init(&s, "demo");
    refused_submodules(
        &s,
        &["add", "--yes", &format!("git:{parent}")],
        &url,
        &commit,
        &["Required by parent", "assets", &remote],
    );
}

#[test]
fn hostile_gitmodules_is_bounded_and_used_only_for_diagnostics() {
    for huge in [false, true] {
        let s = Sandbox::new("git-submodule-hostile");
        let (_, target) = fixture(&s, "submodule-remote", "", "");
        let (url, _) = fixture(&s, "example-lib", "", "");
        let mut content = "[submodule \"../unsafe\"]\npath = dep:part\nurl = -unsafe-url\n\
            [submodule \"outside\"]\npath = ../outside\nurl = -outside-url\n"
            .to_owned();
        if huge {
            content.push_str(&"x".repeat(128 * 1024));
        }
        let commit = submodule_commit(&s, "example-lib", &target, &["dep:part"], Some(&content));
        init(&s, "demo");
        let error = refused_submodules(
            &s,
            &["add", "--yes", &format!("git:{url}@main")],
            &url,
            &commit,
            &["dep:part"],
        );
        if huge {
            assert!(!error.contains("-unsafe-url"));
        } else {
            assert!(
                error.contains("-unsafe-url") && error.contains("../outside"),
                "{error}"
            );
        }
    }
}

#[test]
fn locked_cold_install_refuses_submodules_without_rewriting_the_lock() {
    let s = Sandbox::new("git-submodule-locked");
    let (remote, target) = fixture(&s, "submodule-remote", "", "");
    let (url, before) = fixture(&s, "example-lib", "", "");
    init(&s, "demo");
    ok(&s.chun("demo", &["add", "--yes", &format!("git:{url}@main")]));
    let config = format!("[submodule \"assets\"]\npath = assets\nurl = {remote}\n");
    let commit = submodule_commit(&s, "example-lib", &target, &["assets"], Some(&config));
    // Simulate a lock created by a version that allowed this tree.
    let old_lock = lock(&s, "demo").replace(&before, &commit);
    s.write("demo/chun.lock", &old_lock);
    ok(&s.chun("demo", &["cache", "clean"]));
    let result = s.chun("demo", &["install"]);
    assert_eq!(result.status.code(), Some(1));
    missing(
        &result,
        &[
            "example-lib",
            &url,
            &commit,
            "assets",
            &remote,
            "chun does not support Git submodules",
        ],
    );
    assert_eq!(lock(&s, "demo"), old_lock);
    assert!(!s.path(".cache/chun/git").exists());
}

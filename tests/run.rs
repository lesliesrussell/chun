// chun-bru
//! Outcome 1: zero-config start (`chun init`, `chun run`).
mod common;
use common::*;

#[test]
fn init_scaffolds_project() {
    let s = Sandbox::new("init");
    let o = s.chun(".", &["init", "demo"]);
    ok(&o);
    for f in [
        "demo/chun.toml",
        "demo/src/main.ss",
        "demo/src/demo/greet.sls",
        "demo/.gitignore",
    ] {
        assert!(s.path(f).is_file(), "missing {f}");
    }
    let manifest = std::fs::read_to_string(s.path("demo/chun.toml")).unwrap();
    assert!(manifest.contains("name = \"demo\""));
}

#[test]
fn init_refuses_existing_project_and_bad_names() {
    let s = Sandbox::new("init2");
    ok(&s.chun(".", &["init", "demo"]));
    let o = s.chun(".", &["init", "demo"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("already exists"));
    let o = s.chun(".", &["init", "Bad_Name"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("not a valid package name"),
        "{}",
        stderr(&o)
    );
}

#[test]
fn run_entry_compiles_imports_into_state_dir() {
    let s = Sandbox::new("run");
    ok(&s.chun(".", &["init", "demo"]));
    assert_eq!(ok(&s.chun("demo", &["run"])), "Hello, world!\n");
    assert!(
        s.path("demo/.chun/obj/src/demo/greet.so").is_file(),
        "imported library was not compiled"
    );
    assert_eq!(
        ok(&s.chun("demo", &["run", "--", "Chez"])),
        "Hello, Chez!\n"
    );
    // From a subdirectory, the project is still found.
    assert_eq!(ok(&s.chun("demo/src", &["run"])), "Hello, world!\n");
}

#[test]
fn run_recompiles_changed_library() {
    let s = Sandbox::new("recompile");
    ok(&s.chun(".", &["init", "demo"]));
    ok(&s.chun("demo", &["run"]));
    std::thread::sleep(std::time::Duration::from_millis(1100)); // mtime granularity
    let lib = s.path("demo/src/demo/greet.sls");
    let src = std::fs::read_to_string(&lib)
        .unwrap()
        .replace("Hello, ", "Howdy, ");
    std::fs::write(&lib, src).unwrap();
    assert_eq!(ok(&s.chun("demo", &["run"])), "Howdy, world!\n");
}

#[test]
fn run_file_with_args_exit_code_and_flush() {
    let s = Sandbox::new("args");
    s.write(
        "p.ss",
        "(import (chezscheme))\n(display (command-line-arguments))\n(exit (string->number (cadr (command-line-arguments))))\n",
    );
    let o = s.chun(".", &["run", "p.ss", "a", "7"]);
    assert_eq!(o.status.code(), Some(7));
    // Output without a trailing newline must survive exit through a pipe.
    assert_eq!(stdout(&o), "(a 7)");
}

#[test]
fn run_standalone_file_uses_sibling_libraries() {
    let s = Sandbox::new("standalone");
    s.write(
        "x/util.sls",
        "(library (util) (export twice) (import (chezscheme)) (define (twice x) (* 2 x)))",
    );
    s.write(
        "x/main.ss",
        "(import (chezscheme) (util)) (display (twice 21))",
    );
    assert_eq!(ok(&s.chun(".", &["run", "x/main.ss"])), "42");
    // Objects go to the cache, not next to the script.
    assert!(!s.path("x/util.so").exists());
    assert!(!s.path("x/.chun").exists());
}

#[test]
fn uncaught_error_exits_1_with_message() {
    let s = Sandbox::new("err");
    s.write(
        "bad.ss",
        "(import (chezscheme))\n(display \"partial\")\n(car 5)\n",
    );
    let o = s.chun(".", &["run", "bad.ss"]);
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(stdout(&o), "partial\n");
    assert!(
        stderr(&o).contains("Exception in car: 5 is not a pair"),
        "{}",
        stderr(&o)
    );
}

#[test]
fn missing_library_explains_fix() {
    let s = Sandbox::new("missing");
    ok(&s.chun(".", &["init", "demo"]));
    s.write("demo/src/main.ss", "(import (chezscheme) (demo nope))\n");
    let o = s.chun("demo", &["run"]);
    assert_eq!(o.status.code(), Some(1));
    let e = stderr(&o);
    assert!(e.contains("library (demo nope) not found"), "{e}");
    assert!(e.contains("hint:") && e.contains("/src"), "{e}");
}

#[test]
fn run_outside_project_without_file_fails_clearly() {
    let s = Sandbox::new("noproj");
    let o = s.chun(".", &["run"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("no chun.toml found"), "{}", stderr(&o));
}

#[test]
fn run_works_with_chez_hidden() {
    let s = Sandbox::new("nochez");
    ok(&s.chun(".", &["init", "demo"]));
    let exe = std::path::Path::new(chun());
    if let Some(o) = no_chez_sandbox(exe, &s.path("demo"), &["run", "--", "bare"], &s.dir) {
        assert_eq!(ok(&o), "Hello, bare!\n");
    }
}

// chun-icx
#[test]
fn deleted_library_is_not_loaded_from_stale_object() {
    let s = Sandbox::new("stale");
    ok(&s.chun(".", &["init", "demo"]));
    ok(&s.chun("demo", &["run"]));
    std::fs::remove_file(s.path("demo/src/demo/greet.sls")).unwrap();
    let o = s.chun("demo", &["run"]);
    assert_eq!(
        o.status.code(),
        Some(1),
        "ran from a stale object: {}",
        stdout(&o)
    );
    assert!(
        stderr(&o).contains("library (demo greet) not found"),
        "{}",
        stderr(&o)
    );
}

// chun-icx
#[test]
fn manifest_rejects_outside_lib_dirs_and_bad_names() {
    let s = Sandbox::new("manifest");
    ok(&s.chun(".", &["init", "demo"]));
    let m = std::fs::read_to_string(s.path("demo/chun.toml")).unwrap();
    for (from, to, msg) in [
        (
            "libs = [\"src\"]",
            "libs = [\"src\", \"../shared\"]",
            "must be a relative path inside the project",
        ),
        (
            "libs = [\"src\"]",
            "libs = [\"/tmp\"]",
            "must be a relative path inside the project",
        ),
        ("name = \"demo\"", "name = \"../../x\"", "package name"),
    ] {
        std::fs::write(s.path("demo/chun.toml"), m.replace(from, to)).unwrap();
        let o = s.chun("demo", &["run"]);
        assert_eq!(o.status.code(), Some(1));
        assert!(stderr(&o).contains(msg), "{}", stderr(&o));
    }
}

// chun-7e3
#[test]
fn project_r7rs_libraries_are_converted() {
    let s = Sandbox::new("r7proj");
    ok(&s.chun(".", &["init", "demo"]));
    s.write(
        "demo/src/demo/shapes.sld",
        r#"(define-library (demo shapes)
  (export area (rename area square-area) where)
  (import (rnrs))
  (include "shapes-impl.scm")
  (cond-expand (chezscheme (begin (define where "chez"))) (else (begin (define where "?")))))"#,
    );
    s.write(
        "demo/src/demo/shapes-impl.scm",
        "(define (area s) (* s s))\n",
    );
    s.write(
        "demo/src/main.ss",
        "(import (rnrs) (demo shapes))\n(display (list (area 3) (square-area 4) where))\n",
    );
    assert_eq!(ok(&s.chun("demo", &["run"])), "(9 16 chez)");
    s.write(
        "demo/test/shapes.test.ss",
        "(import (rnrs) (chun test) (demo shapes))\n(test \"area\" (assert-equal 25 (area 5)))\n",
    );
    ok(&s.chun("demo", &["test"]));
    ok(&s.chun("demo", &["build"]));
    assert_eq!(
        ok(&s.cmd(s.path("demo/build/demo").to_str().unwrap(), ".", &[])),
        "(9 16 chez)"
    );

    // Editing an included file is picked up.
    s.write(
        "demo/src/demo/shapes-impl.scm",
        "(define (area s) (+ s s))\n",
    );
    assert_eq!(ok(&s.chun("demo", &["run"])), "(6 8 chez)");

    // A broken library names the file; two files for one library are refused.
    s.write(
        "demo/src/demo/broken.sld",
        "(define-library (demo broken) (export) (import (rnrs)) (include \"nope.scm\"))",
    );
    let o = s.chun("demo", &["run"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("src/demo/broken.sld"), "{}", stderr(&o));
    std::fs::remove_file(s.path("demo/src/demo/broken.sld")).unwrap();
    s.write(
        "demo/src/demo/again.sld",
        "(define-library (demo shapes) (export) (import (rnrs)))",
    );
    let o = s.chun("demo", &["run"]);
    assert!(
        stderr(&o).contains("both define library (demo shapes)"),
        "{}",
        stderr(&o)
    );
    std::fs::remove_file(s.path("demo/src/demo/again.sld")).unwrap();

    // Deleting the library makes it disappear (no stale converted copy).
    std::fs::remove_file(s.path("demo/src/demo/shapes.sld")).unwrap();
    let o = s.chun("demo", &["run"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("library (demo shapes) not found"),
        "{}",
        stderr(&o)
    );
}

// chun-01y
#[test]
fn project_r7rs_concurrency_symlinks_and_bad_names() {
    let s = Sandbox::new("r7more");
    ok(&s.chun(".", &["init", "demo"]));
    let mut imports = String::new();
    for i in 0..8 {
        s.write(
            &format!("demo/src/demo/l{i}.sld"),
            &format!("(define-library (demo l{i}) (export v{i}) (import (rnrs)) (begin (define v{i} {i})))"),
        );
        imports += &format!(" (demo l{i})");
    }
    s.write(
        "demo/src/main.ss",
        &format!("(import (rnrs){imports})\n(display (+ v0 v7))\n"),
    );
    // Parallel commands in one project all succeed (fresh state each round).
    for _ in 0..3 {
        let _ = std::fs::remove_dir_all(s.path("demo/.chun"));
        std::thread::scope(|sc| {
            let hs: Vec<_> = (0..6)
                .map(|_| sc.spawn(|| s.chun("demo", &["run"])))
                .collect();
            for h in hs {
                assert_eq!(ok(&h.join().unwrap()), "7");
            }
        });
    }
    let leftovers: Vec<_> = std::fs::read_dir(s.path("demo/.chun"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("r7.tmp") || n.starts_with("r7.stage"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // A symlinked .sld is converted, like Chez follows symlinked .sls.
    s.write(
        "demo/elsewhere/sym.sld",
        "(define-library (demo sym) (export s) (import (rnrs)) (begin (define s 's)))",
    );
    std::os::unix::fs::symlink(
        s.path("demo/elsewhere/sym.sld"),
        s.path("demo/src/demo/sym.sld"),
    )
    .unwrap();
    s.write(
        "demo/src/main.ss",
        "(import (rnrs) (demo sym))\n(display s)\n",
    );
    assert_eq!(ok(&s.chun("demo", &["run"])), "s");

    // Names differing only in case are refused; an empty name is an error.
    s.write(
        "demo/src/demo/Big.sld",
        "(define-library (demo L0) (export) (import (rnrs)))",
    );
    let o = s.chun("demo", &["run"]);
    assert!(stderr(&o).contains("differ only in case"), "{}", stderr(&o));
    std::fs::remove_file(s.path("demo/src/demo/Big.sld")).unwrap();
    s.write(
        "demo/src/demo/empty.sld",
        "(define-library () (export) (import (rnrs)))",
    );
    let o = s.chun("demo", &["run"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("src/demo/empty.sld"), "{}", stderr(&o));
}

// chun-4ud
#[test]
fn run_watch_reruns_on_change() {
    use std::io::Read;
    let s = Sandbox::new("watch");
    ok(&s.chun(".", &["init", "demo"]));
    s.write(
        "demo/src/demo/msg.sls",
        "(library (demo msg) (export msg) (import (rnrs)) (define msg \"one\"))",
    );
    s.write(
        "demo/src/main.ss",
        "(import (rnrs) (demo msg))\n(display msg) (newline)\n",
    );
    let mut child = std::process::Command::new(chun())
        .args(["run", "--watch"])
        .current_dir(s.path("demo"))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    s.write(
        "demo/src/demo/msg.sls",
        "(library (demo msg) (export msg) (import (rnrs)) (define msg \"two\"))",
    );
    std::thread::sleep(std::time::Duration::from_millis(2000));
    child.kill().unwrap();
    child.wait().unwrap();
    let (mut out, mut err) = (String::new(), String::new());
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    assert_eq!(out, "one\ntwo\n", "stderr: {err}");
    assert!(
        err.contains("src/demo/msg.sls changed; restarting"),
        "{err}"
    );
    assert!(
        err.contains("exited with code 0; waiting for changes"),
        "{err}"
    );
}

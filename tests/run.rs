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

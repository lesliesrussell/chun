// chun-il6
//! Outcome 2: `chun build` makes one self-contained, whole-program executable.
mod common;
use common::*;
use std::path::Path;

fn built_demo(tag: &str) -> Sandbox {
    let s = Sandbox::new(tag);
    ok(&s.chun(".", &["init", "demo"]));
    let out = ok(&s.chun("demo", &["build"]));
    assert!(out.starts_with("Built build/demo ("), "{out}");
    s
}

#[test]
fn build_output_runs_without_project_or_chez() {
    let s = built_demo("build");
    // Move the binary away and delete the whole project, including .chun.
    std::fs::create_dir_all(s.path("elsewhere")).unwrap();
    std::fs::rename(s.path("demo/build/demo"), s.path("elsewhere/demo")).unwrap();
    std::fs::remove_dir_all(s.path("demo")).unwrap();
    let exe = s.path("elsewhere/demo");
    let exe = exe.to_str().unwrap();
    assert_eq!(ok(&s.cmd(exe, "elsewhere", &["Chez"])), "Hello, Chez!\n");
    if let Some(o) = no_chez_sandbox(Path::new(exe), &s.path("elsewhere"), &["bare"], &s.dir) {
        assert_eq!(ok(&o), "Hello, bare!\n");
    }
    if cfg!(target_os = "macos") {
        let o = s.cmd("/usr/bin/otool", ".", &["-L", exe]);
        for line in stdout(&o).lines().skip(1) {
            assert!(
                line.trim_start().starts_with("/usr/lib/"),
                "non-system library: {line}"
            );
        }
    }
}

#[test]
fn build_output_exit_codes_args_and_errors() {
    let s = Sandbox::new("build-exit");
    ok(&s.chun(".", &["init", "demo"]));
    s.write(
        "demo/src/main.ss",
        r#"(import (chezscheme))
(define args (command-line-arguments))
(display (length args))
(cond [(member "boom" args) (vector-ref (vector) 1)]
      [(member "seven" args) (exit 7)])
"#,
    );
    ok(&s.chun("demo", &["build"]));
    let exe = s.path("demo/build/demo");
    let exe = exe.to_str().unwrap();
    let o = s.cmd(exe, ".", &["a", "seven"]);
    assert_eq!((o.status.code(), stdout(&o).as_str()), (Some(7), "2"));
    let o = s.cmd(exe, ".", &["boom"]);
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(stdout(&o), "1\n");
    assert!(
        stderr(&o).contains("Exception in vector-ref"),
        "{}",
        stderr(&o)
    );
}

#[test]
fn build_is_whole_program() {
    // With whole-program compilation the project's libraries are folded into
    // the program and are not registered at run time, so `environment` cannot
    // find them even though their code is inside the executable.
    let s = Sandbox::new("wpo");
    ok(&s.chun(".", &["init", "demo"]));
    s.write(
        "demo/src/main.ss",
        r#"(import (chezscheme) (demo greet))
(display (greet "wpo"))
(display (guard (e [#t " lib-hidden"]) (environment '(demo greet)) " lib-visible"))
"#,
    );
    assert_eq!(ok(&s.chun("demo", &["run"])), "Hello, wpo! lib-visible");
    ok(&s.chun("demo", &["build"]));
    let exe = s.path("demo/build/demo");
    assert_eq!(
        ok(&s.cmd(exe.to_str().unwrap(), ".", &[])),
        "Hello, wpo! lib-hidden"
    );
    assert!(
        s.path("demo/.chun/obj-build/O2/src/demo/greet.wpo")
            .is_file()
    );
}

#[test]
fn build_out_flag_and_optimize_level() {
    let s = Sandbox::new("build-out");
    ok(&s.chun(".", &["init", "demo"]));
    ok(&s.chun(
        "demo",
        &["build", "-o", "dist/app", "--optimize-level", "3"],
    ));
    let exe = s.path("demo/dist/app");
    assert_eq!(
        ok(&s.cmd(exe.to_str().unwrap(), ".", &[])),
        "Hello, world!\n"
    );
    assert!(s.path("demo/.chun/obj-build/O3").is_dir());
    let o = s.chun("demo", &["build", "--optimize-level", "9"]);
    assert_eq!(o.status.code(), Some(1));
}

#[test]
fn build_reports_compile_errors() {
    let s = Sandbox::new("build-err");
    ok(&s.chun(".", &["init", "demo"]));
    s.write(
        "demo/src/demo/greet.sls",
        "(library (demo greet) (export greet) (import (chezscheme)) (define (greet x) (+ x))) )",
    );
    let o = s.chun("demo", &["build"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("greet.sls"),
        "error should name the file: {}",
        stderr(&o)
    );
    assert!(!s.path("demo/build/demo").exists());
}

#[test]
fn build_without_c_compiler_says_how_to_fix() {
    let s = Sandbox::new("nocc");
    ok(&s.chun(".", &["init", "demo"]));
    let o = s.cmd_env(chun(), "demo", &["build"], &[("CC", "/nonexistent/cc")]);
    assert_eq!(o.status.code(), Some(1));
    let e = stderr(&o);
    assert!(
        e.contains("C compiler `/nonexistent/cc` not found") && e.contains("hint:"),
        "{e}"
    );
}

// chun-vmg
#[test]
fn build_writes_license_notice_beside_executable() {
    let s = built_demo("notice");
    let n = std::fs::read_to_string(s.path("demo/build/demo.NOTICE")).expect("NOTICE written");
    for needle in [
        "NOTICE for `demo`",
        "KEEP THIS FILE WITH THE EXECUTABLE",
        "WHAT YOU MUST DO WHEN YOU GIVE THE EXECUTABLE TO ANYONE ELSE",
        "Copyright 1984-2026 Cisco Systems, Inc.", // Chez NOTICE, verbatim
        "TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION", // Apache 2.0 text
        "Copyright (c) 2011-2020, Yann Collet",    // LZ4
        "Jean-loup Gailly and Mark Adler",         // zlib
        "Dipanwita Sarkar",                        // Nanopass
        "UNICODE LICENSE V3",
    ] {
        assert!(n.contains(needle), "NOTICE lacks {needle:?}");
    }
    // -o elsewhere: the NOTICE follows the executable, named after it.
    ok(&s.chun("demo", &["build", "-o", "dist/tool"]));
    assert!(s.path("demo/dist/tool.NOTICE").is_file());
}

// chun-05e
#[test]
fn petite_build_is_smaller_has_no_compiler_and_still_evals() {
    let s = Sandbox::new("petite");
    ok(&s.chun(".", &["init", "demo"]));
    s.write(
        "demo/src/main.ss",
        r#"(import (chezscheme) (demo greet))
(display (greet "p"))
(display (eval '(* 6 7)))
(display (guard (e [#t (condition-message e)]) (compile '(lambda (x) x)) (compile-file "missing.ss") "compiler"))
"#,
    );
    ok(&s.chun("demo", &["build", "-o", "build/full"]));
    ok(&s.chun("demo", &["build", "--petite", "-o", "build/small"]));
    let full = s.path("demo/build/full");
    let small = s.path("demo/build/small");
    let o = ok(&s.cmd(small.to_str().unwrap(), ".", &[]));
    assert_eq!(o, "Hello, p!42compile package is not loaded");
    let o = ok(&s.cmd(full.to_str().unwrap(), ".", &[]));
    assert!(
        o.starts_with("Hello, p!42") && !o.contains("not loaded"),
        "{o}"
    );
    let size = |p: &std::path::Path| std::fs::metadata(p).unwrap().len();
    assert!(
        size(&full) - size(&small) > 800_000,
        "petite saved only {} bytes",
        size(&full) - size(&small)
    );
    if let Some(o) = no_chez_sandbox(&small, &s.dir, &[], &s.dir) {
        assert_eq!(ok(&o), "Hello, p!42compile package is not loaded");
    }
}

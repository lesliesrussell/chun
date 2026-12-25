// chun-nwo
//! A program whose output nobody reads any more ends by itself, soon.
mod common;
use common::*;

// `display` writes at a newline; without one the text is still waiting at the end.
const MAIN: &str = r#"(import (chezscheme))
(define what (car (command-line-arguments)))
(sleep (make-time 'time-duration 200000000 0))
(cond [(string=? what "short") (display "hello\n")]
      [(string=? what "long") (let loop ([i 0]) (when (< i 100000) (display "hello hello\n") (loop (+ i 1))))]
      [(string=? what "seven") (display "hello") (exit 7)]
      [(string=? what "error") (display "hello") (error 'main "went wrong")]
      [(string=? what "warning") (display "hello") (warning 'main "take care")]
      [(string=? what "caught") (guard (c [(i/o-write-error? c) (exit 5)]) (display "hello\n"))])
"#;

fn check(s: &Sandbox, exe: &str, before: &str) {
    let status = |what: &str, redirect: &str| {
        s.status_when_piped(exe, "demo", &format!("{before} {what}"), redirect)
    };
    let err = || std::fs::read_to_string(s.path("err")).unwrap();
    // The reader has gone: quiet, and the status a shell gives for SIGPIPE.
    assert_eq!(status("short", "| true"), "141");
    assert_eq!(err(), "");
    assert_eq!(status("long", "| true"), "141");
    assert_eq!(err(), "");
    assert_eq!(status("warning", "| true"), "141");
    // A failure keeps its own status and message.
    assert_eq!(status("seven", "| true"), "7");
    assert_eq!(status("error", "| true"), "1");
    assert!(err().contains("went wrong"), "{}", err());
    // The program may still handle it itself.
    assert_eq!(status("caught", "| true"), "5");
    // Output that cannot be written for another reason is an error, and said.
    assert_eq!(status("short", "1</dev/null"), "1");
    assert!(err().contains("bad file descriptor"), "{}", err());
    // With a reader nothing changes.
    assert_eq!(status("short", "| cat >/dev/null"), "0");
    assert_eq!(status("long", "| cat >/dev/null"), "0");
}

#[test]
fn built_program_ends_when_its_reader_is_gone() {
    let s = Sandbox::new("closed-build");
    ok(&s.chun(".", &["init", "demo"]));
    s.write("demo/src/main.ss", MAIN);
    ok(&s.chun("demo", &["build"]));
    check(&s, "build/demo", "");
}

#[test]
fn chun_run_ends_when_its_reader_is_gone() {
    let s = Sandbox::new("closed-run");
    ok(&s.chun(".", &["init", "demo"]));
    s.write("demo/src/main.ss", MAIN);
    check(&s, chun(), "run --");
}

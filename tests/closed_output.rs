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
      [(string=? what "caught") (guard (c [(i/o-write-error? c) (exit 5)]) (display "hello\n"))]
      [(string=? what "256") (display "hello") (exit 256)]
      [(string=? what "handler-prints")
       (let ([old (exit-handler)]) (exit-handler (lambda args (display "bye\n") (apply old args))))
       (display "hello")]
      [(string=? what "handler-raises")
       (exit-handler (lambda args (error 'handler "in the handler")))
       (error 'main "went wrong")]
      [(string=? what "handler-recovers")
       (let ([old (exit-handler)] [n 0] [again #f])
         (call/cc (lambda (k) (set! again k)))
         (set! n (+ n 1))
         (exit-handler (lambda args (again #f)))
         (when (< n 5) (error 'main "try again"))
         (exit-handler old)
         (display n)
         (exit (+ n 10)))]
      [(string=? what "printer-warns")
       (let ()
         (define-record-type thing (fields a))
         (record-writer (record-type-descriptor thing)
           (lambda (r p wr) (warning 'writer "careful") (display "<thing>" p)))
         (error 'main "bad value" (make-thing 1)))]
      [(member what '("printer" "printer-warning"))
       (let ()
         (define-record-type thing (fields a))
         (record-writer (record-type-descriptor thing) (lambda (r p wr) (wr (car (thing-a r)) p)))
         ((if (string=? what "printer") error warning) 'main "bad value" (make-thing 'not-a-pair)))])
"#;

fn check(s: &Sandbox, exe: &str, before: &[&str]) {
    let run =
        |what: &str, out: Out| s.run_writing_to(out, exe, "demo", &[before, &[what]].concat());
    let ends = |what: &str, out: Out, status: i32, says: &str| {
        let (st, err) = run(what, out);
        assert_eq!(st, Some(status), "{what}: {err}");
        if says.is_empty() {
            assert_eq!(err, "", "{what}");
        } else {
            assert!(err.contains(says), "{what}: {err}");
        }
    };
    // The reader has gone: quiet, and the status a shell gives for SIGPIPE.
    ends("short", Out::ReaderGone, 141, "");
    ends("long", Out::ReaderGone, 141, "");
    ends("256", Out::ReaderGone, 141, "");
    ends("handler-prints", Out::ReaderGone, 141, "");
    ends("warning", Out::ReaderGone, 141, "take care");
    // A failure keeps its own status and message.
    ends("seven", Out::ReaderGone, 7, "");
    ends("error", Out::ReaderGone, 1, "went wrong");
    // The program may still handle it itself.
    ends("caught", Out::ReaderGone, 5, "");
    // Output that cannot be written for another reason is an error, and said.
    ends("short", Out::Unwritable, 1, "bad file descriptor");
    ends("seven", Out::Unwritable, 7, "bad file descriptor");
    // With a reader nothing changes.
    ends("short", Out::Read, 0, "");
    ends("long", Out::Read, 0, "");
    ends("seven", Out::Read, 7, "");
    ends("handler-prints", Out::Read, 0, "");
    // A handler or a printer that raises neither loops nor hides the error.
    ends("handler-raises", Out::Read, 1, "went wrong");
    ends("handler-raises", Out::Read, 1, "in the handler");
    ends("handler-recovers", Out::Read, 15, "try again");
    ends("printer-warns", Out::Read, 1, "careful");
    ends(
        "printer-warns",
        Out::Read,
        1,
        "bad value with irritant <thing>",
    );
    // One lost write is told once.
    let (_, err) = run("long", Out::Unwritable);
    assert_eq!(err.matches("bad file descriptor").count(), 1, "{err}");
    ends("printer", Out::Read, 1, "not-a-pair is not a pair");
    ends("printer-warning", Out::Read, 0, "not-a-pair is not a pair");
}

#[test]
fn built_program_ends_when_its_reader_is_gone() {
    let s = Sandbox::new("closed-build");
    ok(&s.chun(".", &["init", "demo"]));
    s.write("demo/src/main.ss", MAIN);
    ok(&s.chun("demo", &["build"]));
    let exe = s.path("demo/build/demo");
    check(&s, exe.to_str().unwrap(), &[]);
}

#[test]
fn chun_run_ends_when_its_reader_is_gone() {
    let s = Sandbox::new("closed-run");
    ok(&s.chun(".", &["init", "demo"]));
    s.write("demo/src/main.ss", MAIN);
    check(&s, chun(), &["run", "--"]);
}

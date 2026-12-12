// chun-hcy
//! Outcome 4: `chun test` discovers, runs in parallel, reports, exits non-zero.
mod common;
use common::*;
use std::time::Instant;

fn project(tag: &str) -> Sandbox {
    let s = Sandbox::new(tag);
    ok(&s.chun(".", &["init", "demo"]));
    s
}

fn json(o: &std::process::Output) -> serde_json::Value {
    serde_json::from_slice(&o.stdout)
        .unwrap_or_else(|e| panic!("invalid JSON ({e}):\n{}", stdout(o)))
}

#[test]
fn scaffolded_tests_pass() {
    let s = project("t-pass");
    let out = ok(&s.chun("demo", &["test"]));
    assert!(out.contains("PASS  test/greet.test.ss (2 tests"), "{out}");
    assert!(out.contains("2 passed, 0 failed"), "{out}");
}

#[test]
fn failures_exit_1_with_details() {
    let s = project("t-fail");
    s.write(
        "demo/test/math.test.ss",
        "(import (chezscheme) (chun test))\n(describe \"math\" (test \"adds\" (assert-equal 4 (+ 2 1))))\n",
    );
    let o = s.chun("demo", &["test"]);
    assert_eq!(o.status.code(), Some(1));
    let out = stdout(&o);
    assert!(out.contains("FAIL  test/math.test.ss"), "{out}");
    assert!(out.contains("✗ math > adds"), "{out}");
    assert!(
        out.contains("expression: (+ 2 1)")
            && out.contains("expected:   4")
            && out.contains("actual:     3"),
        "{out}"
    );
    assert!(
        out.contains("PASS  test/greet.test.ss"),
        "other files still run: {out}"
    );
}

#[test]
fn crashing_file_and_empty_file_are_errors() {
    let s = project("t-err");
    s.write(
        "demo/test/crash.test.ss",
        "(import (chezscheme) (chun test))\n(car 1)\n",
    );
    s.write(
        "demo/test/empty.test.ss",
        "(import (chezscheme) (chun test))\n",
    );
    let o = s.chun("demo", &["test", "--json"]);
    assert_eq!(o.status.code(), Some(1));
    let v = json(&o);
    let file = |p: &str| {
        v["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == p)
            .unwrap()
            .clone()
    };
    let crash = file("test/crash.test.ss");
    assert_eq!(crash["status"], "error");
    assert_eq!(crash["exit_code"], 1);
    assert!(
        crash["stderr"]
            .as_str()
            .unwrap()
            .contains("Exception in car")
    );
    assert_eq!(file("test/empty.test.ss")["status"], "error");
    assert_eq!(file("test/greet.test.ss")["status"], "pass");
}

#[test]
fn json_output_is_complete() {
    let s = project("t-json");
    s.write(
        "demo/test/x.test.ss",
        "(import (chezscheme) (chun test))\n(display \"out\\t\\\"q\\\"\")\n(test \"tab\\tname\" (assert-true #f))\n(test \"fine\" (assert-false #f))\n",
    );
    let o = s.chun("demo", &["test", "--json"]);
    assert_eq!(o.status.code(), Some(1));
    let v = json(&o);
    assert_eq!(v["version"], 1);
    assert_eq!(v["ok"], false);
    assert_eq!(v["summary"]["tests_passed"], 3);
    assert_eq!(v["summary"]["tests_failed"], 1);
    assert_eq!(v["summary"]["files"], 2);
    let x = &v["files"][1];
    assert_eq!(x["path"], "test/x.test.ss");
    assert_eq!(x["status"], "fail");
    assert_eq!(x["stdout"], "out\t\"q\"");
    assert_eq!(x["tests"][0]["name"], "tab\tname");
    assert_eq!(x["tests"][0]["status"], "fail");
    assert!(
        x["tests"][0]["message"]
            .as_str()
            .unwrap()
            .contains("assert-true failed")
    );
    assert_eq!(x["tests"][1]["status"], "pass");
}

#[test]
fn files_run_in_parallel() {
    let s = project("t-par");
    for i in 0..4 {
        s.write(
            &format!("demo/test/slow{i}.test.ss"),
            "(import (chezscheme) (chun test))\n(test \"sleeps\" (sleep (make-time 'time-duration 0 1)))\n",
        );
    }
    let t0 = Instant::now();
    let out = ok(&s.chun("demo", &["test", "slow", "-j", "4"]));
    let secs = t0.elapsed().as_secs_f64();
    assert!(out.contains("4 passed"), "{out}");
    assert!(
        secs < 2.5,
        "4 x 1s files with -j 4 took {secs:.2}s; not parallel"
    );
}

#[test]
fn timeout_kills_hung_file() {
    let s = project("t-timeout");
    s.write(
        "demo/test/hang.test.ss",
        "(import (chezscheme) (chun test))\n(test \"hangs\" (let loop () (loop)))\n",
    );
    let o = s.chun("demo", &["test", "hang", "--timeout", "1", "--json"]);
    assert_eq!(o.status.code(), Some(1));
    let v = json(&o);
    assert_eq!(v["files"][0]["status"], "timeout");
}

#[test]
fn filters_helpers_and_no_tests() {
    let s = project("t-filter");
    // Libraries under test/ are importable from tests.
    s.write(
        "demo/test/helpers.sls",
        "(library (helpers) (export two) (import (chezscheme)) (define two 2))",
    );
    s.write(
        "demo/test/h.test.ss",
        "(import (chezscheme) (chun test) (helpers))\n(test \"two\" (assert-equal 2 two))\n",
    );
    let out = ok(&s.chun("demo", &["test", "h.test"]));
    assert!(
        out.contains("PASS  test/h.test.ss") && !out.contains("greet"),
        "{out}"
    );
    let o = s.chun("demo", &["test", "zzz"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("no test files found"), "{}", stderr(&o));
}

// chun-icx
#[test]
fn early_exit_zero_is_not_a_pass() {
    let s = project("t-early");
    s.write(
        "demo/test/early.test.ss",
        "(import (chezscheme) (chun test))\n(test \"one\" (assert-true #t))\n(test \"two\" (exit 0))\n(test \"three\" (assert-equal 1 2))\n",
    );
    let o = s.chun("demo", &["test", "early", "--json"]);
    assert_eq!(o.status.code(), Some(1));
    let v = json(&o);
    assert_eq!(v["files"][0]["status"], "error");
    assert!(
        v["files"][0]["note"]
            .as_str()
            .unwrap()
            .contains("before reaching its end")
    );
}

// chun-icx
#[test]
fn hanging_import_respects_timeout() {
    let s = project("t-prephang");
    s.write(
        "demo/test/loop.sls",
        "(library (loop) (export m) (import (chezscheme))\n  (define-syntax m (lambda (x) (let f () (f)))) (define dummy (m)))",
    );
    s.write(
        "demo/test/h.test.ss",
        "(import (chezscheme) (chun test) (loop))\n(test \"t\" (assert-true #t))\n",
    );
    let t0 = Instant::now();
    let o = s.chun("demo", &["test", "h.test", "--timeout", "1", "--json"]);
    assert!(t0.elapsed().as_secs() < 10, "chun test hung");
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(json(&o)["files"][0]["status"], "timeout");
}

// chun-v1y
#[test]
fn plain_run_of_a_failing_test_file_exits_1() {
    let s = project("t-plainrun");
    // Passing file: exit 0.
    ok(&s.chun("demo", &["run", "test/greet.test.ss"]));
    s.write(
        "demo/test/bad.test.ss",
        "(import (chezscheme) (chun test))\n(test \"no\" (assert-true #f))\n(test \"yes\" (assert-true #t))\n",
    );
    let o = s.chun("demo", &["run", "test/bad.test.ss"]);
    assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
    assert!(
        stdout(&o).contains("FAIL no") && stdout(&o).contains("PASS yes"),
        "{}",
        stdout(&o)
    );
    // An explicit (exit) after a failure is still a failure; other codes pass through.
    s.write(
        "demo/test/bad2.test.ss",
        "(import (chezscheme) (chun test))\n(test \"no\" (assert-true #f))\n(exit)\n",
    );
    assert_eq!(
        s.chun("demo", &["run", "test/bad2.test.ss"]).status.code(),
        Some(1)
    );
    s.write(
        "demo/test/bad3.test.ss",
        "(import (chezscheme) (chun test))\n(test \"no\" (assert-true #f))\n(exit 7)\n",
    );
    assert_eq!(
        s.chun("demo", &["run", "test/bad3.test.ss"]).status.code(),
        Some(7)
    );
}

// chun-5lt
#[test]
fn skip_only_and_per_test_timeouts() {
    let s = project("t-skiponly");
    s.write(
        "demo/test/x.test.ss",
        r#"(import (chezscheme) (chun test))
(test "ok" (assert-true #t))
(test-skip "skipped" (assert-true #f))
(test-only "focused" (assert-equal 1 1))
(test "raises inside a limited test" (assert-raises (car '())))
(test-timeout 200 "spins" (let loop () (loop)))
"#,
    );
    let o = s.chun("demo", &["test", "x.test"]);
    assert_eq!(o.status.code(), Some(1));
    let out = stdout(&o);
    assert!(
        out.contains("- skipped (skipped)") && out.contains("✗ spins"),
        "{out}"
    );
    assert!(out.contains("timed out after 200 ms"), "{out}");
    assert!(out.contains("3 passed, 1 failed, 1 skipped"), "{out}");

    // --only: just the test-only test runs, so the spinning one is skipped.
    let out = ok(&s.chun("demo", &["test", "x.test", "--only"]));
    assert!(out.contains("1 passed, 0 failed, 4 skipped"), "{out}");

    // The default per-test limit applies to plain `test` too.
    s.write(
        "demo/test/slow.test.ss",
        "(import (chezscheme) (chun test))\n(test \"spins\" (let loop () (loop)))\n",
    );
    let o = s.chun(
        "demo",
        &["test", "slow.test", "--test-timeout", "300", "--json"],
    );
    assert_eq!(o.status.code(), Some(1));
    let j = json(&o);
    assert_eq!(j["summary"]["tests_failed"], 1);
    assert_eq!(j["summary"]["tests_skipped"], 0);
    let t = &j["files"][0]["tests"][0];
    assert_eq!(t["status"], "fail");
    assert!(
        t["message"]
            .as_str()
            .unwrap()
            .contains("timed out after 300 ms")
    );
}

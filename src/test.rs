// chun-hcy
//! `chun test`: discover `*.test.ss` files, run each in its own process (in
//! parallel), report results readably or as JSON, exit non-zero on failure.

use crate::fail;
use crate::project::{self, Project};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const USAGE: &str = "usage: chun test [FILTER...] [--json] [-j N] [--timeout SECS] [--test-timeout MS] [--only] [--watch] [--verbose]";
const SUFFIXES: &[&str] = &[".test.ss", ".test.sps", ".test.scm"];
/// Never searched for tests.
const SKIP_DIRS: &[&str] = &["build", "target", "node_modules"];

struct Opts {
    filters: Vec<String>,
    json: bool,
    jobs: usize,
    timeout: Duration,
    verbose: bool,
    // chun-5lt
    test_timeout_ms: u64,
    only: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Status {
    Pass,
    Fail,
    Error,
    Timeout,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Pass => "pass",
            Status::Fail => "fail",
            Status::Error => "error",
            Status::Timeout => "timeout",
        }
    }
}

struct Case {
    name: String,
    pass: bool,
    skip: bool, // chun-5lt: skipped tests neither pass nor fail
    ms: u64,
    message: String,
}

struct FileResult {
    rel: String,
    status: Status,
    exit_code: Option<i32>,
    ms: u64,
    cases: Vec<Case>,
    stdout: String,
    stderr: String,
    note: Option<String>,
}

pub fn main(args: &[String]) -> i32 {
    let opts = parse_args(args);
    let cwd = std::env::current_dir().unwrap();
    let p = match Project::find(&cwd) {
        Some(Ok(p)) => p,
        Some(Err(e)) => fail(&e, None),
        None => fail(
            "no chun.toml found here or in any parent directory",
            Some("`chun test` runs a project's tests; create one with `chun init`"),
        ),
    };
    let mut files = Vec::new();
    discover(&p.root, &p.root, &mut files);
    files.sort();
    let files: Vec<PathBuf> = files
        .into_iter()
        .filter(|f| {
            let rel = rel(&p.root, f);
            opts.filters.is_empty() || opts.filters.iter().any(|flt| rel.contains(flt.as_str()))
        })
        .collect();
    if files.is_empty() {
        let what = if opts.filters.is_empty() {
            String::new()
        } else {
            format!(" matching {:?}", opts.filters)
        };
        fail(
            &format!("no test files found{what}"),
            Some("test files are named *.test.ss (or .test.sps/.test.scm) anywhere in the project"),
        );
    }

    let started = Instant::now();
    let work = p.state_dir().join("test");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work)
        .unwrap_or_else(|e| fail(&format!("cannot create {}: {e}", work.display()), None));
    let mut extra = Vec::new();
    if p.root.join("test").is_dir() {
        extra.push(p.root.join("test"));
    }
    let lock = project::lock(&p.state_dir()); // chun-01y: until imports are compiled
    crate::add::prepare(&p, false);
    let objdir = p.state_dir().join("obj");
    let dirs = p.library_dirs(&objdir, &extra);
    project::prune_stale_objects(&dirs); // chun-icx
    let lib_args = project::lib_args(&dirs, &objdir);
    let exe = std::env::current_exe()
        .unwrap_or_else(|e| fail(&format!("cannot locate the chun binary: {e}"), None));

    // Compile shared imports once, serially (see driver.ss test-prepare).
    let mut prep = Command::new(&exe);
    prep.arg("__driver")
        .arg("test-prepare")
        .args(&lib_args)
        .arg("--")
        .args(&files);
    // chun-icx: bounded by the same timeout. Failures here are re-reported
    // by each worker, which compiles (and fails) the same imports itself.
    if let Ok(mut child) = prep.stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        let t0 = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) if t0.elapsed() > opts.timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    eprintln!(
                        "warning: compiling test imports timed out after {}s; files will report their own errors",
                        opts.timeout.as_secs()
                    );
                    break;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    drop(lock); // chun-01y: objects are fresh; workers only read them
    let results = run_parallel(&exe, &lib_args, &files, &p.root, &work, &opts);
    let elapsed = started.elapsed().as_millis() as u64;
    let ok = results.iter().all(|r| r.status == Status::Pass);
    if opts.json {
        println!("{}", to_json(&results, elapsed, ok));
    } else {
        print_summary(&results, elapsed);
    }
    if ok { 0 } else { 1 }
}

fn parse_args(args: &[String]) -> Opts {
    let default_jobs = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let mut o = Opts {
        filters: vec![],
        json: false,
        jobs: default_jobs,
        timeout: Duration::from_secs(120),
        verbose: false,
        test_timeout_ms: 5000, // chun-5lt: Bun's default
        only: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut num = |flag: &str| -> u64 {
            it.next()
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|n| *n > 0)
                .unwrap_or_else(|| fail(&format!("{flag} needs a positive number"), Some(USAGE)))
        };
        match a.as_str() {
            "--json" => o.json = true,
            "--verbose" | "-v" => o.verbose = true,
            "-j" | "--jobs" => o.jobs = num("-j") as usize,
            "--timeout" => o.timeout = Duration::from_secs(num("--timeout")),
            "--test-timeout" => o.test_timeout_ms = num("--test-timeout"), // chun-5lt
            "--only" => o.only = true,
            s if s.starts_with('-') => fail(&format!("unknown option `{s}`"), Some(USAGE)),
            s => o.filters.push(s.to_string()),
        }
    }
    o
}

fn discover(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            if name.starts_with('.') || (dir == root && SKIP_DIRS.contains(&name.as_str())) {
                continue;
            }
            discover(root, &path, out);
        } else if SUFFIXES.iter().any(|s| name.ends_with(s)) {
            out.push(path);
        }
    }
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).display().to_string()
}

/// Runs files on `opts.jobs` worker threads. Results are printed (in human
/// mode) in sorted file order as soon as all earlier files are done, so output
/// is deterministic yet streams.
fn run_parallel(
    exe: &Path,
    lib_args: &[String],
    files: &[PathBuf],
    root: &Path,
    work: &Path,
    opts: &Opts,
) -> Vec<FileResult> {
    let next = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = mpsc::channel::<(usize, FileResult)>();
    std::thread::scope(|s| {
        for _ in 0..opts.jobs.min(files.len()) {
            let (next, tx) = (next.clone(), tx.clone());
            s.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= files.len() {
                        break;
                    }
                    let r = run_one(
                        exe,
                        lib_args,
                        &files[i],
                        root,
                        &work.join(i.to_string()),
                        opts,
                    );
                    if tx.send((i, r)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut slots: Vec<Option<FileResult>> = (0..files.len()).map(|_| None).collect();
        let mut cursor = 0;
        for (i, r) in rx {
            slots[i] = Some(r);
            while cursor < slots.len() && slots[cursor].is_some() {
                if !opts.json {
                    print_file(slots[cursor].as_ref().unwrap(), opts.verbose);
                }
                cursor += 1;
            }
        }
        slots
            .into_iter()
            .map(|r| r.expect("every test file produces a result"))
            .collect()
    })
}

fn run_one(
    exe: &Path,
    lib_args: &[String],
    file: &Path,
    root: &Path,
    base: &Path,
    opts: &Opts,
) -> FileResult {
    let timeout = opts.timeout;
    let report = base.with_extension("report");
    let out_path = base.with_extension("stdout");
    let err_path = base.with_extension("stderr");
    let t0 = Instant::now();
    let mut res = FileResult {
        rel: rel(root, file),
        status: Status::Error,
        exit_code: None,
        ms: 0,
        cases: vec![],
        stdout: String::new(),
        stderr: String::new(),
        note: None,
    };
    let spawned = (|| {
        let out = fs::File::create(&out_path)?;
        let err = fs::File::create(&err_path)?;
        Command::new(exe)
            .arg("__driver")
            .arg("run")
            .args(lib_args)
            .arg("--")
            .arg(file)
            .current_dir(root)
            .env("CHUN_TEST_REPORT", &report)
            .env("CHUN_TEST_TIMEOUT_MS", opts.test_timeout_ms.to_string()) // chun-5lt
            .env("CHUN_TEST_ONLY", if opts.only { "1" } else { "" })
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .spawn()
    })();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            res.note = Some(format!("could not start test process: {e}"));
            return res;
        }
    };
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if t0.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                timed_out = true;
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => {
                res.note = Some(format!("waiting for test process: {e}"));
                break None;
            }
        }
    };
    res.ms = t0.elapsed().as_millis() as u64;
    res.stdout = fs::read_to_string(&out_path).unwrap_or_default();
    res.stderr = fs::read_to_string(&err_path).unwrap_or_default();
    let (cases, finished) = parse_report(&fs::read_to_string(&report).unwrap_or_default());
    res.cases = cases;
    res.exit_code = status.and_then(|s| s.code());
    let any_failed = res.cases.iter().any(|c| c.failed());
    res.status = if timed_out {
        res.note = Some(format!(
            "timed out after {}s (use --timeout to change)",
            timeout.as_secs()
        ));
        Status::Timeout
    } else if res.exit_code != Some(0) {
        if res.note.is_none() {
            res.note = Some(match res.exit_code {
                Some(c) => format!("test file exited with status {c}"),
                None => "test process was killed by a signal".into(),
            });
        }
        Status::Error
    } else if !finished {
        // chun-icx
        res.note = Some(
            "test file exited (status 0) before reaching its end; did a test call (exit)?".into(),
        );
        Status::Error
    } else if res.cases.is_empty() {
        res.note = Some("no tests ran: the file defines no (test ...) forms".into());
        Status::Error
    } else if any_failed {
        Status::Fail
    } else {
        Status::Pass
    };
    res
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut cs = s.chars();
    while let Some(c) = cs.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match cs.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some(o) => out.push(o),
            None => out.push('\\'),
        }
    }
    out
}

/// Returns the cases and whether the file ran to its end (chun-icx).
fn parse_report(text: &str) -> (Vec<Case>, bool) {
    let finished = text.lines().any(|l| l == "done\t\t0\t");
    let cases = text
        .lines()
        .filter(|l| !l.starts_with("done\t"))
        .filter_map(|l| {
            let f: Vec<&str> = l.splitn(4, '\t').collect();
            if f.len() != 4 {
                return None; // a torn last line from a crashed process
            }
            Some(Case {
                pass: f[0] == "pass",
                skip: f[0] == "skip",
                name: unescape(f[1]),
                ms: f[2].parse().unwrap_or(0),
                message: unescape(f[3]),
            })
        })
        .collect();
    (cases, finished)
}

fn indent(text: &str, by: &str) -> String {
    text.trim_end()
        .lines()
        .map(|l| format!("{by}{l}\n"))
        .collect()
}

fn print_file(r: &FileResult, verbose: bool) {
    let n = r.cases.len();
    let label = match r.status {
        Status::Pass => "PASS ",
        Status::Fail => "FAIL ",
        Status::Error => "ERROR",
        Status::Timeout => "TIME ",
    };
    println!(
        "{label} {} ({n} test{}, {}ms)",
        r.rel,
        if n == 1 { "" } else { "s" },
        r.ms
    );
    for c in &r.cases {
        if c.skip {
            println!("  - {} (skipped)", c.name);
        } else if !c.pass {
            println!("  ✗ {}", c.name);
            print!("{}", indent(&c.message, "      "));
        } else if verbose {
            println!("  ✓ {} ({}ms)", c.name, c.ms);
        }
    }
    if let Some(note) = &r.note {
        println!("  {note}");
    }
    if r.status != Status::Pass || verbose {
        if !r.stdout.trim().is_empty() {
            println!("  stdout:");
            print!("{}", indent(&r.stdout, "    "));
        }
        if !r.stderr.trim().is_empty() {
            println!("  stderr:");
            print!("{}", indent(&r.stderr, "    "));
        }
    }
}

fn print_summary(results: &[FileResult], ms: u64) {
    let passed: usize = results
        .iter()
        .map(|r| r.cases.iter().filter(|c| c.pass).count())
        .sum();
    let failed: usize = results
        .iter()
        .map(|r| r.cases.iter().filter(|c| c.failed()).count())
        .sum();
    let bad_files = results.iter().filter(|r| r.status != Status::Pass).count();
    let skipped = skipped(results);
    let skipped = if skipped > 0 {
        format!(", {skipped} skipped")
    } else {
        String::new()
    };
    println!(
        "\n{passed} passed, {failed} failed{skipped}; {} file{}, {bad_files} not passing ({:.2}s)",
        results.len(),
        if results.len() == 1 { "" } else { "s" },
        ms as f64 / 1000.0
    );
}

fn js(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn to_json(results: &[FileResult], ms: u64, ok: bool) -> String {
    let files: Vec<String> = results
        .iter()
        .map(|r| {
            let tests: Vec<String> = r
                .cases
                .iter()
                .map(|c| {
                    format!(
                        "{{\"name\":{},\"status\":\"{}\",\"duration_ms\":{},\"message\":{}}}",
                        js(&c.name),
                        c.status(),
                        c.ms,
                        js(&c.message)
                    )
                })
                .collect();
            format!(
                "{{\"path\":{},\"status\":\"{}\",\"exit_code\":{},\"duration_ms\":{},\"note\":{},\"tests\":[{}],\"stdout\":{},\"stderr\":{}}}",
                js(&r.rel),
                r.status.as_str(),
                r.exit_code.map_or("null".into(), |c| c.to_string()),
                r.ms,
                r.note.as_deref().map_or("null".into(), js),
                tests.join(","),
                js(&r.stdout),
                js(&r.stderr)
            )
        })
        .collect();
    let passed: usize = results
        .iter()
        .map(|r| r.cases.iter().filter(|c| c.pass).count())
        .sum();
    let failed: usize = results
        .iter()
        .map(|r| r.cases.iter().filter(|c| c.failed()).count())
        .sum();
    let bad = results.iter().filter(|r| r.status != Status::Pass).count();
    format!(
        "{{\"version\":1,\"ok\":{ok},\"summary\":{{\"tests_passed\":{passed},\"tests_failed\":{failed},\"tests_skipped\":{},\"files\":{},\"files_not_passing\":{bad},\"duration_ms\":{ms}}},\"files\":[{}]}}",
        skipped(results),
        results.len(),
        files.join(",")
    )
}

// chun-5lt
impl Case {
    fn failed(&self) -> bool {
        !self.pass && !self.skip
    }
    fn status(&self) -> &'static str {
        if self.skip {
            "skip"
        } else if self.pass {
            "pass"
        } else {
            "fail"
        }
    }
}

fn skipped(results: &[FileResult]) -> usize {
    results
        .iter()
        .map(|r| r.cases.iter().filter(|c| c.skip).count())
        .sum()
}

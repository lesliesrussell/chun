// chun-bru
//! Shared helpers for end-to-end CLI tests. Each test gets a fresh temp dir
//! and an isolated cache (XDG_CACHE_HOME) so tests never touch the user's.
#![allow(dead_code)]

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub fn chun() -> &'static str {
    env!("CARGO_BIN_EXE_chun")
}

// chun-nwo
#[derive(Clone, Copy)]
pub enum Out {
    Read,
    ReaderGone,
    Unwritable,
}

pub struct Sandbox {
    pub dir: PathBuf,
}

impl Sandbox {
    pub fn new(tag: &str) -> Sandbox {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "chun-test-{}-{}-{}",
            tag,
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Sandbox {
            dir: dir.canonicalize().unwrap(),
        }
    }

    /// Runs chun in `cwd` (relative to the sandbox) with a scrubbed environment:
    /// no Homebrew/Chez on PATH, private cache.
    pub fn chun(&self, cwd: &str, args: &[&str]) -> Output {
        self.cmd(chun(), cwd, args)
    }

    pub fn cmd(&self, exe: &str, cwd: &str, args: &[&str]) -> Output {
        self.cmd_env(exe, cwd, args, &[])
    }

    // chun-il6
    pub fn cmd_env(&self, exe: &str, cwd: &str, args: &[&str], envs: &[(&str, &str)]) -> Output {
        Command::new(exe)
            .args(args)
            .current_dir(self.dir.join(cwd))
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.dir)
            .env("XDG_CACHE_HOME", self.dir.join(".cache"))
            .envs(envs.iter().copied())
            .output()
            .unwrap_or_else(|e| panic!("spawn {exe}: {e}"))
    }

    // chun-nwo
    /// Runs `exe` with its stdout as `out` says -> (exit status, stderr). The
    /// status is None when the program had to be killed: it used too much
    /// memory (a spinning one takes gigabytes in seconds) or never ended.
    pub fn run_writing_to(
        &self,
        out: Out,
        exe: &str,
        cwd: &str,
        args: &[&str],
    ) -> (Option<i32>, String) {
        let err = self.path("err");
        let mut child = Command::new(exe)
            .args(args)
            .current_dir(self.dir.join(cwd))
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.dir)
            .env("XDG_CACHE_HOME", self.dir.join(".cache"))
            .stdin(Stdio::null())
            .stdout(match out {
                Out::Unwritable => Stdio::from(File::open("/dev/null").unwrap()),
                _ => Stdio::piped(),
            })
            .stderr(File::create(&err).unwrap())
            .spawn()
            .unwrap();
        let pipe = child.stdout.take();
        let reader = match out {
            Out::Read => pipe.map(|mut p| {
                std::thread::spawn(move || std::io::copy(&mut p, &mut std::io::sink()))
            }),
            _ => {
                drop(pipe); // the reader is gone
                None
            }
        };
        let start = Instant::now();
        let status = loop {
            if let Some(st) = child.try_wait().unwrap() {
                break st.code();
            }
            let ps = Command::new("/bin/ps")
                .args(["-o", "rss=", "-p", &child.id().to_string()])
                .output()
                .unwrap();
            let kb: u64 = stdout(&ps).trim().parse().unwrap_or(0);
            if kb > 500_000 || start.elapsed() > Duration::from_secs(30) {
                child.kill().unwrap();
                child.wait().unwrap();
                break None;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        if let Some(r) = reader {
            r.join().unwrap().unwrap();
        }
        (status, std::fs::read_to_string(err).unwrap())
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    pub fn write(&self, rel: &str, body: &str) {
        let p = self.dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

pub fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}
pub fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// Asserts success, showing both streams on failure.
#[track_caller]
pub fn ok(o: &Output) -> String {
    assert!(
        o.status.success(),
        "exit {:?}\nstdout:\n{}\nstderr:\n{}",
        o.status.code(),
        stdout(o),
        stderr(o)
    );
    stdout(o)
}

/// macOS: run `exe` with every read below /opt/homebrew and /usr/local denied,
/// i.e. as if Chez were not installed. Returns None off macOS.
pub fn no_chez_sandbox(exe: &Path, cwd: &Path, args: &[&str], home: &Path) -> Option<Output> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let profile = "(version 1)(allow default)(deny file-read* (subpath \"/opt/homebrew\"))(deny file-read* (subpath \"/usr/local\"))";
    Some(
        Command::new("/usr/bin/sandbox-exec")
            .args(["-p", profile])
            .arg(exe)
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", home)
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .output()
            .unwrap(),
    )
}

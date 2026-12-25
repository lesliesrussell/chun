// chun-bru
//! Shared helpers for end-to-end CLI tests. Each test gets a fresh temp dir
//! and an isolated cache (XDG_CACHE_HOME) so tests never touch the user's.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn chun() -> &'static str {
    env!("CARGO_BIN_EXE_chun")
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
    /// Runs `exe` through sh with `redirect` (such as `| true`) and returns its
    /// exit status. The CPU limit ends a program that spins, which would
    /// otherwise use gigabytes of memory in seconds.
    pub fn status_when_piped(&self, exe: &str, cwd: &str, args: &str, redirect: &str) -> String {
        let script = format!(
            "ulimit -t 2; {{ \"$0\" {args}; echo $? >\"$HOME/status\"; }} 2>\"$HOME/err\" {redirect}"
        );
        let _ = std::fs::remove_file(self.path("status"));
        self.cmd("/bin/sh", cwd, &["-c", &script, exe]);
        std::fs::read_to_string(self.path("status"))
            .unwrap_or_else(|_| "none".into())
            .trim()
            .to_string()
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

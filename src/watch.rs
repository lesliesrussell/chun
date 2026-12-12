// chun-4ud
//! `chun run --watch` and `chun test --watch`: rerun when a source changes.
//!
//! Polling, not OS file events: a stat of every watched file every 300 ms.
//! For a project-sized tree that costs well under a millisecond, needs no
//! dependency, and behaves the same on macOS and Linux (and on network or
//! container-mounted file systems, where event APIs are unreliable).

use crate::fail;
use crate::project::Project;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, SystemTime};

const POLL: Duration = Duration::from_millis(300);
/// Above this many watched files, polling gets slow enough to say so.
const MANY_FILES: usize = 20_000;
const EXTS: &[&str] = &["ss", "sls", "sld", "scm", "sch", "sps", "sc"];
const SKIP_DIRS: &[&str] = &["build", "dist", "target", "node_modules"];

type Snapshot = BTreeMap<PathBuf, (SystemTime, u64)>;

/// Runs `chun <cmd> <args>` as a child, restarting it whenever a watched file
/// changes. Never returns normally; Ctrl-C stops chun and the child together.
pub fn main(cmd: &str, args: &[String]) -> i32 {
    let cwd = std::env::current_dir().unwrap();
    let root = match Project::find(&cwd) {
        Some(Ok(p)) => p.root,
        Some(Err(e)) => fail(&e, None),
        // A file outside any project: watch its directory.
        None => match args.iter().find(|a| !a.starts_with('-')) {
            Some(f) if cmd == "run" => {
                let f = cwd.join(f);
                f.parent().map(Path::to_path_buf).unwrap_or(cwd.clone())
            }
            _ => fail(
                "no chun.toml found here or in any parent directory",
                Some(
                    "watch a file directly (`chun run --watch main.ss`) or create a project with `chun init`",
                ),
            ),
        },
    };
    let exe = std::env::current_exe()
        .unwrap_or_else(|e| fail(&format!("cannot locate the chun binary: {e}"), None));
    let mut snap = snapshot(&root);
    if snap.len() > MANY_FILES {
        eprintln!(
            "[chun] warning: watching {} files under {}; changes may take a moment to notice",
            snap.len(),
            root.display()
        );
    }
    let mut child = Some(start(&exe, cmd, args));
    loop {
        std::thread::sleep(POLL);
        if let Some(c) = child.as_mut()
            && let Ok(Some(status)) = c.try_wait()
        {
            match status.code() {
                Some(code) => eprintln!("[chun] exited with code {code}; waiting for changes"),
                None => eprintln!("[chun] stopped by a signal; waiting for changes"),
            }
            child = None;
        }
        let now = snapshot(&root);
        let Some(what) = changed(&snap, &now) else {
            continue;
        };
        // Let a burst of saves (editors, `git checkout`) settle.
        std::thread::sleep(Duration::from_millis(100));
        snap = snapshot(&root);
        if let Some(mut c) = child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let shown = what
            .strip_prefix(&root)
            .unwrap_or(&what)
            .display()
            .to_string();
        eprintln!("[chun] {shown} changed; restarting");
        child = Some(start(&exe, cmd, args));
    }
}

fn start(exe: &Path, cmd: &str, args: &[String]) -> Child {
    Command::new(exe)
        .arg(cmd)
        .args(args)
        .spawn()
        .unwrap_or_else(|e| fail(&format!("cannot start chun {cmd}: {e}"), None))
}

/// First path added, removed or modified between two snapshots.
fn changed(old: &Snapshot, new: &Snapshot) -> Option<PathBuf> {
    for (p, v) in new {
        if old.get(p) != Some(v) {
            return Some(p.clone());
        }
    }
    old.keys().find(|p| !new.contains_key(*p)).cloned()
}

/// Scheme sources plus chun.toml and chun.lock, skipping hidden directories
/// (.chun, .git, ...) and build output.
fn snapshot(root: &Path) -> Snapshot {
    let mut out = Snapshot::new();
    walk(root, &mut out, 0);
    out
}

fn walk(dir: &Path, out: &mut Snapshot, depth: usize) {
    if depth > 32 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        let path = e.path();
        let Ok(m) = std::fs::metadata(&path) else {
            continue;
        };
        if m.is_dir() {
            if !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_ref()) {
                walk(&path, out, depth + 1);
            }
        } else if name == "chun.toml"
            || name == "chun.lock"
            || path
                .extension()
                .is_some_and(|x| EXTS.contains(&x.to_string_lossy().as_ref()))
        {
            out.insert(
                path,
                (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()),
            );
        }
    }
}

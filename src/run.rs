// chun-bru
//! `chun run [file] [args...]`.

use crate::project::{self, Project};
use crate::{chez, fail};
use std::path::PathBuf;

pub fn main(args: &[String]) -> i32 {
    let (offline, args) = match args.split_first() {
        Some((flag, rest)) if flag == "--offline" => (true, rest),
        _ => (false, args),
    };
    let cwd = std::env::current_dir().unwrap();
    let project = match Project::find(&cwd) {
        Some(Ok(p)) => Some(p),
        Some(Err(e)) => fail(&e, None),
        None => None,
    };
    // `chun run -- args` passes args to the entry.
    let (file, prog_args): (PathBuf, &[String]) = match args.split_first() {
        Some((a, rest)) if a == "--" => (entry_of(&project), rest),
        Some((a, rest)) => (cwd.join(a), rest),
        None => (entry_of(&project), &[]),
    };
    if !file.is_file() {
        fail(
            &format!("{} not found", file.display()),
            Some("pass a file: `chun run path/to/main.ss`"),
        );
    }
    // chun-01y: the driver releases this lock once the program's imports
    // are compiled, before the program runs.
    let lock = project::lock(&match &project {
        Some(p) => p.state_dir(),
        None => standalone_dirs(&file)[0].1.clone(),
    });
    let (dirs, objdir) = match &project {
        Some(p) => {
            crate::add::prepare(p, offline);
            let objdir = p.state_dir().join("obj");
            (p.library_dirs(&objdir, &[]), objdir)
        }
        None => {
            let dirs = standalone_dirs(&file);
            let objdir = dirs[0].1.clone();
            (dirs, objdir)
        }
    };
    project::prune_stale_objects(&dirs); // chun-icx
    let mut dargs = vec!["run".to_string()];
    dargs.extend(project::lib_args(&dirs, &objdir));
    // chun-01y
    use std::os::fd::IntoRawFd;
    dargs.extend([
        "--opt".into(),
        "lockfd".into(),
        lock.into_raw_fd().to_string(),
    ]);
    dargs.push("--".into());
    dargs.push(file.display().to_string());
    dargs.extend(prog_args.iter().cloned());
    chez::run_driver(&dargs)
}

fn entry_of(p: &Option<Project>) -> PathBuf {
    match p {
        Some(p) => p.entry.clone(),
        None => fail(
            "no chun.toml found here or in any parent directory",
            Some("run a file directly (`chun run main.ss`) or create a project with `chun init`"),
        ),
    }
}

/// Outside a project: libraries are looked up next to the file, and compiled
/// objects go to the user cache instead of littering that directory.
fn standalone_dirs(file: &std::path::Path) -> Vec<(PathBuf, PathBuf)> {
    let dir = file.parent().unwrap().to_path_buf();
    let obj = crate::project::cache_dir().join("obj").join(path_key(&dir));
    vec![(dir, obj)]
}

/// Stable, filesystem-safe key for a directory path (FNV-1a, 64-bit).
fn path_key(p: &std::path::Path) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in p.as_os_str().as_encoded_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

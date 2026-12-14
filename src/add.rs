// chun-q6d
//! `chun add <pkg>[@range]...`, `chun install`, `chun remove`, `chun update`.
//!
//! Order of effects: resolve, install, then write chun.lock and chun.toml.
//! If anything fails, the manifest and lockfile are left untouched.

use crate::fail;
use crate::pkg::Registry;
use crate::pkg::akku::AkkuIndex;
use crate::pkg::install;
use crate::pkg::lock::{LOCKFILE, Lock};
use crate::pkg::mixed::{Graph, Roots, source_matches};
use crate::pkg::semver::{Range, Version};
use crate::pkg::source::{Dependency, GitSource};
use crate::project::{MANIFEST, Project, cache_dir};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, IsTerminal, Write};
use toml_edit::DocumentMut;

fn project() -> Project {
    let cwd = std::env::current_dir().unwrap();
    match Project::find(&cwd) {
        Some(Ok(p)) => p,
        Some(Err(e)) => fail(&e, None),
        None => fail(
            "no chun.toml found here or in any parent directory",
            Some("create a project with `chun init`"),
        ),
    }
}

fn locked_project() -> (Project, std::fs::File) {
    let p = project();
    let guard = crate::project::lock(&p.state_dir());
    (checked(Project::load(&p.root)), guard)
}

pub fn add(args: &[String]) -> i32 {
    let (yes, args) = yes_flag(args);
    if args.is_empty() || args.iter().any(|a| a.starts_with('-')) {
        fail(
            "usage: chun add <package>[@range] | git:<url>[@ref] | gh:<owner>/<repo>[@ref]",
            None,
        );
    }
    let (p, _guard) = locked_project();
    let mut roots = p.deps.clone();
    let previous = read_lock(&p);
    let cache = cache_dir();
    let mixed = roots.values().any(|d| matches!(d, Dependency::Git(_)))
        || args
            .iter()
            .any(|arg| arg.starts_with("git:") || arg.starts_with("gh:"));
    let mut graph = Graph::new(&cache, previous.as_ref(), None);
    let mut index = None;
    let mut requested = BTreeMap::new();
    for arg in &args {
        let (name, requirement) = match checked(GitSource::cli(arg)) {
            Some(source) => {
                let (name, source) = match graph.discover(&source) {
                    Ok(found) => found,
                    Err(e) => {
                        drop(graph);
                        fail(&e, None);
                    }
                };
                (name, Dependency::Git(source))
            }
            None => {
                if index.is_none() {
                    let index_result = if mixed {
                        crate::pkg::git::TempDir::create(&std::env::temp_dir())
                            .and_then(|stage| AkkuIndex::fetch(stage.path(), &p.registry))
                    } else {
                        AkkuIndex::fetch(&cache, &p.registry)
                    };
                    index = Some(checked(index_result));
                }
                let (name, range) = match arg.rsplit_once('@') {
                    Some((n, r)) if !n.is_empty() => (n.to_owned(), r.to_owned()),
                    _ => (
                        arg.clone(),
                        format!("^{}", latest(index.as_ref().unwrap(), arg)),
                    ),
                };
                (name, Dependency::Akku(range))
            }
        };
        if requested
            .insert(name.clone(), requirement.clone())
            .is_some()
        {
            fail(
                &format!("dependency `{name}` was requested more than once"),
                None,
            );
        }
        roots.insert(name, requirement);
    }
    let (lock, _) = checked(graph.solve(&roots, &p.registry, index));
    let mut doc = manifest(&p);
    approve_git(&mut doc, &lock, yes);
    finish(&p, &lock, false);
    if doc.get("dependencies").is_none() {
        doc["dependencies"] = toml_edit::table();
    }
    let t = doc["dependencies"].as_table_like_mut().unwrap();
    for (name, requirement) in requested {
        let value = match requirement {
            Dependency::Akku(range) => {
                println!("added {name} {range}");
                toml_edit::value(range)
            }
            Dependency::Git(source) => {
                println!("added {name} from {}", source.url);
                source.manifest_item()
            }
        };
        t.insert(&name, value);
    }
    if let Some(t) = doc["dependencies"].as_table_mut() {
        t.sort_values();
    }
    write(&p.root.join(MANIFEST), &doc.to_string());
    0
}

/// "Latest" for `chun add pkg`: the highest stable release, or the highest
/// prerelease when a package has only prereleases (common in Akku).
fn latest(reg: &dyn Registry, name: &str) -> Version {
    let rs = reg.releases(name);
    let stable = rs
        .iter()
        .filter(|r| r.version.pre.is_empty())
        .map(|r| &r.version)
        .max();
    match stable.or_else(|| rs.iter().map(|r| &r.version).max()) {
        Some(v) => v.clone(),
        None => {
            let sug = reg.suggest(name);
            let hint = if sug.is_empty() {
                None
            } else {
                Some(format!("did you mean: {}", sug.join(", ")))
            };
            fail(
                &format!("package `{name}` is not in the {} index", reg.kind()),
                hint.as_deref(),
            )
        }
    }
}

pub fn install_cmd(args: &[String]) -> i32 {
    let (yes, args) = yes_flag(args);
    let offline = match args.as_slice() {
        [] => false,
        [flag] if flag == "--offline" => true,
        _ => fail("usage: chun install [--offline] [--yes]", None),
    };
    let (p, _guard) = locked_project();
    sync(&p, &p.deps, offline, false, yes, true);
    0
}

/// Ensure a fresh checkout can run a locked Git project, including offline.
pub fn prepare(p: &Project, offline: bool) {
    let lock = read_lock(p);
    if offline
        || p.deps.values().any(|d| matches!(d, Dependency::Git(_)))
        || lock
            .as_ref()
            .is_some_and(|l| l.packages.iter().any(|p| p.git.is_some()))
    {
        sync(p, &p.deps, offline, true, false, false);
    }
}

fn sync(p: &Project, roots: &Roots, offline: bool, quiet: bool, yes: bool, prune: bool) {
    if roots.is_empty() {
        remove_lockfile(p);
        install::remove_all(&p.state_dir());
        if !quiet {
            println!("no dependencies");
        }
        return;
    }
    let previous = read_lock(p);
    if let Some(lock) = previous.as_ref().filter(|lock| satisfies(lock, roots)) {
        let pruned = prune_lock(lock, roots);
        checked(install::install_with_mode(
            &p.state_dir(),
            &cache_dir(),
            &pruned.packages,
            offline,
        ));
        if prune && &pruned != lock {
            write(&p.root.join(LOCKFILE), &pruned.render());
            if !quiet {
                let removed = lock.packages.len() - pruned.packages.len();
                println!(
                    "removed {removed} package{} no longer required",
                    plural(removed)
                );
            }
        }
        if !quiet {
            println!(
                "installed {} package{} from {LOCKFILE}",
                pruned.packages.len(),
                plural(pruned.packages.len())
            );
        }
    } else {
        if offline {
            fail(
                "offline mode requires a chun.lock that covers chun.toml",
                Some("run chun install with access to the package sources"),
            );
        }
        let cache = cache_dir();
        let (lock, _) =
            checked(Graph::new(&cache, previous.as_ref(), None).solve(roots, &p.registry, None));
        let mut doc = manifest(p);
        let approved = approve_git(&mut doc, &lock, yes);
        finish(p, &lock, quiet);
        if approved {
            write(&p.root.join(MANIFEST), &doc.to_string());
        }
    }
}

pub fn remove(args: &[String]) -> i32 {
    if args.is_empty() || args.iter().any(|a| a.starts_with('-')) {
        fail("usage: chun remove <package> ...", None);
    }
    let (p, _guard) = locked_project();
    let mut roots = p.deps.clone();
    for name in args {
        if roots.remove(name).is_none() {
            let have = p
                .deps
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            let hint = if have.is_empty() {
                "the project has no dependencies".into()
            } else {
                format!("dependencies: {have}")
            };
            fail(
                &format!("`{name}` is not a dependency in {MANIFEST}"),
                Some(&hint),
            );
        }
    }
    sync(&p, &roots, false, true, false, true);
    let mut doc = manifest(&p);
    if let Some(t) = doc
        .get_mut("dependencies")
        .and_then(|t| t.as_table_like_mut())
    {
        for name in args {
            t.remove(name);
            println!("removed {name}");
        }
    }
    write(&p.root.join(MANIFEST), &doc.to_string());
    0
}

pub fn update(args: &[String]) -> i32 {
    let (yes, args) = yes_flag(args);
    let args = match args.as_slice() {
        [flag] if flag == "--all" => &[][..],
        args if args.iter().all(|a| !a.starts_with('-')) => args,
        _ => fail("usage: chun update [--all | package ...]", None),
    };
    let (p, _guard) = locked_project();
    let previous = read_lock(&p);
    let old: BTreeMap<&str, &crate::pkg::lock::Locked> = previous
        .iter()
        .flat_map(|l| &l.packages)
        .map(|p| (p.name.as_str(), p))
        .collect();
    for name in args {
        if !p.deps.contains_key(name) && !old.contains_key(name.as_str()) {
            fail(
                &format!("`{name}` is neither a dependency in {MANIFEST} nor in {LOCKFILE}"),
                None,
            );
        }
    }
    if p.deps.is_empty() {
        println!("no dependencies");
        return 0;
    }
    let cache = cache_dir();
    let (lock, index) = checked(Graph::new(&cache, previous.as_ref(), Some(args)).solve(
        &p.deps,
        &p.registry,
        None,
    ));
    let mut doc = manifest(&p);
    let approved = approve_git(&mut doc, &lock, yes);
    finish(&p, &lock, false);
    if approved {
        write(&p.root.join(MANIFEST), &doc.to_string());
    }
    let mut changed = false;
    for package in &lock.packages {
        let name = &package.name;
        match old.get(name.as_str()) {
            Some(old) if *old != package => {
                let describe = |p: &crate::pkg::lock::Locked| {
                    p.git
                        .as_ref()
                        .map_or_else(|| p.version.clone(), |g| g.commit[..12].to_owned())
                };
                println!("updated {name} {} -> {}", describe(old), describe(package));
                changed = true;
            }
            None => {
                println!("added {name} {}", package.version);
                changed = true;
            }
            _ => {}
        }
    }
    for (name, old) in old {
        if !lock.packages.iter().any(|p| p.name == name) {
            println!("removed {name} {}", old.version);
            changed = true;
        }
    }
    if !changed {
        println!("everything is up to date");
    }
    if let Some(index) = index {
        for name in args {
            let (Some(Dependency::Akku(range)), Some(now)) = (
                p.deps.get(name),
                lock.packages.iter().find(|p| &p.name == name),
            ) else {
                continue;
            };
            let range = checked(Range::parse(range));
            let best = index
                .releases(name)
                .into_iter()
                .map(|r| &r.version)
                .filter(|v| range.matches(v))
                .max();
            if let Some(best) = best
                && best.to_string() != now.version
            {
                println!(
                    "note: {name} {best} is allowed by {MANIFEST} but needs other locked packages to change; run `chun update --all` to move everything"
                );
            }
        }
    }
    0
}

fn yes_flag(args: &[String]) -> (bool, Vec<String>) {
    (
        args.iter().any(|arg| arg == "--yes"),
        args.iter().filter(|arg| *arg != "--yes").cloned().collect(),
    )
}

fn approve_git(doc: &mut DocumentMut, lock: &Lock, yes: bool) -> bool {
    if lock.packages.iter().all(|p| p.git.is_none()) {
        return false;
    }
    let existing = doc
        .get("trust")
        .map(|t| {
            let t = t
                .as_table_like()
                .unwrap_or_else(|| fail("[trust] must be a table", None));
            t.get("git")
                .map(|item| {
                    let urls = item
                        .as_array()
                        .unwrap_or_else(|| fail("[trust] git must be an array of URLs", None));
                    urls.iter()
                        .map(|v| {
                            v.as_str()
                                .unwrap_or_else(|| {
                                    fail("[trust] git must contain URL strings", None)
                                })
                                .to_owned()
                        })
                        .collect::<BTreeSet<_>>()
                })
                .unwrap_or_default()
        })
        .unwrap_or_default();
    let mut trusted = existing.clone();
    for package in &lock.packages {
        let Some(git) = &package.git else {
            continue;
        };
        if !trusted.insert(package.url.clone()) {
            continue;
        }
        eprintln!(
            "Git source {}\n  commit {}\n  tree sha256 {}",
            package.url, git.commit, package.sha256
        );
        if yes {
            continue;
        }
        if !io::stdin().is_terminal() {
            fail(
                "Git source confirmation required",
                Some("re-run with --yes to trust this repository"),
            );
        }
        eprint!("Trust this Git repository? [y/N] ");
        let _ = io::stderr().flush();
        let mut answer = String::new();
        if io::stdin().read_line(&mut answer).is_err()
            || !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
        {
            fail("Git source was declined", None);
        }
    }
    if trusted == existing {
        return false;
    }
    if doc.get("trust").is_none() {
        doc["trust"] = toml_edit::table();
    }
    let urls: toml_edit::Array = trusted.into_iter().collect();
    doc["trust"]
        .as_table_like_mut()
        .unwrap()
        .insert("git", toml_edit::value(urls));
    true
}

fn finish(p: &Project, lock: &Lock, quiet: bool) {
    checked(install::install(
        &p.state_dir(),
        &cache_dir(),
        &lock.packages,
    ));
    write(&p.root.join(LOCKFILE), &lock.render());
    if !quiet {
        println!(
            "installed {} package{}",
            lock.packages.len(),
            plural(lock.packages.len())
        );
    }
}

fn read_lock(p: &Project) -> Option<Lock> {
    checked(Lock::read(&p.root))
}

fn checked<T>(result: Result<T, String>) -> T {
    result.unwrap_or_else(|e| fail(&e, None))
}

fn manifest(p: &Project) -> DocumentMut {
    checked(std::fs::read_to_string(p.root.join(MANIFEST)).map_err(|e| e.to_string()))
        .parse()
        .unwrap_or_else(|e| fail(&format!("invalid {MANIFEST}: {e}"), None))
}

/// The lockfile covers every manifest dependency (with a matching version)
/// and is closed under its own dependency lists.
fn satisfies(lock: &Lock, roots: &Roots) -> bool {
    let by: BTreeMap<_, _> = lock.packages.iter().map(|p| (p.name.as_str(), p)).collect();
    roots.iter().all(|(name, requirement)| {
        by.get(name.as_str()).is_some_and(|p| match requirement {
            Dependency::Git(source) => p
                .git
                .as_ref()
                .is_some_and(|g| source_matches(source, &g.source)),
            Dependency::Akku(range) => {
                let range = checked(
                    Range::parse(range)
                        .map_err(|e| format!("{MANIFEST}: dependency `{name}`: {e}")),
                );
                p.git.is_none() && Version::parse(&p.version).is_ok_and(|v| range.matches(&v))
            }
        })
    }) && lock
        .packages
        .iter()
        .all(|p| p.deps.iter().all(|d| by.contains_key(d.as_str())))
}

/// chun-icx: the lock restricted to packages reachable from the roots.
fn prune_lock(l: &Lock, roots: &Roots) -> Lock {
    let by: BTreeMap<&str, &crate::pkg::lock::Locked> =
        l.packages.iter().map(|p| (p.name.as_str(), p)).collect();
    let mut keep = std::collections::BTreeSet::new();
    let mut stack: Vec<&str> = roots.keys().map(String::as_str).collect();
    while let Some(n) = stack.pop() {
        if keep.insert(n)
            && let Some(p) = by.get(n)
        {
            stack.extend(p.deps.iter().map(String::as_str));
        }
    }
    let mut out = l.clone();
    out.packages.retain(|p| keep.contains(p.name.as_str()));
    out
}

// chun-01y
fn remove_lockfile(p: &Project) {
    match std::fs::remove_file(p.root.join(LOCKFILE)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => fail(
            &format!("cannot remove {}: {e}", p.root.join(LOCKFILE).display()),
            None,
        ),
        _ => {}
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn write(path: &std::path::Path, text: &str) {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, path))
        .unwrap_or_else(|e| fail(&format!("cannot write {}: {e}", path.display()), None));
}

pub fn tree(args: &[String]) -> i32 {
    if !args.is_empty() {
        fail("usage: chun tree", None);
    }
    let p = project();
    if p.deps.is_empty() {
        println!("no dependencies");
        return 0;
    }
    let lock = current_lock(&p);
    let by_name: BTreeMap<_, _> = lock.packages.iter().map(|p| (p.name.as_str(), p)).collect();
    let mut seen = BTreeSet::new();
    let mut stack: Vec<_> = p.deps.keys().rev().map(|n| (n.as_str(), 0)).collect();
    while let Some((name, depth)) = stack.pop() {
        let package = by_name[name];
        let source = package.git.as_ref().map_or_else(
            || "akku".into(),
            |g| format!("git {} @ {}", package.url, &g.commit[..12]),
        );
        let first = seen.insert(name);
        println!(
            "{}{}@{} [{}]{}",
            "  ".repeat(depth),
            name,
            package.version,
            source,
            if first { "" } else { " (shown above)" }
        );
        if first {
            stack.extend(package.deps.iter().rev().map(|n| (n.as_str(), depth + 1)));
        }
    }
    0
}

pub fn outdated(args: &[String]) -> i32 {
    if !args.is_empty() {
        fail("usage: chun outdated", None);
    }
    let p = project();
    if p.deps.is_empty() {
        println!("no dependencies");
        return 0;
    }
    let lock = prune_lock(&current_lock(&p), &p.deps);
    let mut status = 0;
    for package in &lock.packages {
        let Some(git) = &package.git else {
            continue;
        };
        if matches!(git.source.selector, crate::pkg::source::Selector::Rev(_)) {
            println!("{}: pinned to {}", package.name, git.commit);
            continue;
        }
        match crate::pkg::git::Repository::fetch(&git.source) {
            Ok(repo) if repo.commit == git.commit => println!(
                "{}: {} unchanged at {}",
                package.name, repo.reference, git.commit
            ),
            Ok(repo) => println!(
                "{}: {} moved from {} to {}",
                package.name, repo.reference, git.commit, repo.commit
            ),
            Err(e) => {
                eprintln!("error: {} ({}): {e}", package.name, package.url);
                status = 1;
            }
        }
    }
    status
}

fn current_lock(p: &Project) -> Lock {
    read_lock(p)
        .filter(|l| satisfies(l, &p.deps))
        .unwrap_or_else(|| {
            fail(
                "chun.lock does not cover this project",
                Some("run chun install first"),
            )
        })
}

pub fn cache(args: &[String]) -> i32 {
    let root = cache_dir();
    match args {
        [cmd] if cmd == "list" => {
            for (source, dir) in [
                ("akku", root.join("akku").join("pkgs")),
                ("git", crate::pkg::git_cache::directory(&root)),
            ] {
                let entries = match std::fs::read_dir(&dir) {
                    Ok(entries) => entries,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => fail(&format!("cannot read {}: {e}", dir.display()), None),
                };
                let mut hashes = Vec::new();
                for entry in entries {
                    let entry = checked(entry.map_err(|e| e.to_string()));
                    let hash = entry.file_name().to_string_lossy().into_owned();
                    if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                        hashes.push(hash);
                    }
                }
                hashes.sort();
                for hash in hashes {
                    println!("{source} {hash}");
                }
            }
        }
        [cmd] if cmd == "clean" => {
            for dir in [root.join("akku"), root.join("git")] {
                match std::fs::remove_dir_all(&dir) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => fail(&format!("cannot clean {}: {e}", dir.display()), None),
                }
            }
            println!("cleaned package cache");
        }
        _ => fail("usage: chun cache list | clean", None),
    }
    0
}

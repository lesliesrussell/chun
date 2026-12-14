// chun-q6d
//! `chun add <pkg>[@range]...`, `chun install`, `chun remove`, `chun update`.
//!
//! Order of effects: resolve, install, then write chun.lock and chun.toml.
//! If anything fails, the manifest and lockfile are left untouched.

use crate::fail;
use crate::pkg::akku::AkkuIndex;
use crate::pkg::install;
use crate::pkg::lock::{LOCKFILE, Lock};
use crate::pkg::resolve::{resolve, resolve_held};
use crate::pkg::semver::{Range, Version};
use crate::pkg::source::{Dependency, GitSource};
use crate::pkg::{Registry, Release};
use crate::project::{MANIFEST, Project, cache_dir};
use std::collections::BTreeMap;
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

/// Manifest dependencies as ranges, with errors pointing at chun.toml.
fn manifest_ranges(p: &Project) -> BTreeMap<String, Range> {
    p.deps
        .iter()
        .map(|(n, source)| {
            let Dependency::Akku(r) = source else {
                fail(
                    &format!("Git dependency `{n}` is not yet installable"),
                    None,
                );
            };
            let rg = Range::parse(r)
                .unwrap_or_else(|e| fail(&format!("{MANIFEST}: dependency `{n}`: {e}"), None));
            (n.clone(), rg)
        })
        .collect()
}

pub fn add(args: &[String]) -> i32 {
    if args.is_empty() || args.iter().any(|a| a.starts_with('-')) {
        fail(
            "usage: chun add <package>[@range] ...",
            Some("e.g. `chun add chez-srfi` or `chun add 'chez-srfi@^0.0.0-akku'`"),
        );
    }
    for arg in args {
        if let Some(source) = GitSource::cli(arg).unwrap_or_else(|e| fail(&e, None)) {
            fail(
                &format!("Git dependency {} is not yet installable", source.url),
                None,
            );
        }
    }
    let p = project();
    let mut roots = manifest_ranges(&p);
    let lock = Lock::read(&p.root).unwrap_or_else(|e| fail(&e, None));
    let pins = lock.as_ref().map(Lock::pins).unwrap_or_default();
    // chun-4lx
    let index = AkkuIndex::fetch(&cache_dir(), &p.registry).unwrap_or_else(|e| fail(&e, None));
    // (name, range written to chun.toml)
    let mut requested: Vec<(String, String)> = Vec::new();
    for a in args {
        let (name, range) = match a.rsplit_once('@') {
            Some((n, r)) if !n.is_empty() => (n.to_string(), r.to_string()),
            _ => (a.clone(), format!("^{}", latest(&index, a))),
        };
        let rg = Range::parse(&range).unwrap_or_else(|e| fail(&e, None));
        roots.insert(name.clone(), rg);
        requested.push((name, range));
    }
    let releases = resolve(&roots, &pins, &index).unwrap_or_else(|e| fail(&e, None));
    finish(&p, &index, &releases);

    // Record what was asked for: the given range, or ^<resolved version>.
    let text = std::fs::read_to_string(p.root.join(MANIFEST)).unwrap();
    let mut doc: DocumentMut = text.parse().unwrap();
    if doc.get("dependencies").is_none() {
        doc["dependencies"] = toml_edit::table();
    }
    for (name, r) in &requested {
        doc["dependencies"][name.as_str()] = toml_edit::value(r.clone());
        println!("added {name} {r}");
    }
    // Canonical order, so the same set of `chun add`s gives the same manifest.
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
    if !args.is_empty() {
        fail(
            "usage: chun install",
            Some("to add a package use `chun add <package>`"),
        );
    }
    let p = project();
    let roots = manifest_ranges(&p);
    if roots.is_empty() {
        remove_lockfile(&p); // chun-01y
        install::remove_all(&p.state_dir());
        println!("no dependencies");
        return 0;
    }
    let lock = Lock::read(&p.root).unwrap_or_else(|e| fail(&e, None));
    if let Some(l) = lock.as_ref().filter(|l| satisfies(l, &roots)) {
        // chun-icx: packages no longer reachable from chun.toml are dropped
        // (no index needed to remove something).
        let pruned = prune_lock(l, &roots);
        install::install(&p.state_dir(), &cache_dir(), &pruned.packages)
            .unwrap_or_else(|e| fail(&e, None));
        let removed = l.packages.len() - pruned.packages.len();
        if removed > 0 {
            write(&p.root.join(LOCKFILE), &pruned.render());
            println!(
                "removed {removed} package{} no longer required",
                plural(removed)
            );
        }
        println!(
            "installed {} package{} from {LOCKFILE}",
            pruned.packages.len(),
            plural(pruned.packages.len())
        );
        return 0;
    }
    let pins = lock.as_ref().map(Lock::pins).unwrap_or_default();
    // chun-4lx
    let index = AkkuIndex::fetch(&cache_dir(), &p.registry).unwrap_or_else(|e| fail(&e, None));
    let releases = resolve(&roots, &pins, &index).unwrap_or_else(|e| fail(&e, None));
    finish(&p, &index, &releases);
    0
}

// chun-5s2
/// `chun remove <pkg>...`: drops dependencies from chun.toml, and from
/// chun.lock and the tree whatever only they needed. Offline when chun.lock
/// already covers the remaining dependencies (it normally does).
pub fn remove(args: &[String]) -> i32 {
    if args.is_empty() || args.iter().any(|a| a.starts_with('-')) {
        fail("usage: chun remove <package> ...", None);
    }
    let p = project();
    for a in args {
        if !p.deps.contains_key(a) {
            let have: Vec<&str> = p.deps.keys().map(String::as_str).collect();
            fail(
                &format!("`{a}` is not a dependency in {MANIFEST}"),
                Some(&if have.is_empty() {
                    "the project has no dependencies".to_string()
                } else {
                    format!("dependencies: {}", have.join(", "))
                }),
            );
        }
    }
    let mut roots = manifest_ranges(&p);
    for a in args {
        roots.remove(a);
    }
    let lock = Lock::read(&p.root).unwrap_or_else(|e| fail(&e, None));
    if roots.is_empty() {
        remove_lockfile(&p); // chun-01y
        install::remove_all(&p.state_dir());
    } else if let Some(l) = lock.as_ref().filter(|l| satisfies(l, &roots)) {
        let pruned = prune_lock(l, &roots);
        install::install(&p.state_dir(), &cache_dir(), &pruned.packages)
            .unwrap_or_else(|e| fail(&e, None));
        write(&p.root.join(LOCKFILE), &pruned.render());
    } else {
        // No usable lock: resolve what remains (needs the index).
        let pins = lock.as_ref().map(Lock::pins).unwrap_or_default();
        let index = AkkuIndex::fetch(&cache_dir(), &p.registry).unwrap_or_else(|e| fail(&e, None));
        let releases = resolve(&roots, &pins, &index).unwrap_or_else(|e| fail(&e, None));
        finish(&p, &index, &releases);
    }
    let text = std::fs::read_to_string(p.root.join(MANIFEST)).unwrap();
    let mut doc: DocumentMut = text.parse().unwrap();
    if let Some(t) = doc
        .get_mut("dependencies")
        .and_then(|t| t.as_table_like_mut())
    {
        for a in args {
            t.remove(a);
        }
    }
    write(&p.root.join(MANIFEST), &doc.to_string());
    for a in args {
        println!("removed {a}");
    }
    0
}

// chun-5s2
/// `chun update [pkg...]`: re-resolves against a fresh index, moving the named
/// packages (or all) to the newest versions chun.toml's ranges allow. Other
/// packages keep their locked versions when they still fit. chun.toml is not
/// changed; to go beyond a range, edit it or `chun add pkg@range`.
pub fn update(args: &[String]) -> i32 {
    if args.iter().any(|a| a.starts_with('-')) {
        fail("usage: chun update [package ...]", None);
    }
    let p = project();
    let roots = manifest_ranges(&p);
    if roots.is_empty() {
        // chun-01y
        if let Some(a) = args.first() {
            fail(
                &format!("`{a}` is not a dependency: {MANIFEST} has none"),
                None,
            );
        }
        println!("no dependencies");
        return 0;
    }
    let lock = Lock::read(&p.root).unwrap_or_else(|e| fail(&e, None));
    let old = lock.as_ref().map(Lock::pins).unwrap_or_default();
    for a in args {
        if !roots.contains_key(a) && !old.contains_key(a) {
            fail(
                &format!("`{a}` is neither a dependency in {MANIFEST} nor in {LOCKFILE}"),
                None,
            );
        }
    }
    // chun-01y: `chun update a b` moves only a and b. Every other locked
    // package is held at its version (unless chun.toml no longer allows it),
    // so the outcome never depends on package names.
    let hold: BTreeMap<String, String> = if args.is_empty() {
        BTreeMap::new()
    } else {
        old.iter()
            .filter(|(n, v)| {
                !args.contains(n)
                    && roots
                        .get(*n)
                        .is_none_or(|rg| Version::parse(v).is_ok_and(|v| rg.matches(&v)))
            })
            .map(|(n, v)| (n.clone(), v.clone()))
            .collect()
    };
    let index = AkkuIndex::fetch(&cache_dir(), &p.registry).unwrap_or_else(|e| fail(&e, None));
    let releases =
        resolve_held(&roots, &BTreeMap::new(), &hold, &index).unwrap_or_else(|e| fail(&e, None));
    finish(&p, &index, &releases);
    let new: BTreeMap<&str, String> = releases
        .iter()
        .map(|r| (r.name.as_str(), r.version.to_string()))
        .collect();
    let mut changed = 0;
    for (n, v) in &new {
        match old.get(*n) {
            Some(o) if o != v => {
                println!("updated {n} {o} -> {v}");
                changed += 1;
            }
            None => {
                println!("added {n} {v}");
                changed += 1;
            }
            _ => {}
        }
    }
    for (n, o) in &old {
        if !new.contains_key(n.as_str()) {
            println!("removed {n} {o}");
            changed += 1;
        }
    }
    if changed == 0 {
        println!("everything is up to date");
    }
    // chun-01y: say when a held package is what keeps a named one back.
    for a in args {
        let (Some(rg), Some(now)) = (roots.get(a), new.get(a.as_str())) else {
            continue;
        };
        let best = index
            .releases(a)
            .into_iter()
            .map(|r| &r.version)
            .filter(|v| rg.matches(v))
            .max();
        if let Some(best) = best
            && best.to_string() != *now
        {
            println!(
                "note: {a} {best} is allowed by {MANIFEST} but needs other locked packages to change; run `chun update` to move everything"
            );
        }
    }
    0
}

/// Installs the resolved set and writes the lockfile.
fn finish(p: &Project, reg: &dyn Registry, releases: &[Release]) {
    let lock = Lock::from_releases(reg.kind(), reg.source(), reg.snapshot(), releases);
    install::install(&p.state_dir(), &cache_dir(), &lock.packages)
        .unwrap_or_else(|e| fail(&e, None));
    write(&p.root.join(LOCKFILE), &lock.render());
    println!(
        "installed {} package{}",
        lock.packages.len(),
        plural(lock.packages.len())
    );
}

/// The lockfile covers every manifest dependency (with a matching version)
/// and is closed under its own dependency lists.
fn satisfies(l: &Lock, roots: &BTreeMap<String, Range>) -> bool {
    let by: BTreeMap<&str, &str> = l
        .packages
        .iter()
        .map(|p| (p.name.as_str(), p.version.as_str()))
        .collect();
    let roots_ok = roots.iter().all(|(n, rg)| {
        by.get(n.as_str())
            .and_then(|v| Version::parse(v).ok())
            .is_some_and(|v| rg.matches(&v))
    });
    roots_ok
        && l.packages
            .iter()
            .all(|p| p.deps.iter().all(|d| by.contains_key(d.as_str())))
}

/// chun-icx: the lock restricted to packages reachable from the roots.
fn prune_lock(l: &Lock, roots: &BTreeMap<String, Range>) -> Lock {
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

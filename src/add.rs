// chun-q6d
//! `chun add <pkg>[@range]...` and `chun install`.
//!
//! Order of effects: resolve, install, then write chun.lock and chun.toml.
//! If anything fails, the manifest and lockfile are left untouched.

use crate::fail;
use crate::pkg::akku::AkkuIndex;
use crate::pkg::install;
use crate::pkg::lock::{LOCKFILE, Lock};
use crate::pkg::resolve::resolve;
use crate::pkg::semver::{Range, Version};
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
        .map(|(n, r)| {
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
    let p = project();
    let mut roots = manifest_ranges(&p);
    let lock = Lock::read(&p.root).unwrap_or_else(|e| fail(&e, None));
    let pins = lock.as_ref().map(Lock::pins).unwrap_or_default();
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
        install::remove_all(&p.state_dir());
        let _ = std::fs::remove_file(p.root.join(LOCKFILE));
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
    let index = AkkuIndex::fetch(&cache_dir(), &p.registry).unwrap_or_else(|e| fail(&e, None));
    let releases = resolve(&roots, &pins, &index).unwrap_or_else(|e| fail(&e, None));
    finish(&p, &index, &releases);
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

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn write(path: &std::path::Path, text: &str) {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, path))
        .unwrap_or_else(|e| fail(&format!("cannot write {}: {e}", path.display()), None));
}

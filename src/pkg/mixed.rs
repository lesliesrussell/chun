//! Collect direct Git sources and solve the resulting Akku requirements.

use super::akku::AkkuIndex;
use super::git::Repository;
use super::git_cache;
use super::git_manifest::Manifest;
use super::lock::{Lock, Locked, LockedGit};
use super::resolve::resolve_requirements;
use super::semver::{Range, Version};
use super::source::{Dependency, GitSource, Selector};
use super::{Registry, Release};
use crate::project::RegistryConfig;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub type Roots = BTreeMap<String, Dependency>;

pub struct Graph<'a> {
    cache: &'a Path,
    previous: Option<&'a Lock>,
    update: Option<&'a [String]>,
    git: BTreeMap<String, (Locked, String)>,
    pending: BTreeMap<String, (Locked, Manifest)>,
    extra: Vec<(String, Range, String)>,
    snapshots: BTreeMap<String, git_cache::Snapshot>,
}

impl<'a> Graph<'a> {
    pub fn new(cache: &'a Path, previous: Option<&'a Lock>, update: Option<&'a [String]>) -> Self {
        Self {
            cache,
            previous,
            update,
            git: BTreeMap::new(),
            pending: BTreeMap::new(),
            extra: Vec::new(),
            snapshots: BTreeMap::new(),
        }
    }

    pub fn discover(&mut self, source: &GitSource) -> Result<(String, GitSource), String> {
        let prior = self.previous.and_then(|lock| {
            lock.packages.iter().find(|p| {
                p.git
                    .as_ref()
                    .is_some_and(|g| source_matches(source, &g.source))
            })
        });
        let (package, manifest) = self.load(source, None, prior)?;
        let name = package.name.clone();
        let source = package.git.as_ref().unwrap().source.clone();
        self.pending.insert(name.clone(), (package, manifest));
        Ok((name, source))
    }

    fn load(
        &mut self,
        source: &GitSource,
        expected: Option<&str>,
        prior: Option<&Locked>,
    ) -> Result<(Locked, Manifest), String> {
        let (git, snapshot) = if let Some(prior) = prior {
            (
                prior.git.as_ref().unwrap().clone(),
                git_cache::locked_snapshot(self.cache, prior, false)?,
            )
        } else {
            let repo = Repository::fetch(source)?;
            let snapshot = git_cache::Snapshot::fetch(&repo, expected, None)?;
            (
                LockedGit {
                    source: repo.source.clone(),
                    commit: repo.commit.clone(),
                },
                snapshot,
            )
        };
        let root = git_cache::package_root(&snapshot.path, git.source.subdir.as_deref())?;
        let manifest = Manifest::read(&root, &git.source.url, expected)?;
        let hash = snapshot.hash.clone();
        self.snapshots.insert(hash.clone(), snapshot);
        if let Some(prior) = prior {
            return Ok((prior.clone(), manifest));
        }
        let source = &git.source;
        if manifest.inferred {
            eprintln!(
                "warning: {} has no chun.toml or Akku.manifest; using src as its library root",
                source.url
            );
        }
        if source.selector == Selector::Default {
            eprintln!("using the default branch of {}", source.url);
        }
        let package = Locked {
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            url: source.url.clone(),
            sha256: hash,
            deps: manifest.deps.keys().cloned().collect(),
            git: Some(git),
        };
        Ok((package, manifest))
    }

    fn visit(&mut self, name: &str, source: &GitSource, by: &str) -> Result<(), String> {
        if let Some((package, previous_by)) = self.git.get(name) {
            let previous = &package.git.as_ref().unwrap().source;
            return if source_matches(source, previous) {
                Ok(())
            } else {
                Err(format!(
                    "conflicting Git sources for `{name}`: {} {:?} (required by {previous_by}) and {} {:?} (required by {by})",
                    previous.url, previous.selector, source.url, source.selector
                ))
            };
        }
        let prior = self
            .previous
            .and_then(|lock| lock.packages.iter().find(|p| p.name == name));
        let matching = prior.filter(|p| {
            p.git
                .as_ref()
                .is_some_and(|g| source_matches(source, &g.source))
        });
        if self.held(name) && prior.is_some() && matching.is_none() {
            return Err(format!(
                "conflicting sources for `{name}`: Git {} (required by {by}) and its existing lock entry (held by chun update)",
                source.url
            ));
        }
        let use_pin = self.update.is_none() || self.held(name);
        let (package, manifest) = match self.pending.remove(name) {
            Some((p, m))
                if p.git
                    .as_ref()
                    .is_some_and(|g| source_matches(source, &g.source)) =>
            {
                (p, m)
            }
            _ => self
                .load(source, Some(name), matching.filter(|_| use_pin))
                .map_err(|e| format!("{e}\n  Required by {by}"))?,
        };
        self.git.insert(name.into(), (package, by.into()));
        for (dependency, requirement) in manifest.deps {
            match requirement {
                Dependency::Git(source) => self.visit(&dependency, &source, name)?,
                Dependency::Akku(range) => self.extra.push((
                    dependency.clone(),
                    parse_range(&dependency, &range, name)?,
                    name.into(),
                )),
            }
        }
        Ok(())
    }

    fn held(&self, name: &str) -> bool {
        self.update
            .is_some_and(|names| !names.is_empty() && !names.iter().any(|n| n == name))
    }

    pub fn solve(
        mut self,
        roots: &Roots,
        config: &RegistryConfig,
        index: Option<AkkuIndex>,
    ) -> Result<(Lock, Option<AkkuIndex>), String> {
        let mut akku = BTreeMap::new();
        for (name, requirement) in roots {
            match requirement {
                Dependency::Git(source) => self.visit(name, source, "chun.toml")?,
                Dependency::Akku(range) => {
                    akku.insert(name.clone(), parse_range(name, range, "chun.toml")?);
                }
            }
        }
        let mut held = BTreeMap::new();
        let locked: BTreeMap<&str, &Locked> = self
            .previous
            .into_iter()
            .flat_map(|l| &l.packages)
            .map(|p| (p.name.as_str(), p))
            .collect();
        for package in locked.values() {
            if !self.held(&package.name) {
                continue;
            }
            if let Some(git) = &package.git {
                self.visit(
                    &package.name,
                    &git.source,
                    "chun.lock (held by chun update)",
                )?;
            } else {
                let exact =
                    parse_range(&package.name, &format!("={}", package.version), "chun.lock")?;
                self.extra.push((
                    package.name.clone(),
                    exact,
                    "chun.lock (held by chun update)".into(),
                ));
                held.insert(package.name.clone(), package.version.clone());
            }
        }
        let constraints = akku
            .keys()
            .map(|name| (name, "chun.toml"))
            .chain(self.extra.iter().map(|(name, _, by)| (name, by.as_str())));
        for (name, by) in constraints {
            if let Some((git, git_by)) = self.git.get(name) {
                return Err(source_conflict(name, &git.url, git_by, by));
            }
        }
        let index = match index {
            None if !akku.is_empty() || !self.extra.is_empty() => {
                Some(AkkuIndex::fetch(self.cache, config)?)
            }
            index => index,
        };
        let mut registry = Overlay {
            index: index.as_ref(),
            git: &self.git,
            held: BTreeMap::new(),
        };
        for name in held.keys() {
            let p = locked[name.as_str()];
            let indexed = index
                .as_ref()
                .into_iter()
                .flat_map(|i| i.releases(name))
                .find(|r| {
                    r.version.to_string() == p.version
                        && r.url == p.url
                        && r.sha256 == p.sha256
                        && r.deps.iter().map(|(n, _)| n).collect::<BTreeSet<_>>()
                            == p.deps.iter().collect()
                });
            let release = match indexed {
                Some(r) => r.clone(),
                None => Release {
                    name: name.clone(),
                    version: Version::parse(&p.version)?,
                    url: p.url.clone(),
                    sha256: p.sha256.clone(),
                    deps: p
                        .deps
                        .iter()
                        .map(|n| {
                            let dep = locked.get(n.as_str()).ok_or_else(|| {
                                format!("locked package {name} depends on missing {n}")
                            })?;
                            Ok((n.clone(), Range::parse(&format!("={}", dep.version))?))
                        })
                        .collect::<Result<_, String>>()?,
                },
            };
            registry.held.insert(name.clone(), release);
        }
        let pins = if self.update.is_none() {
            self.previous.map(Lock::pins).unwrap_or_default()
        } else {
            BTreeMap::new()
        };
        let releases = resolve_requirements(&akku, &self.extra, &pins, &held, &registry)?;
        let mut lock = Lock::from_releases(
            registry.kind(),
            registry.source(),
            registry.snapshot(),
            &releases,
        );
        lock.packages
            .extend(self.git.into_values().map(|(package, _)| package));
        for package in &mut lock.packages {
            if held.contains_key(&package.name) {
                *package = locked[package.name.as_str()].clone();
            }
        }
        lock.packages.sort_by(|a, b| a.name.cmp(&b.name));
        for snapshot in self.snapshots.values() {
            snapshot.publish(self.cache)?;
        }
        Ok((lock, index))
    }
}

fn parse_range(name: &str, value: &str, by: &str) -> Result<Range, String> {
    Range::parse(value).map_err(|e| format!("{by}: dependency `{name}`: {e}"))
}

pub fn source_matches(asked: &GitSource, concrete: &GitSource) -> bool {
    if asked == concrete {
        return true;
    }
    let Selector::Named(name) = &asked.selector else {
        return false;
    };
    matches!(&concrete.selector, Selector::Tag(r) | Selector::Branch(r) if r == name)
        && asked.url == concrete.url
        && asked.subdir == concrete.subdir
        && asked.verify == concrete.verify
}

struct Overlay<'a> {
    index: Option<&'a AkkuIndex>,
    git: &'a BTreeMap<String, (Locked, String)>,
    held: BTreeMap<String, Release>,
}

impl Registry for Overlay<'_> {
    fn kind(&self) -> &str {
        self.index.map_or("none", Registry::kind)
    }
    fn source(&self) -> &str {
        self.index.map_or("", Registry::source)
    }
    fn snapshot(&self) -> &str {
        self.index.map_or("", Registry::snapshot)
    }

    fn releases(&self, name: &str) -> Vec<&Release> {
        if self.git.contains_key(name) {
            vec![]
        } else if let Some(package) = self.held.get(name) {
            vec![package]
        } else {
            self.index
                .map_or_else(Vec::new, |index| index.releases(name))
        }
    }

    fn suggest(&self, name: &str) -> Vec<String> {
        self.index
            .map_or_else(Vec::new, |index| index.suggest(name))
    }

    fn unavailable(&self, name: &str, requirers: &[&str]) -> Option<String> {
        self.git
            .get(name)
            .map(|(git, by)| source_conflict(name, &git.url, by, &requirers.join(", ")))
    }
}

fn source_conflict(name: &str, url: &str, git_by: &str, akku_by: &str) -> String {
    format!(
        "conflicting sources for `{name}`: Git {url} (required by {git_by}) and Akku (required by {akku_by})"
    )
}

// chun-q6d
//! The Akku package index (https://akkuscm.org) as a [`Registry`].
//!
//! The index is Scheme data; chun parses it with Chez's own reader
//! (`chun __driver akku-index`) instead of a hand-written parser.

use super::fetch::{fetch, sha256_hex};
use super::semver::{Range, Version};
use super::{Registry, Release};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const DEFAULT_INDEX: &str = "https://archive.akkuscm.org/archive/Akku-index.scm";

pub struct AkkuIndex {
    source: String,
    snapshot: String,
    by_name: BTreeMap<String, Vec<Release>>,
}

/// Index location: $CHUN_AKKU_INDEX (URL or path) or the public Akku archive.
pub fn index_source() -> String {
    std::env::var("CHUN_AKKU_INDEX")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_INDEX.into())
}

impl AkkuIndex {
    /// Downloads the index into the cache (content-addressed) and loads it.
    pub fn fetch(cache: &Path) -> Result<AkkuIndex, String> {
        let source = index_source();
        let bytes = fetch(&source).map_err(|e| {
            format!("{e}\n  hint: check your network connection, or point CHUN_AKKU_INDEX at a copy of the index")
        })?;
        let sha = sha256_hex(&bytes);
        let dir = cache.join("akku");
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let path: PathBuf = dir.join(format!("index-{sha}.scm"));
        if !path.is_file() {
            std::fs::write(&path, &bytes)
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        }
        Self::load(&path, source, format!("sha256:{sha}"))
    }

    fn load(path: &Path, source: String, snapshot: String) -> Result<AkkuIndex, String> {
        let exe = std::env::current_exe().map_err(|e| format!("cannot locate chun: {e}"))?;
        let out = Command::new(exe)
            .args(["__driver", "akku-index", "--"])
            .arg(path)
            .output()
            .map_err(|e| format!("reading the Akku index: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "the Akku index at {source} could not be read:\n{}",
                String::from_utf8_lossy(&out.stderr).trim_end()
            ));
        }
        let mut by_name: BTreeMap<String, Vec<Release>> = BTreeMap::new();
        let mut current: Option<Release> = None;
        let push = |r: Option<Release>, m: &mut BTreeMap<String, Vec<Release>>| {
            if let Some(r) = r {
                m.entry(r.name.clone()).or_default().push(r);
            }
        };
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let f: Vec<&str> = line.split('\t').collect();
            match f.as_slice() {
                ["P", name, ver, url, sha] => {
                    push(current.take(), &mut by_name);
                    // Releases with versions or ranges we cannot parse are left
                    // out rather than guessed at.
                    // chun-icx: the sha256 becomes a cache file name.
                    let sha_ok = sha.len() == 64 && sha.bytes().all(|c| c.is_ascii_hexdigit());
                    current = Version::parse(ver)
                        .ok()
                        .filter(|_| sha_ok)
                        .map(|version| Release {
                            name: name.to_string(),
                            version,
                            url: url.to_string(),
                            sha256: sha.to_lowercase(),
                            deps: vec![],
                        });
                }
                // chun-icx: a dependency form chun cannot read drops the whole
                // release rather than installing it without that dependency.
                ["BAD"] => current = None,
                ["D", name, range] => {
                    if let Some(r) = current.as_mut() {
                        match Range::parse(range) {
                            Ok(rg) => r.deps.push((name.to_string(), rg)),
                            Err(_) => current = None,
                        }
                    }
                }
                _ => {}
            }
        }
        push(current.take(), &mut by_name);
        if by_name.is_empty() {
            return Err(format!("the Akku index at {source} contains no packages"));
        }
        Ok(AkkuIndex {
            source,
            snapshot,
            by_name,
        })
    }
}

impl Registry for AkkuIndex {
    fn kind(&self) -> &str {
        "akku"
    }
    fn source(&self) -> &str {
        &self.source
    }
    fn snapshot(&self) -> &str {
        &self.snapshot
    }
    fn releases(&self, name: &str) -> Vec<&Release> {
        self.by_name
            .get(name)
            .map(|v| v.iter().collect())
            .unwrap_or_default()
    }
    fn suggest(&self, name: &str) -> Vec<String> {
        let n = name.to_lowercase();
        self.by_name
            .keys()
            .filter(|k| k.to_lowercase().contains(&n))
            .take(5)
            .cloned()
            .collect()
    }
}

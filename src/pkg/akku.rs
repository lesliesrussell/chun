// chun-q6d
//! The Akku package index (https://akkuscm.org) as a [`Registry`].
//!
//! The index is Scheme data; chun parses it with Chez's own reader
//! (`chun __driver akku-index`) instead of a hand-written parser.

use super::fetch::{fetch, sha256_hex};
use super::semver::{Range, Version};
use super::{Registry, Release};
// chun-4lx
use crate::project::RegistryConfig;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const DEFAULT_INDEX: &str = "https://archive.akkuscm.org/archive/Akku-index.scm";

pub struct AkkuIndex {
    source: String,
    snapshot: String,
    by_name: BTreeMap<String, Vec<Release>>,
    /// Fingerprint of the key that signed this index (chun-6gw).
    pub signer: String,
}

// chun-4lx
/// Index location: CHUN_AKKU_INDEX, else chun.toml's [registry] index, else
/// the public Akku archive.
pub fn index_source(cfg: &RegistryConfig) -> String {
    index_env()
        .or_else(|| cfg.index.clone())
        .unwrap_or_else(|| DEFAULT_INDEX.into())
}

// chun-01y
fn index_env() -> Option<String> {
    std::env::var("CHUN_AKKU_INDEX")
        .ok()
        .filter(|s| !s.is_empty())
}

impl AkkuIndex {
    /// Downloads the index, verifies its OpenPGP signature (chun-6gw), caches
    /// it (content-addressed) and loads it. An unsigned or badly signed index
    /// is never used.
    // chun-4lx
    pub fn fetch(cache: &Path, cfg: &RegistryConfig) -> Result<AkkuIndex, String> {
        let source = index_source(cfg);
        let bytes = fetch(&source).map_err(|e| {
            format!("{e}\n  hint: check your network connection, or set [registry] index in chun.toml (or CHUN_AKKU_INDEX) to a copy of the index")
        })?;
        let signer = verify_index(&source, &bytes, cfg)?;
        let sha = sha256_hex(&bytes);
        let dir = cache.join("akku");
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let path: PathBuf = dir.join(format!("index-{sha}.scm"));
        if !path.is_file() {
            std::fs::write(&path, &bytes)
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        }
        let mut idx = Self::load(&path, source, format!("sha256:{sha}"))?;
        idx.signer = signer;
        // chun-01y: chun.lock records chun.toml's spelling, not this
        // machine's absolute path.
        if index_env().is_none()
            && let Some(w) = &cfg.index_as_written
        {
            idx.source = w.clone();
        }
        Ok(idx)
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
            signer: String::new(),
        })
    }
}

/// chun-6gw: where Akku publishes the detached signature of an index: next
/// to it, under by-sha1/<first two hex digits>/<sha1>.sig (fetching by hash
/// avoids racing an index update between the two downloads).
pub fn signature_location(source: &str, index: &[u8]) -> String {
    use sha1::{Digest, Sha1};
    let h: String = Sha1::digest(index)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let base = source.rsplit_once('/').map_or(".", |(b, _)| b);
    format!("{base}/by-sha1/{}/{h}.sig", &h[..2])
}

/// Trusted keys: the pinned Akku archive key, or the key file named by
/// $CHUN_AKKU_KEY (for a mirror that signs with its own key). There is no way
/// to skip verification.
// chun-4lx
fn trusted_keys(cfg: &RegistryConfig) -> Result<(Vec<u8>, String), String> {
    let env = std::env::var("CHUN_AKKU_KEY")
        .ok()
        .filter(|s| !s.is_empty());
    match (env, &cfg.key) {
        (Some(p), _) => std::fs::read(&p)
            .map(|k| (k, format!("the key in CHUN_AKKU_KEY ({p})")))
            .map_err(|e| format!("CHUN_AKKU_KEY={p}: cannot read key file: {e}")),
        // chun-4lx
        (None, Some(p)) => std::fs::read(p)
            .map(|k| {
                (
                    k,
                    format!("the key in chun.toml [registry] key ({})", p.display()),
                )
            })
            .map_err(|e| {
                format!(
                    "chun.toml [registry] key {}: cannot read key file: {e}",
                    p.display()
                )
            }),
        (None, None) => Ok((
            super::sig::AKKU_ARCHIVE_KEY.to_vec(),
            format!("Akku's archive key {}", super::sig::AKKU_ARCHIVE_FPR),
        )),
    }
}

// chun-4lx
fn verify_index(source: &str, bytes: &[u8], cfg: &RegistryConfig) -> Result<String, String> {
    let sig_loc = signature_location(source, bytes);
    let sig = fetch(&sig_loc).map_err(|e| {
        format!("cannot get the signature for the Akku index: {e}\n  hint: chun only uses signed indexes; a mirror must publish by-sha1/<xx>/<sha1>.sig too")
    })?;
    let (keys, desc) = trusted_keys(cfg)?;
    super::sig::verify(bytes, &sig, &keys).map_err(|e| {
        format!("the Akku index from {source} failed signature verification against {desc}: {e}\n  hint: refusing to use it; the download may be tampered with or the mirror misconfigured")
    })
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

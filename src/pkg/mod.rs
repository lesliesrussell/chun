// chun-q6d
//! Packages: a registry interface (Akku first), resolution, lockfile, install.

pub mod akku;
pub mod fetch;
pub mod git;
pub mod git_cache;
pub mod git_manifest;
pub mod install;
pub mod lock;
pub mod mixed;
pub mod resolve;
pub mod semver;
pub mod sig;
pub mod source;
pub mod submodules;

use semver::{Range, Version};

/// One installable release of a package.
#[derive(Clone, Debug)]
pub struct Release {
    pub name: String,
    pub version: Version,
    pub url: String,
    pub sha256: String,
    pub deps: Vec<(String, Range)>,
}

/// A source of package metadata. Akku's index is the first implementation;
/// a custom registry only has to provide these.
pub trait Registry {
    /// Stable identifier recorded in the lockfile (e.g. "akku").
    fn kind(&self) -> &str;
    /// Where the metadata came from (URL or path), for the lockfile.
    fn source(&self) -> &str;
    /// Content hash of the metadata snapshot used for resolution.
    fn snapshot(&self) -> &str;
    /// All releases of `name`, any order. Empty if unknown.
    fn releases(&self, name: &str) -> Vec<&Release>;
    /// Names similar to `name`, for "did you mean" hints.
    fn suggest(&self, name: &str) -> Vec<String>;
    fn unavailable(&self, _name: &str, _requirers: &[&str]) -> Option<String> {
        None
    }
}

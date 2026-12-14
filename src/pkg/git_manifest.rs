//! Read package metadata from a verified Git snapshot.

use super::source::Dependency;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Manifest {
    pub name: String,
    pub version: String,
    pub deps: BTreeMap<String, Dependency>,
    pub roots: Vec<PathBuf>,
    pub inferred: bool,
}

impl Manifest {
    pub fn read(root: &Path, url: &str, expected_name: Option<&str>) -> Result<Self, String> {
        let mut manifest = if root.join("chun.toml").is_file() {
            let project = crate::project::Project::load(root)?;
            let version = project
                .version
                .ok_or("chun.toml: Git package needs a version")?;
            Self {
                name: project.name,
                version,
                deps: project.deps,
                roots: project.lib_dirs,
                inferred: false,
            }
        } else if root.join("Akku.manifest").is_file() {
            Self::akku(root)?
        } else {
            let basename = url.trim_end_matches('/').rsplit('/').next().unwrap_or("");
            let name = expected_name.unwrap_or(basename.strip_suffix(".git").unwrap_or(basename));
            Self {
                name: name.into(),
                version: "0.0.0".into(),
                deps: BTreeMap::new(),
                roots: vec![root.join("src")],
                inferred: true,
            }
        };
        if manifest.name.is_empty() || manifest.name.chars().any(char::is_control) {
            return Err("Git package has an invalid name".into());
        }
        if let Some(name) = expected_name
            && name != manifest.name
        {
            return Err(format!(
                "dependency {name:?} from {url} declares package {:?}",
                manifest.name
            ));
        }
        super::semver::Version::parse(&manifest.version)
            .map_err(|e| format!("{}: invalid Git package version: {e}", manifest.name))?;
        manifest.roots.retain(|lib| lib.is_dir());
        if manifest.roots.is_empty() {
            return Err(format!(
                "{}: no library roots found in {url}",
                manifest.name
            ));
        }
        let canonical_root = fs::canonicalize(root).map_err(|e| e.to_string())?;
        for lib in &manifest.roots {
            if !fs::canonicalize(lib).is_ok_and(|p| p.starts_with(&canonical_root)) {
                return Err(format!(
                    "library root {} escapes Git package",
                    lib.display()
                ));
            }
        }
        Ok(manifest)
    }

    pub(super) fn akku(root: &Path) -> Result<Self, String> {
        let output = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
            .args(["__driver", "akku-manifest", "--"])
            .arg(root.join("Akku.manifest"))
            .output()
            .map_err(|e| format!("cannot read Akku.manifest: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "cannot read Akku.manifest: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let mut lines = std::str::from_utf8(&output.stdout)
            .map_err(|e| e.to_string())?
            .lines();
        let Some(("P", name, version)) = fields(lines.next().unwrap_or("")) else {
            return Err("Akku.manifest: missing package identity".into());
        };
        let mut deps = BTreeMap::new();
        for line in lines {
            let Some(("D", name, range)) = fields(line) else {
                return Err("Akku.manifest: malformed dependency".into());
            };
            if deps
                .insert(name.into(), Dependency::Akku(range.into()))
                .is_some()
            {
                return Err(format!("Akku.manifest: dependency {name:?} appears twice"));
            }
        }
        Ok(Self {
            name: name.into(),
            version: version.into(),
            deps,
            roots: vec![root.to_owned()],
            inferred: false,
        })
    }
}

fn fields(line: &str) -> Option<(&str, &str, &str)> {
    let (kind, rest) = line.split_once('\t')?;
    let (name, value) = rest.split_once('\t')?;
    Some((kind, name, value))
}

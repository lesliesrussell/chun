// chun-bru
//! Locating a project and reading its chun.toml.

use std::fs;
use std::path::{Path, PathBuf};
use toml_edit::DocumentMut;

pub const MANIFEST: &str = "chun.toml";
/// chun's per-project state (compiled objects, installed deps). Always regenerable.
pub const STATE_DIR: &str = ".chun";

pub struct Project {
    pub root: PathBuf,
    pub name: String,
    pub entry: PathBuf,
    /// Source library directories, absolute.
    pub lib_dirs: Vec<PathBuf>,
    /// chun-q6d: [dependencies] name -> range string.
    pub deps: std::collections::BTreeMap<String, String>,
    /// chun-4lx: [registry] settings (environment variables override them).
    pub registry: RegistryConfig,
}

// chun-4lx
#[derive(Default, Clone)]
pub struct RegistryConfig {
    /// Index URL, or an absolute path (relative paths are resolved against
    /// the project root when the manifest is read).
    pub index: Option<String>,
    /// Trusted key file, absolute.
    pub key: Option<PathBuf>,
}

impl Project {
    /// Finds chun.toml in `start` or an ancestor.
    pub fn find(start: &Path) -> Option<Result<Project, String>> {
        let mut dir = Some(start);
        while let Some(d) = dir {
            if d.join(MANIFEST).is_file() {
                return Some(Project::load(d));
            }
            dir = d.parent();
        }
        None
    }

    pub fn load(root: &Path) -> Result<Project, String> {
        let path = root.join(MANIFEST);
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let doc: DocumentMut = text
            .parse()
            .map_err(|e| format!("{} is not valid TOML:\n{e}", path.display()))?;
        let pkg = doc
            .get("package")
            .and_then(|p| p.as_table())
            .ok_or_else(|| format!("{}: missing [package] table", path.display()))?;
        let get = |k: &str| pkg.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let name =
            get("name").ok_or_else(|| format!("{}: [package] needs a `name`", path.display()))?;
        // chun-icx: the name becomes a library prefix and the default build
        // output file name, so the init rule applies to every manifest.
        if !crate::init::valid_name(&name) {
            return Err(format!(
                "{}: package name {name:?} is invalid: use lowercase letters, digits and `-`, starting with a letter",
                path.display()
            ));
        }
        let entry = root.join(get("entry").unwrap_or_else(|| "src/main.ss".into()));
        let libs: Vec<String> = match pkg.get("libs") {
            None => vec!["src".into()],
            Some(v) => v
                .as_array()
                .and_then(|a| a.iter().map(|x| x.as_str().map(str::to_string)).collect())
                .ok_or_else(|| format!("{}: `libs` must be an array of strings", path.display()))?,
        };
        // chun-icx: library dirs must be relative and inside the project, so
        // their objects land in .chun/obj (never next to sources, never shared
        // between optimize levels).
        for l in &libs {
            let lp = Path::new(l);
            if lp.as_os_str().is_empty()
                || !lp.components().all(|c| {
                    matches!(
                        c,
                        std::path::Component::Normal(_) | std::path::Component::CurDir
                    )
                })
            {
                return Err(format!(
                    "{}: libs entry {l:?} must be a relative path inside the project (no `..`, not absolute)",
                    path.display()
                ));
            }
        }
        // chun-q6d
        let mut deps = std::collections::BTreeMap::new();
        if let Some(t) = doc.get("dependencies") {
            let t = t
                .as_table_like()
                .ok_or_else(|| format!("{}: [dependencies] must be a table", path.display()))?;
            for (k, v) in t.iter() {
                let r = v.as_str().ok_or_else(|| {
                    format!(
                        "{}: dependency `{k}` must be a version range string, e.g. \"^1.0.0\"",
                        path.display()
                    )
                })?;
                deps.insert(k.to_string(), r.to_string());
            }
        }
        // chun-4lx
        let mut registry = RegistryConfig::default();
        if let Some(t) = doc.get("registry") {
            let t = t
                .as_table_like()
                .ok_or_else(|| format!("{}: [registry] must be a table", path.display()))?;
            for (k, v) in t.iter() {
                let v = v.as_str().filter(|v| !v.is_empty()).ok_or_else(|| {
                    format!(
                        "{}: [registry] {k} must be a non-empty string",
                        path.display()
                    )
                })?;
                match k {
                    "index" => {
                        registry.index = Some(if v.contains("://") || Path::new(v).is_absolute() {
                            v.to_string()
                        } else {
                            root.join(v).display().to_string()
                        })
                    }
                    "key" => registry.key = Some(root.join(v)),
                    _ => {
                        return Err(format!(
                            "{}: unknown key `{k}` in [registry] (known: index, key)",
                            path.display()
                        ));
                    }
                }
            }
        }
        Ok(Project {
            root: root.to_path_buf(),
            name,
            entry,
            lib_dirs: libs.iter().map(|l| root.join(l)).collect(),
            deps,
            registry,
        })
    }

    pub fn state_dir(&self) -> PathBuf {
        self.root.join(STATE_DIR)
    }

    /// (source dir, object dir) pairs handed to Chez's `library-directories`.
    /// Objects mirror the project layout under .chun/obj so they are never
    /// written next to sources.
    /// `obj_root` separates object trees compiled with different settings
    /// (e.g. `chun build` needs .wpo files and its own optimize level).
    pub fn library_dirs(&self, obj_root: &Path, extra: &[PathBuf]) -> Vec<(PathBuf, PathBuf)> {
        let obj = obj_root.to_path_buf();
        let mut v = Vec::new();
        for d in self.lib_dirs.iter().chain(extra) {
            let rel = d.strip_prefix(&self.root).unwrap_or(d);
            v.push((d.clone(), obj.join(rel)));
        }
        let deps = self.state_dir().join("deps").join("lib");
        if deps.is_dir() {
            v.push((deps, obj.join("deps")));
        }
        v
    }
}

/// chun-icx: deletes compiled objects whose source library no longer exists.
/// Chez's library manager happily loads an object without its source, so a
/// deleted library (or a removed package) would otherwise keep working.
pub fn prune_stale_objects(dirs: &[(PathBuf, PathBuf)]) {
    fn walk(src: &Path, obj: &Path, rel: &Path) {
        let Ok(rd) = fs::read_dir(obj.join(rel)) else {
            return;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let r = rel.join(&name);
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                walk(src, obj, &r);
                continue;
            }
            let stem = if let Some(s) = name
                .strip_suffix(".chezscheme.so")
                .or(name.strip_suffix(".chezscheme.wpo"))
            {
                vec![format!("{s}.chezscheme.sls")]
            } else if let Some(s) = name.strip_suffix(".so").or(name.strip_suffix(".wpo")) {
                [".ss", ".sls", ".scm", ".sch"]
                    .iter()
                    .map(|x| format!("{s}{x}"))
                    .collect()
            } else {
                continue;
            };
            let dir = src.join(rel);
            if !stem.iter().any(|f| dir.join(f).is_file()) {
                let _ = fs::remove_file(obj.join(&r));
            }
        }
    }
    for (src, obj) in dirs {
        walk(src, obj, Path::new(""));
    }
}

/// Driver arguments for a set of library dirs.
pub fn lib_args(dirs: &[(PathBuf, PathBuf)]) -> Vec<String> {
    let mut a = Vec::new();
    for (s, o) in dirs {
        a.push("--lib".into());
        a.push(s.display().to_string());
        a.push(o.display().to_string());
    }
    a
}

/// Per-user cache: $XDG_CACHE_HOME/chun or ~/.cache/chun.
pub fn cache_dir() -> PathBuf {
    if let Some(x) = std::env::var_os("XDG_CACHE_HOME").filter(|x| !x.is_empty()) {
        return PathBuf::from(x).join("chun");
    }
    match std::env::var_os("HOME") {
        Some(h) => PathBuf::from(h).join(".cache").join("chun"),
        None => crate::fail(
            "cannot locate a cache directory: neither XDG_CACHE_HOME nor HOME is set",
            None,
        ),
    }
}

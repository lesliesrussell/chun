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
    // chun-4lx
    /// [registry] settings (environment variables override them).
    pub registry: RegistryConfig,
}

// chun-4lx
#[derive(Default, Clone)]
pub struct RegistryConfig {
    /// Index URL, or an absolute path (relative paths are resolved against
    /// the project root when the manifest is read).
    pub index: Option<String>,
    // chun-01y
    /// `index` exactly as written in chun.toml, for chun.lock (the same on
    /// every machine, unlike the resolved path).
    pub index_as_written: Option<String>,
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
                        registry.index_as_written = Some(v.to_string()); // chun-01y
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
        // chun-7e3
        // R7RS libraries of the project, converted.
        if let Err(e) = self.sync_r7() {
            crate::fail(&e, None);
        }
        let r7 = self.state_dir().join("r7");
        if r7.is_dir() {
            v.push((r7, obj.join("r7")));
        }
        let deps = self.state_dir().join("deps").join("lib");
        if deps.is_dir() {
            v.push((deps, obj.join("deps")));
        }
        v
    }

    // chun-7e3
    /// Converts the project's R7RS `.sld` libraries into .chun/r7, at the
    /// path Chez derives from each library's name. Files are rewritten only
    /// when their content changes (so objects stay fresh), and outputs whose
    /// source is gone are deleted. A conversion error is an error: this is
    /// the user's own code.
    fn sync_r7(&self) -> Result<(), String> {
        let out = self.state_dir().join("r7");
        let mut wanted: std::collections::BTreeMap<PathBuf, (Vec<u8>, String)> =
            std::collections::BTreeMap::new();
        for dir in &self.lib_dirs {
            let mut rels = Vec::new();
            find_sld(dir, Path::new(""), &mut rels);
            if rels.is_empty() {
                continue;
            }
            // chun-01y: per process, so concurrent chun commands never share it
            let tmp = self
                .state_dir()
                .join(format!("r7.tmp.{}", std::process::id()));
            let _ = fs::remove_dir_all(&tmp);
            let _cleanup = RemoveOnDrop(tmp.clone());
            let exe = std::env::current_exe().map_err(|e| format!("cannot locate chun: {e}"))?;
            let o = std::process::Command::new(exe)
                .args(["__driver", "r7-translate", "--"])
                .arg(dir)
                .arg(&tmp)
                .args(&rels)
                .output()
                .map_err(|e| format!("converting R7RS libraries: {e}"))?;
            if !o.status.success() {
                return Err(format!(
                    "converting R7RS libraries in {} failed:\n{}",
                    dir.display(),
                    String::from_utf8_lossy(&o.stderr)
                ));
            }
            let shown = |rel: &str| {
                dir.strip_prefix(&self.root)
                    .unwrap_or(dir)
                    .join(rel)
                    .display()
                    .to_string()
            };
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                let f: Vec<&str> = line.split('\t').collect();
                match f.as_slice() {
                    ["R", rel, _orig, name @ ..] => {
                        // chun-01y
                        if name.is_empty() {
                            return Err(format!("{}: the library name is empty", shown(rel)));
                        }
                        if name.iter().any(|c| {
                            c.is_empty() || *c == "." || *c == ".." || c.contains(['/', '\\'])
                        }) {
                            return Err(format!(
                                "{}: library name part is not a plain file name",
                                shown(rel)
                            ));
                        }
                        let target = out.join(format!("{}.sls", name.join("/")));
                        let body = fs::read(tmp.join(format!("{rel}.sls")))
                            .map_err(|e| format!("{}: converted file missing: {e}", shown(rel)))?;
                        if let Some((_, other)) = wanted.insert(target, (body, shown(rel))) {
                            return Err(format!(
                                "{} and {} both define library ({})",
                                other,
                                shown(rel),
                                name.join(" ")
                            ));
                        }
                    }
                    ["E", rel, msg @ ..] => {
                        return Err(format!("{}: {}", shown(rel), msg.join(" ")));
                    }
                    // chun-01y
                    _ => {
                        return Err(format!(
                            "unexpected output from the R7RS converter: {line:?}"
                        ));
                    }
                }
            }
        }
        // chun-01y: case-insensitive file systems (macOS default) would let
        // (a B) and (a b) overwrite each other.
        let mut folded: std::collections::BTreeMap<String, &String> =
            std::collections::BTreeMap::new();
        for (target, (_, from)) in &wanted {
            if let Some(other) = folded.insert(target.to_string_lossy().to_lowercase(), from) {
                return Err(format!(
                    "{other} and {from} define libraries whose names differ only in case; \
                     they would map to the same file"
                ));
            }
        }
        if wanted.is_empty() {
            let _ = fs::remove_dir_all(&out);
            return Ok(());
        }
        // chun-01y: write-then-rename, so a concurrent reader never sees a
        // half-written file. The temporary file is outside `out`, where a
        // concurrent remove_unwanted cannot delete it.
        let stage = self
            .state_dir()
            .join(format!("r7.stage.{}", std::process::id()));
        let _cleanup = RemoveOnDrop(stage.clone());
        for (i, (target, (body, _))) in wanted.iter().enumerate() {
            if fs::read(target).is_ok_and(|cur| &cur == body) {
                continue;
            }
            let t = stage.join(i.to_string());
            fs::create_dir_all(&stage)
                .and_then(|_| fs::create_dir_all(target.parent().unwrap()))
                .and_then(|_| fs::write(&t, body))
                .and_then(|_| fs::rename(&t, target))
                .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
        }
        remove_unwanted(&out, &wanted);
        Ok(())
    }
}

// chun-7e3
/// `.sld` files under dir (relative paths), skipping hidden dirs.
fn find_sld(root: &Path, rel: &Path, out: &mut Vec<String>) {
    find_sld_in(root, rel, out, &mut std::collections::BTreeSet::new())
}

// chun-01y: follows symlinks (as Chez does), guarding against loops.
fn find_sld_in(
    root: &Path,
    rel: &Path,
    out: &mut Vec<String>,
    seen: &mut std::collections::BTreeSet<PathBuf>,
) {
    let dir = root.join(rel);
    if !fs::canonicalize(&dir).is_ok_and(|c| seen.insert(c)) {
        return;
    }
    let Ok(rd) = fs::read_dir(&dir) else {
        return;
    };
    let mut es: Vec<_> = rd.flatten().collect();
    es.sort_by_key(|e| e.file_name());
    for e in es {
        let name = e.file_name();
        let r = rel.join(&name);
        match fs::metadata(e.path()) {
            Ok(m) if m.is_dir() && !name.to_string_lossy().starts_with('.') => {
                find_sld_in(root, &r, out, seen)
            }
            Ok(m) if m.is_file() && r.extension().is_some_and(|x| x == "sld") => {
                out.push(r.to_string_lossy().into_owned())
            }
            _ => {}
        }
    }
}

// chun-01y
struct RemoveOnDrop(PathBuf);
impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// chun-7e3
fn remove_unwanted(dir: &Path, wanted: &std::collections::BTreeMap<PathBuf, (Vec<u8>, String)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            remove_unwanted(&p, wanted);
            let _ = fs::remove_dir(&p); // only if now empty
        } else if !wanted.contains_key(&p) {
            let _ = fs::remove_file(&p);
        }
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
            // chun-01y: another process's in-flight compile (see driver.ss
            // setup-libs); only an hour-old one is a crash leftover.
            if is_temp_object(&name) {
                let old = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age.as_secs() > 3600);
                if old {
                    let _ = fs::remove_file(obj.join(&r));
                }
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

// chun-01y
/// `<root>.tmp<digits>.so` / `.wpo`, as the driver names objects mid-compile.
fn is_temp_object(name: &str) -> bool {
    let Some(base) = name.strip_suffix(".so").or(name.strip_suffix(".wpo")) else {
        return false;
    };
    base.rsplit_once(".tmp").is_some_and(|(root, pid)| {
        !root.is_empty() && !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())
    })
}

// chun-01y
/// Exclusive per-project lock (blocks until free) for the steps that write
/// .chun: converting R7RS, pruning, and compiling imports. Released when the
/// file is closed.
pub fn lock(dir: &Path) -> fs::File {
    let path = dir.join("lock");
    let f = fs::create_dir_all(dir)
        .and_then(|_| {
            fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)
        })
        .unwrap_or_else(|e| crate::fail(&format!("cannot open {}: {e}", path.display()), None));
    f.lock()
        .unwrap_or_else(|e| crate::fail(&format!("cannot lock {}: {e}", path.display()), None));
    f
}

/// Driver arguments for a set of library dirs.
pub fn lib_args(dirs: &[(PathBuf, PathBuf)], obj_root: &Path) -> Vec<String> {
    let sources = obj_root.join("stdlib-src");
    let objects = obj_root.join("stdlib-obj");
    let chun = sources.join("chun");
    fs::create_dir_all(&chun)
        .unwrap_or_else(|e| crate::fail(&format!("cannot create {}: {e}", chun.display()), None));
    let libraries: &[(&str, &[u8])] = &[
        (
            "json.sls",
            include_bytes!("../runtime/stdlib/chun/json.sls"),
        ),
        (
            "sqlite.sls",
            include_bytes!("../runtime/stdlib/chun/sqlite.sls"),
        ),
        ("io.sls", include_bytes!("../runtime/stdlib/chun/io.sls")),
        (
            "http.sls",
            include_bytes!("../runtime/stdlib/chun/http.sls"),
        ),
        (
            "websocket.sls",
            include_bytes!("../runtime/stdlib/chun/websocket.sls"),
        ),
        ("tls.sls", include_bytes!("../runtime/stdlib/chun/tls.sls")),
    ];
    for (name, source) in libraries {
        crate::build::write_if_changed(&chun.join(name), source);
    }
    let mut a = Vec::new();
    for (s, o) in std::iter::once(&(sources, objects)).chain(dirs) {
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

// chun-01y
#[cfg(test)]
mod temp_object_tests {
    #[test]
    fn temp_object_names() {
        use super::is_temp_object as t;
        assert!(t("k1.tmp40735.so") && t("a.chezscheme.tmp7.wpo"));
        assert!(!t("k1.so") && !t("tmp1.so") && !t("x.tmp.so") && !t("x.tmp12a.so"));
    }
}

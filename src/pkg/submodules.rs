//! Submodule checks use tree entries. Git config only reads diagnostic metadata.

use super::git::{Repository, TempDir, git};
use std::collections::BTreeMap;
use std::path::Path;

const METADATA_LIMIT: u64 = 64 * 1024;

pub fn check(repo: &Repository, entries: &[u8], name: Option<&str>) -> Result<(), String> {
    let root = repo.source.subdir.as_deref().unwrap_or("");
    let prefix = if root.is_empty() {
        String::new()
    } else {
        format!("{root}/")
    };
    let local_marker = format!("{prefix}.gitmodules");
    let mut paths = BTreeMap::new();
    let mut markers = BTreeMap::new();
    let mut manifests = BTreeMap::new();
    for entry in entries.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        let split = entry
            .iter()
            .position(|b| *b == b'\t')
            .ok_or("invalid Git tree entry")?;
        let (header, path) = entry.split_at(split);
        let path = &path[1..];
        let header = std::str::from_utf8(header).map_err(|_| "invalid Git tree header")?;
        let mut fields = header.split_ascii_whitespace();
        let mode = fields.next().ok_or("missing Git tree mode")?;
        let kind = fields.next().ok_or("missing Git tree type")?;
        let oid = fields.next().ok_or("missing Git tree object ID")?;
        if mode == "160000" && (path.starts_with(prefix.as_bytes()) || path == root.as_bytes()) {
            paths.insert(String::from_utf8_lossy(path).into_owned(), None);
        }
        if path == b".gitmodules" || path == local_marker.as_bytes() {
            markers.insert(path, (mode, kind, oid));
        }
        if let Some(path) = path.strip_prefix(prefix.as_bytes())
            && matches!(path, b"chun.toml" | b"Akku.manifest")
            && matches!(mode, "100644" | "100755")
            && kind == "blob"
        {
            manifests.insert(path, oid);
        }
    }
    if paths.is_empty() && !markers.contains_key(local_marker.as_bytes()) {
        return Ok(());
    }
    let git_dir = repo.path();
    for (path, (mode, kind, oid)) in markers {
        if !matches!(mode, "100644" | "100755") || kind != "blob" || !small_blob(&git_dir, oid) {
            continue;
        }
        let declared = config(&git_dir, "--blob", oid);
        let nested = path != b".gitmodules";
        for (p, url) in declared {
            let p = if nested { format!("{prefix}{p}") } else { p };
            if path == local_marker.as_bytes() || paths.contains_key(&p) {
                let value = paths.entry(p).or_insert(None);
                if url.is_some() {
                    *value = url;
                }
            }
        }
    }
    let declared_name = || {
        if let Some(oid) = manifests.get(b"chun.toml".as_slice()) {
            let text = String::from_utf8(blob(&git_dir, oid)?).ok()?;
            let doc: toml_edit::DocumentMut = text.parse().ok()?;
            return Some(doc.get("package")?.get("name")?.as_str()?.to_owned());
        }
        let oid = manifests.get(b"Akku.manifest".as_slice())?;
        let stage = TempDir::create(&std::env::temp_dir()).ok()?;
        std::fs::write(stage.path().join("Akku.manifest"), blob(&git_dir, oid)?).ok()?;
        super::git_manifest::Manifest::akku(stage.path())
            .ok()
            .map(|m| m.name)
    };
    let name = name
        .map(str::to_owned)
        .or_else(declared_name)
        .unwrap_or_else(|| {
            let basename = repo
                .source
                .url
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("");
            basename.strip_suffix(".git").unwrap_or(basename).to_owned()
        });
    Err(error(
        &name,
        &repo.source.url,
        &repo.commit,
        &local_marker,
        paths,
    ))
}

// Old snapshots exported gitlinks as empty directories. Ordinary exported
// directories were created only as parents of tracked entries.
pub fn check_cached(tree: &Path, package: &super::lock::Locked) -> Result<(), String> {
    let git = package.git.as_ref().unwrap();
    let subdir = git.source.subdir.as_deref().unwrap_or("");
    let root = tree.join(subdir);
    let marker = root.join(".gitmodules");
    let mut paths = BTreeMap::new();
    fn empty_dirs(
        tree: &Path,
        dir: &Path,
        paths: &mut BTreeMap<String, Option<String>>,
    ) -> Result<(), String> {
        let entries = std::fs::read_dir(dir)
            .and_then(|entries| entries.collect::<Result<Vec<_>, _>>())
            .map_err(|e| e.to_string())?;
        if entries.is_empty() && dir != tree {
            paths.insert(
                dir.strip_prefix(tree)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                None,
            );
        }
        for entry in entries {
            if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                empty_dirs(tree, &entry.path(), paths)?;
            }
        }
        Ok(())
    }
    empty_dirs(tree, &root, &mut paths)?;
    if paths.is_empty() && std::fs::symlink_metadata(&marker).is_err() {
        return Ok(());
    }
    for file in [tree.join(".gitmodules"), marker.clone()] {
        if !std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file() && m.len() <= METADATA_LIMIT)
        {
            continue;
        }
        for (path, url) in config(tree, "--file", &file.to_string_lossy()) {
            let path = if file == marker && !subdir.is_empty() {
                format!("{subdir}/{path}")
            } else {
                path
            };
            if file == marker || paths.contains_key(&path) {
                let value = paths.entry(path).or_insert(None);
                if url.is_some() {
                    *value = url;
                }
            }
        }
    }
    Err(error(
        &package.name,
        &package.url,
        &git.commit,
        &marker.strip_prefix(tree).unwrap().to_string_lossy(),
        paths,
    ))
}

fn small_blob(repo: &Path, oid: &str) -> bool {
    git(repo, &["cat-file", "-s", oid]).is_ok_and(|size| {
        String::from_utf8_lossy(&size)
            .trim()
            .parse::<u64>()
            .is_ok_and(|n| n <= METADATA_LIMIT)
    })
}

fn blob(repo: &Path, oid: &str) -> Option<Vec<u8>> {
    small_blob(repo, oid)
        .then(|| git(repo, &["cat-file", "blob", oid]).ok())
        .flatten()
}

fn config(repo: &Path, source: &str, value: &str) -> BTreeMap<String, Option<String>> {
    let Ok(data) = git(
        repo,
        &[
            "config",
            "--no-includes",
            source,
            value,
            "--null",
            "--get-regexp",
            r"^submodule\..*\.(path|url)$",
        ],
    ) else {
        return BTreeMap::new();
    };
    let mut fields = BTreeMap::<&str, (Option<&str>, Option<&str>)>::new();
    let Ok(data) = std::str::from_utf8(&data) else {
        return BTreeMap::new();
    };
    for field in data.split('\0') {
        let Some((key, value)) = field.split_once('\n') else {
            continue;
        };
        let Some((section, key)) = key.rsplit_once('.') else {
            continue;
        };
        let pair = fields.entry(section).or_default();
        match key {
            "path" => pair.0 = Some(value),
            "url" => pair.1 = Some(value),
            _ => {}
        }
    }
    fields
        .into_values()
        .filter_map(|(path, url)| Some((path?.into(), url.map(str::to_owned))))
        .collect()
}

fn error(
    name: &str,
    url: &str,
    commit: &str,
    marker: &str,
    paths: BTreeMap<String, Option<String>>,
) -> String {
    let mut message = format!(
        "Git package {name:?} ({url}, commit {commit}): chun does not support Git submodules"
    );
    if paths.is_empty() {
        message += &format!("\n  Found {marker:?}");
    }
    for (path, url) in paths {
        message += &format!("\n  Submodule {path:?}");
        if let Some(url) = url {
            message += &format!(" (URL {url:?})");
        }
    }
    message += "\n  Depend on the submodule's repository directly, or use a fork or release that has the files vendored in.";
    message
}

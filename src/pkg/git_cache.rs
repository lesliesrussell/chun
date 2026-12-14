//! Canonical, content-addressed snapshots of Git trees.

use super::git::{Repository, TempDir, git};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};

pub fn directory(cache: &Path) -> PathBuf {
    cache.join("git").join("trees")
}

pub struct Snapshot {
    pub path: PathBuf,
    pub hash: String,
    stage: Option<TempDir>,
}

impl Snapshot {
    pub fn fetch(
        repo: &Repository,
        name: Option<&str>,
        expected: Option<&str>,
    ) -> Result<Self, String> {
        let git_dir = repo.path();
        let entries = git(&git_dir, &["ls-tree", "-rz", "--full-tree", &repo.commit])?;
        super::submodules::check(repo, &entries, name)?;
        repo.verify_signature()?;
        let stage = TempDir::create(&std::env::temp_dir())?;
        let path = stage.path().join("tree");
        fs::create_dir(&path).map_err(|e| e.to_string())?;
        export(repo, &entries, &path)?;
        let hash = hash_tree(&path)?;
        if let Some(expected) = expected
            && hash != expected
        {
            return Err(format!(
                "Git tree hash mismatch: expected {expected}, got {hash}"
            ));
        }
        package_root(&path, repo.source.subdir.as_deref())?;
        Ok(Self {
            path,
            hash,
            stage: Some(stage),
        })
    }

    pub fn publish(&self, cache: &Path) -> Result<(), String> {
        if self.stage.is_none() || lookup(cache, &self.hash)?.is_some() {
            return Ok(());
        }
        let trees = directory(cache);
        let stage = TempDir::create(&trees)?;
        let tree = stage.path().join("tree");
        self.copy_to(&tree)?;
        let dest = trees.join(&self.hash);
        match fs::rename(&tree, &dest) {
            Ok(()) => Ok(()),
            Err(_) if lookup(cache, &self.hash)?.is_some() => Ok(()),
            Err(e) => Err(format!("cannot cache Git tree {}: {e}", self.hash)),
        }
    }

    pub fn copy_to(&self, dest: &Path) -> Result<(), String> {
        fs::create_dir(dest).map_err(|e| e.to_string())?;
        visit(&self.path, &self.path, &mut |from, rel, meta| {
            let to = dest.join(rel);
            if meta.is_dir() {
                fs::create_dir(to)
            } else if meta.is_symlink() {
                fs::read_link(from).and_then(|target| symlink(target, to))
            } else {
                fs::copy(from, to).map(|_| ())
            }
            .map_err(|e| e.to_string())
        })?;
        if hash_tree(dest)? != self.hash {
            return Err("Git cache tree changed during installation".into());
        }
        Ok(())
    }
}

pub fn lookup(cache: &Path, hash: &str) -> Result<Option<PathBuf>, String> {
    let path = directory(cache).join(hash);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_dir() && hash_tree(&path)? == hash => Ok(Some(path)),
        Ok(_) => Err(format!("Git cache tree {hash} failed verification")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read Git cache tree {hash}: {e}")),
    }
}

fn export(repo: &Repository, entries: &[u8], tree: &Path) -> Result<(), String> {
    let git_dir = repo.path();
    let mut links = Vec::new();
    let mut paths = BTreeMap::new();
    for entry in entries.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        let entry = std::str::from_utf8(entry).map_err(|_| "Git tree contains a non-UTF-8 path")?;
        let (info, name) = entry.split_once('\t').ok_or("invalid Git tree entry")?;
        let mut fields = info.split_ascii_whitespace();
        let mode = fields.next().ok_or("missing Git tree mode")?;
        let kind = fields.next().ok_or("missing Git tree object type")?;
        let oid = fields.next().ok_or("missing Git tree object ID")?;
        if !name.split('/').all(safe_component) {
            return Err(format!("unsafe Git tree path {name:?}"));
        }
        for path in Path::new(name)
            .ancestors()
            .filter(|p| !p.as_os_str().is_empty())
        {
            let path = path.to_str().unwrap();
            if let Some(other) = paths.insert(path.to_lowercase(), path)
                && other != path
            {
                return Err(format!("colliding Git tree paths {other:?} and {path:?}"));
            }
        }
        let dest = tree.join(name);
        fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
        if kind == "commit" && mode == "160000" {
            // Gitlinks outside the package root retain the legacy empty path marker.
            fs::create_dir(&dest).map_err(|e| format!("cannot create {name}: {e}"))?;
            continue;
        }
        if kind != "blob" || !matches!(mode, "100644" | "100755" | "120000") {
            return Err(format!(
                "unsupported Git tree entry {name:?} ({mode} {kind})"
            ));
        }
        let blob = git(&git_dir, &["cat-file", "blob", oid])?;
        if mode == "120000" {
            let target = String::from_utf8(blob).map_err(|_| format!("non-UTF-8 link {name:?}"))?;
            links.push((dest, target));
            continue;
        }
        use std::io::Write;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dest)
            .and_then(|mut file| file.write_all(&blob))
            .and_then(|_| {
                fs::set_permissions(
                    &dest,
                    fs::Permissions::from_mode(if mode == "100755" { 0o755 } else { 0o644 }),
                )
            })
            .map_err(|e| format!("cannot materialize Git file {name:?}: {e}"))?;
    }
    for (dest, target) in links {
        symlink(&target, &dest)
            .map_err(|e| format!("cannot create Git symlink {}: {e}", dest.display()))?;
    }
    Ok(())
}

fn safe_component(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.eq_ignore_ascii_case(".git")
        && !name.contains('\\')
        && !name.chars().any(char::is_control)
}

pub fn package_root(tree: &Path, subdir: Option<&str>) -> Result<PathBuf, String> {
    let path = tree.join(subdir.unwrap_or(""));
    let root = fs::canonicalize(&path)
        .map_err(|e| format!("cannot open Git package root {}: {e}", path.display()))?;
    if !root.is_dir()
        || root
            != fs::canonicalize(tree)
                .map_err(|e| e.to_string())?
                .join(subdir.unwrap_or(""))
    {
        return Err(format!("invalid Git package root {}", path.display()));
    }
    visit(&root, &root, &mut |_, _, _| Ok(()))?;
    Ok(path)
}

fn hash_tree(tree: &Path) -> Result<String, String> {
    let root = fs::canonicalize(tree).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    hash.update(b"chun-git-tree-v1\0");
    visit(&root, &root, &mut |path, name, meta| {
        hash_bytes(&mut hash, name.as_bytes());
        if meta.is_dir() {
            hash.update(b"d");
        } else if meta.is_symlink() {
            hash.update(b"l");
            let target = fs::read_link(path).map_err(|e| e.to_string())?;
            hash_bytes(&mut hash, target.as_os_str().as_encoded_bytes());
        } else {
            hash.update(if meta.permissions().mode() & 0o111 != 0 {
                b"x"
            } else {
                b"f"
            });
            hash.update(meta.len().to_be_bytes());
            let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
            let mut buf = [0; 16384];
            loop {
                let n = file.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                hash.update(&buf[..n]);
            }
        }
        Ok(())
    })?;
    Ok(format!("{:x}", hash.finalize()))
}

fn hash_bytes(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

fn visit(
    root: &Path,
    dir: &Path,
    f: &mut impl FnMut(&Path, &str, &fs::Metadata) -> Result<(), String>,
) -> Result<(), String> {
    let mut entries = fs::read_dir(dir)
        .and_then(|entries| entries.collect::<Result<Vec<_>, _>>())
        .map_err(|e| format!("cannot read Git tree directory {}: {e}", dir.display()))?;
    entries.sort_by_key(fs::DirEntry::file_name);
    let mut folded = std::collections::BTreeSet::new();
    for entry in entries {
        let file_name = entry.file_name();
        let component = file_name.to_str().ok_or("non-UTF-8 Git tree path")?;
        if !safe_component(component) || !folded.insert(component.to_lowercase()) {
            return Err(format!("unsafe or colliding Git tree path {component:?}"));
        }
        let path = entry.path();
        let rel = path.strip_prefix(root).unwrap().to_str().unwrap();
        let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if meta.is_symlink() {
            let target = fs::read_link(&path).map_err(|e| e.to_string())?;
            let mut depth = rel.split('/').count() - 1;
            let relative = target.components().all(|component| match component {
                Component::Normal(_) => {
                    depth += 1;
                    true
                }
                Component::CurDir => true,
                Component::ParentDir if depth != 0 => {
                    depth -= 1;
                    true
                }
                _ => false,
            });
            if !relative || !fs::canonicalize(&path).is_ok_and(|target| target.starts_with(root)) {
                return Err(format!(
                    "Git symlink {rel:?} escapes the package root or has no target"
                ));
            }
        } else if !meta.is_dir() && !meta.is_file() {
            return Err(format!("unsupported Git tree entry {rel:?}"));
        }
        f(&path, rel, &meta)?;
        if meta.is_dir() {
            visit(root, &path, f)?;
        }
    }
    Ok(())
}

/// Verify a locked snapshot or fetch it into temporary storage.
pub fn locked_snapshot(
    cache: &Path,
    package: &super::lock::Locked,
    offline: bool,
) -> Result<Snapshot, String> {
    let lock = package.git.as_ref().expect("Git package");
    let context = |e: String| format!("{} ({}): {e}", package.name, package.url);
    if let Some(path) = lookup(cache, &package.sha256).map_err(context)? {
        super::submodules::check_cached(&path, package)?;
        return Ok(Snapshot {
            path,
            hash: package.sha256.clone(),
            stage: None,
        });
    }
    if offline {
        return Err(context(
            "Git tree missing from cache in offline mode".into(),
        ));
    }
    let repo = Repository::fetch(&lock.source).map_err(|e| {
        context(format!(
            "cannot restore locked Git commit {}: {e}",
            lock.commit
        ))
    })?;
    if repo.commit != lock.commit {
        return Err(context(format!(
            "Git ref {} moved or history was rewritten (locked {}, now {}); use chun update {} to accept the change",
            repo.reference, lock.commit, repo.commit, package.name
        )));
    }
    Snapshot::fetch(&repo, Some(&package.name), Some(&package.sha256))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_legacy_cached_gitlink_offline() {
        use crate::pkg::lock::{Locked, LockedGit};
        use crate::pkg::source::{GitSource, Selector};
        let temp = TempDir::create(&std::env::temp_dir()).unwrap();
        let cache = temp.path();
        let tree = directory(cache).join("legacy");
        fs::create_dir_all(tree.join("src/assets")).unwrap();
        fs::write(tree.join("src/example.sls"), "library").unwrap();
        let sha256 = hash_tree(&tree).unwrap();
        fs::rename(&tree, directory(cache).join(&sha256)).unwrap();
        let url = "file:///unavailable".to_owned();
        let package = Locked {
            name: "example".into(),
            version: "1.0.0".into(),
            url: url.clone(),
            sha256,
            deps: vec![],
            git: Some(LockedGit {
                source: GitSource {
                    url,
                    selector: Selector::Default,
                    subdir: None,
                    verify: None,
                },
                commit: "a".repeat(40),
            }),
        };
        let Err(error) = locked_snapshot(cache, &package, true) else {
            panic!("legacy gitlink was accepted");
        };
        for detail in [
            "chun does not support Git submodules",
            "src/assets",
            &package.url,
            &"a".repeat(40),
        ] {
            assert!(error.contains(detail), "{error}");
        }
    }

    #[test]
    fn verifies_cache_content_and_rejects_escaping_links() {
        let temp = TempDir::create(&std::env::temp_dir()).unwrap();
        let root = temp.path();
        let tree = directory(root).join("stage");
        fs::create_dir_all(&tree).unwrap();
        fs::write(tree.join("file"), "library").unwrap();
        symlink("file", tree.join("link")).unwrap();
        let hash = hash_tree(&tree).unwrap();
        let cached = directory(root).join(&hash);
        fs::rename(&tree, &cached).unwrap();
        assert_eq!(lookup(root, &hash).unwrap(), Some(cached.clone()));
        fs::write(cached.join("file"), "tampered").unwrap();
        assert!(
            lookup(root, &hash)
                .unwrap_err()
                .contains("failed verification")
        );
        symlink("../outside", cached.join("escape")).unwrap();
        assert!(
            lookup(root, &hash)
                .unwrap_err()
                .contains("escapes the package root")
        );
    }
}

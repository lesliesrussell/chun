//! Resolve Git selectors against a fresh bare clone. A bare clone never
//! checks out source files or applies repository-controlled filters.

use super::source::{GitSource, Selector, is_commit};
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn create(parent: &Path) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(".git-stage-{}-{id}", std::process::id()));
            let mut builder = fs::DirBuilder::new();
            match builder.mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("cannot create {}: {e}", path.display())),
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub struct Repository {
    stage: TempDir,
    pub source: GitSource,
    pub commit: String,
    pub reference: String,
}

impl Repository {
    pub fn fetch(source: &GitSource) -> Result<Self, String> {
        source.validate()?;
        let stage = TempDir::create(&std::env::temp_dir())?;
        git(
            stage.path(),
            &[
                "clone",
                "--bare",
                "--no-local",
                "--template=",
                "--",
                &source.url,
                "repo",
            ],
        )
        .map_err(|e| format!("cannot fetch {}: {e}", source.url))?;
        let path = stage.path().join("repo");
        let mut source = source.clone();
        if let Selector::Named(name) = &source.selector {
            let tag = format!("refs/tags/{name}");
            let branch = format!("refs/heads/{name}");
            source.selector = match (has_ref(&path, &tag), has_ref(&path, &branch)) {
                (true, false) => Selector::Tag(name.clone()),
                (false, true) => Selector::Branch(name.clone()),
                (true, true) => {
                    return Err(format!(
                        "{}: {name:?} names both a tag and branch; specify tag or branch in chun.toml",
                        source.url
                    ));
                }
                (false, false) => {
                    return Err(format!("{}: no tag or branch named {name:?}", source.url));
                }
            };
        }
        let reference = match &source.selector {
            Selector::Default => "HEAD".into(),
            Selector::Tag(name) => format!("refs/tags/{name}"),
            Selector::Branch(name) => format!("refs/heads/{name}"),
            Selector::Rev(rev) => {
                if git(&path, &["cat-file", "-e", rev]).is_err() {
                    git(
                        &path,
                        &[
                            "fetch",
                            "--no-tags",
                            "--no-recurse-submodules",
                            "--",
                            &source.url,
                            rev,
                        ],
                    )
                    .map_err(|e| format!("{}: cannot fetch revision {rev}: {e}", source.url))?;
                }
                rev.clone()
            }
            Selector::Named(_) => unreachable!(),
        };
        let commit = git(
            &path,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{reference}^{{commit}}"),
            ],
        )
        .map_err(|e| format!("{}: cannot resolve {reference}: {e}", source.url))?;
        let commit = String::from_utf8_lossy(&commit).trim().to_owned();
        if !is_commit(&commit) {
            return Err(format!(
                "{}: Git returned an invalid commit hash",
                source.url
            ));
        }
        if matches!(&source.selector, Selector::Rev(rev) if !rev.eq_ignore_ascii_case(&commit)) {
            return Err(format!(
                "{}: {reference} must identify a commit directly",
                source.url
            ));
        }
        Ok(Self {
            stage,
            source,
            commit,
            reference,
        })
    }

    pub fn verify_signature(&self) -> Result<(), String> {
        let Some(expected) = &self.source.verify else {
            return Ok(());
        };
        let repo = self.path();
        let mut objects = vec![("verify-commit", self.commit.as_str())];
        if matches!(self.source.selector, Selector::Tag(_)) {
            objects.insert(0, ("verify-tag", self.reference.as_str()));
        }
        let mut errors = Vec::new();
        for (verify, obj) in objects {
            let output = git_output(
                &repo,
                &["-c", "gpg.minTrustLevel=undefined", verify, "--raw", obj],
            )?;
            let diagnostics = String::from_utf8_lossy(&output.stderr);
            if output.status.success() && signature_matches(&diagnostics, expected) {
                return Ok(());
            }
            errors.push(diagnostics.trim().to_owned());
        }
        Err(format!(
            "{}: {} requires a valid Git signature by {expected}\n{}",
            self.source.url,
            self.reference,
            errors.join("\n")
        ))
    }

    pub fn path(&self) -> PathBuf {
        self.stage.path().join("repo")
    }
}

fn signature_matches(diagnostics: &str, expected: &str) -> bool {
    diagnostics.lines().any(|line| {
        if expected.starts_with("SHA256:") {
            return line.starts_with("Good \"git\" signature ")
                && line.split_ascii_whitespace().last() == Some(expected);
        }
        let Some(status) = line.strip_prefix("[GNUPG:] VALIDSIG ") else {
            return false;
        };
        let fields: Vec<_> = status.split_ascii_whitespace().collect();
        [fields.first(), fields.get(9)]
            .into_iter()
            .flatten()
            .any(|fingerprint| fingerprint.eq_ignore_ascii_case(expected))
    })
}

fn has_ref(path: &Path, reference: &str) -> bool {
    git(path, &["show-ref", "--verify", "--quiet", reference]).is_ok()
}

pub fn git(path: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = git_output(path, args)?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

pub fn git_output(path: &Path, args: &[&str]) -> Result<Output, String> {
    let mut command = Command::new("git");
    command
        .current_dir(path)
        .env("GIT_ALLOW_PROTOCOL", "https:http:ssh:file:git")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("LC_ALL", "C")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "fetch.fsckObjects=true",
            "-c",
            "submodule.recurse=false",
            "-c",
            "fetch.recurseSubmodules=false",
            // The package check handles this inert metadata, even when Git
            // would refuse to use it for submodule operations.
            "-c",
            "fetch.fsck.gitmodulesName=ignore",
            "-c",
            "fetch.fsck.gitmodulesUrl=ignore",
            "-c",
            "fetch.fsck.gitmodulesPath=ignore",
            "-c",
            "fetch.fsck.gitmodulesParse=ignore",
            "-c",
            "fetch.fsck.gitmodulesLarge=ignore",
            "-c",
            "fetch.fsck.gitmodulesSymlink=ignore",
            "-c",
            "fetch.fsck.gitmodulesUpdate=ignore",
        ])
        .args(args)
        .stdin(Stdio::null());
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_QUARANTINE_PATH",
        "GIT_NAMESPACE",
    ] {
        command.env_remove(key);
    }
    command.output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "system Git is required for Git dependencies; install git and put it on PATH".into()
        } else {
            format!("cannot run git: {e}")
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_tag_branch_revision_and_default() {
        let temp = TempDir::create(&std::env::temp_dir()).unwrap();
        let root = temp.path();
        git(root, &["init", "--initial-branch=main"]).unwrap();
        git(
            root,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.org",
                "commit",
                "--allow-empty",
                "--no-gpg-sign",
                "-m",
                "first",
            ],
        )
        .unwrap();
        let head = git(root, &["rev-parse", "HEAD"]).unwrap();
        let head = String::from_utf8_lossy(&head).trim().to_owned();
        git(root, &["tag", "v1"]).unwrap();
        git(root, &["clone", "--bare", ".", "fixture.git"]).unwrap();
        for selector in [
            Selector::Named("v1".into()),
            Selector::Branch("main".into()),
            Selector::Rev(head.clone()),
            Selector::Default,
        ] {
            let source = GitSource {
                url: format!("file://{}/fixture.git", root.display()),
                selector,
                subdir: None,
                verify: None,
            };
            let repo = Repository::fetch(&source).unwrap();
            assert_eq!(repo.commit, head);
            assert_eq!(
                git(
                    &repo.path(),
                    &["rev-parse", &format!("{}^{{commit}}", repo.reference)]
                )
                .unwrap(),
                format!("{head}\n").as_bytes()
            );
        }
    }
}

//! Dependency source syntax shared by the project manifest and the CLI.

use std::path::{Component, Path};
use toml_edit::{InlineTable, Item};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selector {
    Default,
    Tag(String),
    Branch(String),
    Rev(String),
    Named(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitSource {
    pub url: String,
    pub selector: Selector,
    pub subdir: Option<String>,
    pub verify: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Dependency {
    Akku(String),
    Git(GitSource),
}

impl Dependency {
    pub fn parse(item: &Item) -> Result<Self, String> {
        if let Some(range) = item.as_str() {
            return Ok(Self::Akku(range.into()));
        }
        let table = item
            .as_table_like()
            .ok_or("expected a version range or Git dependency table")?;
        let mut url = None;
        let mut selector = Selector::Default;
        let mut subdir = None;
        let mut verify = None;
        for (key, value) in table.iter() {
            let value = value
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("{key} must be a non-empty string"))?;
            match key {
                "git" => url = Some(value.to_owned()),
                "subdir" => subdir = Some(value.to_owned()),
                "verify" => verify = Some(value.to_owned()),
                "tag" | "branch" | "rev" => {
                    if selector != Selector::Default {
                        return Err("choose only one of tag, branch and rev".into());
                    }
                    selector = match key {
                        "tag" => Selector::Tag(value.into()),
                        "branch" => Selector::Branch(value.into()),
                        _ => Selector::Rev(value.into()),
                    };
                }
                _ => return Err(format!("unknown Git dependency key {key:?}")),
            }
        }
        let source = GitSource {
            url: url.ok_or("Git dependency needs a git URL")?,
            selector,
            subdir,
            verify,
        };
        source.validate()?;
        Ok(Self::Git(source))
    }
}

impl GitSource {
    pub fn cli(spec: &str) -> Result<Option<Self>, String> {
        let (body, github) = match spec.strip_prefix("gh:") {
            Some(body) => (body, true),
            None => match spec.strip_prefix("git:") {
                Some(body) => (body, false),
                None => return Ok(None),
            },
        };
        // The @ in an SSH username or authority belongs to the URL.
        let ref_offset = if github {
            Some(0)
        } else {
            body.split_once("://")
                .and_then(|(scheme, rest)| rest.find('/').map(|i| scheme.len() + 3 + i))
        };
        let separator = ref_offset.and_then(|start| body[start..].find('@').map(|i| start + i));
        let (url, selector) = match separator {
            Some(i) => {
                let (url, reference) = (&body[..i], &body[i + 1..]);
                let selector = if is_commit(reference) {
                    Selector::Rev(reference.into())
                } else {
                    Selector::Named(reference.into())
                };
                (url, selector)
            }
            _ => (body, Selector::Default),
        };
        let url = if github {
            let component = |part: &str| {
                !matches!(part, "" | "." | "..")
                    && part
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
            };
            if !url
                .split_once('/')
                .is_some_and(|(owner, repo)| component(owner) && component(repo))
            {
                return Err("expected gh:<owner>/<repo>[@ref]".into());
            }
            format!("https://github.com/{url}")
        } else {
            url.into()
        };
        let source = Self {
            url,
            selector,
            subdir: None,
            verify: None,
        };
        source.validate()?;
        Ok(Some(source))
    }

    pub fn validate(&self) -> Result<(), String> {
        let (scheme, rest) = self.url.split_once("://").ok_or("expected a Git URL")?;
        if !matches!(scheme, "https" | "http" | "ssh" | "file" | "git")
            || rest.is_empty()
            || (scheme == "file" && !rest.starts_with('/'))
            || self.url.chars().any(char::is_control)
        {
            return Err(format!("invalid Git URL {:?}", self.url));
        }
        match &self.selector {
            Selector::Rev(rev) if !is_commit(rev) => {
                return Err("rev must be a full hexadecimal Git commit hash".into());
            }
            Selector::Tag(name) | Selector::Branch(name) | Selector::Named(name)
                if !valid_ref(name) =>
            {
                return Err(format!("invalid Git ref {name:?}"));
            }
            _ => {}
        }
        if let Some(dir) = &self.subdir
            && (dir.contains('\\')
                || dir.split('/').any(|part| {
                    matches!(part, "" | "." | "..") || part.eq_ignore_ascii_case(".git")
                })
                || !Path::new(dir)
                    .components()
                    .all(|part| matches!(part, Component::Normal(_))))
        {
            return Err("subdir must be a relative path inside the repository".into());
        }
        if let Some(fingerprint) = &self.verify {
            let ssh = fingerprint.strip_prefix("SHA256:").is_some_and(|s| {
                s.len() == 43
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"+/".contains(&c))
            });
            if !ssh && !is_commit(fingerprint) {
                return Err("verify must be a full OpenPGP or SHA256: SSH fingerprint".into());
            }
        }
        Ok(())
    }

    pub fn manifest_item(&self) -> Item {
        let mut table = InlineTable::new();
        table.insert("git", self.url.clone().into());
        match &self.selector {
            Selector::Default => {}
            Selector::Tag(r) => {
                table.insert("tag", r.clone().into());
            }
            Selector::Branch(r) => {
                table.insert("branch", r.clone().into());
            }
            Selector::Rev(r) => {
                table.insert("rev", r.clone().into());
            }
            Selector::Named(_) => unreachable!("CLI ref must be resolved before saving"),
        }
        for (key, field) in [("subdir", &self.subdir), ("verify", &self.verify)] {
            if let Some(value) = field {
                table.insert(key, value.clone().into());
            }
        }
        Item::Value(table.into())
    }
}

pub fn is_commit(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|c| c.is_ascii_hexdigit())
}

fn valid_ref(name: &str) -> bool {
    !name.starts_with('-')
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && !name
            .chars()
            .any(|c| c.is_control() || " ~^:?*[\\".contains(c))
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_urls_preserve_ssh_user_and_expand_github() {
        let ssh = GitSource::cli("git:ssh://git@example.org/org/repo@main")
            .unwrap()
            .unwrap();
        assert_eq!(ssh.url, "ssh://git@example.org/org/repo");
        assert_eq!(ssh.selector, Selector::Named("main".into()));
        let gh = GitSource::cli("gh:org/repo@v1").unwrap().unwrap();
        assert_eq!(gh.url, "https://github.com/org/repo");
        assert_eq!(gh.selector, Selector::Named("v1".into()));
        assert_eq!(
            GitSource::cli("git:file:///tmp/repo")
                .unwrap()
                .unwrap()
                .selector,
            Selector::Default
        );
        assert_eq!(
            GitSource::cli("git:ssh://git@example.org/org/repo@team/one@next")
                .unwrap()
                .unwrap()
                .selector,
            Selector::Named("team/one@next".into())
        );
        assert!(GitSource::cli("git:ext::anything").is_err());
        assert!(GitSource::cli("gh:org/repo@").is_err());
    }

    #[test]
    fn manifest_round_trip_and_validation() {
        let doc: toml_edit::DocumentMut =
            r#"a = { git = "file:///tmp/pkg", branch = "main", subdir = "libs/a", verify = "1234567890123456789012345678901234567890" }"#.parse().unwrap();
        let Dependency::Git(source) = Dependency::parse(&doc["a"]).unwrap() else {
            panic!()
        };
        let Dependency::Git(result) = Dependency::parse(&source.manifest_item()).unwrap() else {
            panic!()
        };
        assert_eq!(result, source);
        for extra in [
            r#"tag = "v1", branch = "main""#,
            r#"subdir = "../outside""#,
            r#"rev = "HEAD""#,
        ] {
            let doc: toml_edit::DocumentMut =
                format!(r#"a = {{ git = "file:///tmp/pkg", {extra} }}"#)
                    .parse()
                    .unwrap();
            assert!(Dependency::parse(&doc["a"]).is_err());
        }
    }
}

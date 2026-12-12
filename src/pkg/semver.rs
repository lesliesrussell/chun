// chun-q6d
//! Semantic versions and npm-style ranges, the forms used by the Akku index:
//! `^1.2.3`, `~1.2.3`, `>=a <b`, `a || b`, `=1.2.3`, `1.2.3`, `*`.
//! Prerelease rule (npm): a prerelease version only satisfies a comparator
//! set that names a prerelease on the same major.minor.patch.

use std::cmp::Ordering;
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<Ident>,
    raw: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ident {
    Num(u64),
    Alpha(String),
}

impl Ord for Ident {
    fn cmp(&self, o: &Self) -> Ordering {
        match (self, o) {
            (Ident::Num(a), Ident::Num(b)) => a.cmp(b),
            (Ident::Num(_), Ident::Alpha(_)) => Ordering::Less,
            (Ident::Alpha(_), Ident::Num(_)) => Ordering::Greater,
            (Ident::Alpha(a), Ident::Alpha(b)) => a.cmp(b),
        }
    }
}
impl PartialOrd for Ident {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Version {
    pub fn parse(s: &str) -> Result<Version, String> {
        let bad =
            || format!("`{s}` is not a semantic version (want MAJOR.MINOR.PATCH[-PRERELEASE])");
        // chun-icx: strict charset. Versions end up in file names, so nothing
        // outside semver's [0-9A-Za-z.-] (plus one `+`) is ever accepted.
        let (core_pre, build) = match s.split_once('+') {
            Some((c, b)) => (c, Some(b)),
            None => (s, None),
        };
        if let Some(b) = build
            && b.split('.')
                .any(|i| i.is_empty() || !i.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
        {
            return Err(bad());
        }
        let (core, pre) = match core_pre.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (core_pre, None),
        };
        let nums: Vec<u64> = core
            .split('.')
            .map(|n| n.parse::<u64>().map_err(|_| bad()))
            .collect::<Result<_, _>>()?;
        if nums.len() != 3 {
            return Err(bad());
        }
        let pre = match pre {
            None => vec![],
            Some(p) => p
                .split('.')
                .map(|i| {
                    if i.is_empty() || !i.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
                        Err(bad())
                    } else if i.bytes().all(|b| b.is_ascii_digit()) {
                        i.parse().map(Ident::Num).map_err(|_| bad())
                    } else {
                        Ok(Ident::Alpha(i.to_string()))
                    }
                })
                .collect::<Result<_, _>>()?,
        };
        Ok(Version {
            major: nums[0],
            minor: nums[1],
            patch: nums[2],
            pre,
            raw: s.to_string(),
        })
    }

    fn triple(&self) -> (u64, u64, u64) {
        (self.major, self.minor, self.patch)
    }

    fn with(major: u64, minor: u64, patch: u64, pre0: bool) -> Version {
        // `X.Y.Z-0` is the lowest version of X.Y.Z, used as an exclusive bound.
        let pre = if pre0 { vec![Ident::Num(0)] } else { vec![] };
        let raw = format!("{major}.{minor}.{patch}{}", if pre0 { "-0" } else { "" });
        Version {
            major,
            minor,
            patch,
            pre,
            raw,
        }
    }
}

impl Ord for Version {
    fn cmp(&self, o: &Self) -> Ordering {
        self.triple()
            .cmp(&o.triple())
            .then_with(|| match (self.pre.is_empty(), o.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.pre.cmp(&o.pre),
            })
    }
}
impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Op {
    Ge,
    Gt,
    Le,
    Lt,
    Eq,
}

#[derive(Clone, Debug)]
struct Comparator {
    op: Op,
    v: Version,
}

impl Comparator {
    fn test(&self, v: &Version) -> bool {
        match self.op {
            Op::Ge => v >= &self.v,
            Op::Gt => v > &self.v,
            Op::Le => v <= &self.v,
            Op::Lt => v < &self.v,
            Op::Eq => v == &self.v,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Range {
    sets: Vec<Vec<Comparator>>, // OR of ANDs; empty set list never occurs
    raw: String,
}

impl Range {
    pub fn parse(s: &str) -> Result<Range, String> {
        let mut sets = Vec::new();
        for alt in s.split("||") {
            let mut set = Vec::new();
            for tok in alt.split_whitespace() {
                set.extend(
                    parse_comparator(tok).map_err(|e| format!("bad version range `{s}`: {e}"))?,
                );
            }
            if alt.trim().is_empty() && s.trim() != "" {
                return Err(format!("bad version range `{s}`: empty alternative"));
            }
            sets.push(set); // an empty set (from "" or "*") matches every release
        }
        Ok(Range {
            sets,
            raw: s.trim().to_string(),
        })
    }

    pub fn matches(&self, v: &Version) -> bool {
        self.sets.iter().any(|set| {
            set.iter().all(|c| c.test(v))
                && (v.pre.is_empty()
                    || set
                        .iter()
                        .any(|c| !c.v.pre.is_empty() && c.v.triple() == v.triple()))
        })
    }
}

impl fmt::Display for Range {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(if self.raw.is_empty() { "*" } else { &self.raw })
    }
}

fn parse_comparator(tok: &str) -> Result<Vec<Comparator>, String> {
    if tok == "*" || tok == "x" {
        return Ok(vec![]);
    }
    let c = |op, v| Comparator { op, v };
    if let Some(r) = tok.strip_prefix('^') {
        let v = Version::parse(r)?;
        let upper = if v.major > 0 {
            Version::with(v.major + 1, 0, 0, true)
        } else if v.minor > 0 {
            Version::with(0, v.minor + 1, 0, true)
        } else {
            Version::with(0, 0, v.patch + 1, true)
        };
        return Ok(vec![c(Op::Ge, v), c(Op::Lt, upper)]);
    }
    if let Some(r) = tok.strip_prefix('~') {
        let v = Version::parse(r)?;
        let upper = Version::with(v.major, v.minor + 1, 0, true);
        return Ok(vec![c(Op::Ge, v), c(Op::Lt, upper)]);
    }
    for (p, op) in [
        (">=", Op::Ge),
        ("<=", Op::Le),
        (">", Op::Gt),
        ("<", Op::Lt),
        ("=", Op::Eq),
    ] {
        if let Some(r) = tok.strip_prefix(p) {
            return Ok(vec![c(op, Version::parse(r)?)]);
        }
    }
    Ok(vec![c(Op::Eq, Version::parse(tok)?)])
}

#[cfg(test)]
mod tests {
    use super::*;
    fn m(r: &str, v: &str) -> bool {
        Range::parse(r)
            .unwrap()
            .matches(&Version::parse(v).unwrap())
    }

    #[test]
    fn ordering() {
        let mut vs: Vec<Version> = [
            "1.0.0",
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-beta",
            "1.0.0-alpha.beta",
            "0.9.9",
            "1.0.0-1",
        ]
        .iter()
        .map(|s| Version::parse(s).unwrap())
        .collect();
        vs.sort();
        let got: Vec<String> = vs.iter().map(|v| v.to_string()).collect();
        assert_eq!(
            got,
            [
                "0.9.9",
                "1.0.0-1",
                "1.0.0-alpha",
                "1.0.0-alpha.1",
                "1.0.0-alpha.beta",
                "1.0.0-beta",
                "1.0.0"
            ]
        );
    }

    #[test]
    fn caret_and_tilde() {
        assert!(m("^1.2.3", "1.9.0") && !m("^1.2.3", "2.0.0") && !m("^1.2.3", "1.2.2"));
        assert!(m("^0.2.3", "0.2.9") && !m("^0.2.3", "0.3.0"));
        assert!(m("~1.2.3", "1.2.9") && !m("~1.2.3", "1.3.0"));
        assert!(!m("^1.0.0", "2.0.0-beta.1"));
    }

    #[test]
    fn prerelease_rule_matches_akku_forms() {
        // The forms that dominate the Akku index.
        assert!(m("^0.0.0-akku", "0.0.0-akku.57.4b84c82"));
        assert!(m("~0.0.0-akku", "0.0.0-akku.209.552c3e9"));
        assert!(m(">=0.0.0-akku.209 <1.0.0", "0.0.0-akku.291.5219353"));
        assert!(!m(">=0.0.0-akku.209 <1.0.0", "0.0.0-akku.57.4b84c82"));
        assert!(m("^1.0.0-beta.3", "1.0.0-beta.7") && m("^1.0.0-beta.3", "1.2.0"));
        assert!(
            !m("^1.0.0", "1.1.0-beta.1"),
            "prerelease of another triple excluded"
        );
    }

    #[test]
    fn or_star_and_exact() {
        assert!(
            m("~1.2.0 || ^2.0.0", "2.5.0")
                && m("~1.2.0 || ^2.0.0", "1.2.4")
                && !m("~1.2.0 || ^2.0.0", "1.3.0")
        );
        assert!(m("*", "3.1.4") && m("1.2.3", "1.2.3") && !m("=1.2.3", "1.2.4"));
        assert!(Range::parse("^1.2").is_err() && Version::parse("1.2").is_err());
    }

    #[test]
    fn rejects_path_like_versions() {
        // chun-icx
        for v in [
            "1.0.0+/../../esc",
            "../../x",
            "1.0.0-a/b",
            "1.0.0+",
            "1.0.0-",
            "1.0.0-a..b",
            "1.0.0 ",
        ] {
            assert!(Version::parse(v).is_err(), "{v} accepted");
        }
        assert!(Version::parse("1.0.0-akku.5+build.7").is_ok());
    }
}

// chun-q6d
//! Deterministic dependency resolution.
//!
//! Highest version satisfying every constraint, except that a version pinned
//! in the existing lockfile is preferred while it still satisfies them.
//! Packages are decided in name order, so the same inputs always give the
//! same result.

// chun-01y
//! The search is a depth-first search with two prunings, so ordinary
//! indexes never make it exponential:
//! - Forward checking: a candidate is rejected at once if one of its
//!   dependencies would be left with no acceptable version, given the
//!   constraints already known on it.
//! - Conflict-directed backjumping: every failure carries the set of
//!   packages whose choices caused it. A failure that does not involve a
//!   package's choice jumps straight past it, instead of retrying all of its
//!   versions.
//!
//! When no solution exists, the first conflict met is reported. A step
//! budget remains as a last guard.

use super::semver::Range;
use super::{Registry, Release};
use std::collections::{BTreeMap, BTreeSet};

// chun-01y
/// A requirement on a package, and who imposed it (`None` = chun.toml).
#[derive(Clone)]
struct Con {
    range: Range,
    by: Option<String>,
}

type Constraints = BTreeMap<String, Vec<Con>>;

const STEP_BUDGET: usize = 200_000;

enum Outcome {
    Solved,
    /// Packages whose choices caused the failure.
    Conflict(BTreeSet<String>),
}

#[cfg(test)]
pub fn resolve(
    roots: &BTreeMap<String, Range>,
    pins: &BTreeMap<String, String>,
    reg: &dyn Registry,
) -> Result<Vec<Release>, String> {
    resolve_held(roots, pins, &BTreeMap::new(), reg)
}

// chun-01y
/// Like `resolve`, but packages in `hold` must keep exactly that version
/// (for `chun update <pkg>`, which moves nothing else).
#[cfg(test)]
pub fn resolve_held(
    roots: &BTreeMap<String, Range>,
    pins: &BTreeMap<String, String>,
    hold: &BTreeMap<String, String>,
    reg: &dyn Registry,
) -> Result<Vec<Release>, String> {
    resolve_requirements(roots, &[], pins, hold, reg)
}

pub fn resolve_requirements(
    roots: &BTreeMap<String, Range>,
    extra: &[(String, Range, String)],
    pins: &BTreeMap<String, String>,
    hold: &BTreeMap<String, String>,
    reg: &dyn Registry,
) -> Result<Vec<Release>, String> {
    let mut s = Search {
        roots,
        extra,
        pins,
        hold,
        reg,
        steps: 0,
        first_err: None,
    };
    let mut chosen = BTreeMap::new();
    match s.solve(&mut chosen)? {
        Outcome::Solved => Ok(chosen.into_values().collect()),
        Outcome::Conflict(_) => Err(s
            .first_err
            .unwrap_or_else(|| "dependency resolution failed".into())),
    }
}

// chun-01y
struct Search<'a> {
    roots: &'a BTreeMap<String, Range>,
    extra: &'a [(String, Range, String)],
    pins: &'a BTreeMap<String, String>,
    hold: &'a BTreeMap<String, String>,
    reg: &'a dyn Registry,
    steps: usize,
    first_err: Option<String>,
}

// chun-01y
impl Search<'_> {
    fn note(&mut self, msg: impl FnOnce() -> String) {
        if self.first_err.is_none() {
            self.first_err = Some(msg());
        }
    }

    /// Releases of `name` allowed by `hold`, best first (pinned, then newest).
    fn releases(&self, name: &str) -> Vec<Release> {
        let mut rs: Vec<Release> = self
            .reg
            .releases(name)
            .into_iter()
            .filter(|r| {
                self.hold
                    .get(name)
                    .is_none_or(|h| r.version.to_string() == *h)
            })
            .cloned()
            .collect();
        rs.sort_by(|a, b| b.version.cmp(&a.version));
        if let Some(pv) = self.pins.get(name)
            && let Some(i) = rs.iter().position(|r| r.version.to_string() == *pv)
        {
            let r = rs.remove(i);
            rs.insert(0, r);
        }
        rs
    }

    fn solve(&mut self, chosen: &mut BTreeMap<String, Release>) -> Result<Outcome, String> {
        self.steps += 1;
        if self.steps > STEP_BUDGET {
            return Err(format!(
                "dependency resolution gave up after {STEP_BUDGET} steps\n  hint: narrow the version ranges in chun.toml"
            ));
        }
        let cons = constraints(self.roots, self.extra, chosen);
        // Next undecided package, in name order (BTreeMap keys are sorted).
        let Some(name) = cons.keys().find(|n| !chosen.contains_key(*n)).cloned() else {
            return Ok(Outcome::Solved);
        };
        let mine = &cons[&name];
        // Whoever required this package is implicated in any failure here.
        let mut conflict: BTreeSet<String> = blame(mine);
        if self.reg.releases(&name).is_empty() {
            self.note(|| not_in_index(&name, mine, self.reg));
            return Ok(Outcome::Conflict(conflict));
        }
        let mut any_fit = false;
        'cand: for r in self.releases(&name) {
            let violated: Vec<Con> = mine
                .iter()
                .filter(|c| !c.range.matches(&r.version))
                .cloned()
                .collect();
            if !violated.is_empty() {
                conflict.extend(blame(&violated));
                continue;
            }
            any_fit = true;
            for (dn, dr) in &r.deps {
                let mut cs = cons.get(dn).cloned().unwrap_or_default();
                cs.push(Con {
                    range: dr.clone(),
                    by: Some(r.name.clone()),
                });
                let ok = match chosen.get(dn) {
                    // A dependency on its own package must accept itself.
                    _ if *dn == name => dr.matches(&r.version),
                    Some(c) => dr.matches(&c.version),
                    // Forward check: some version of dn must remain possible.
                    None => self
                        .releases(dn)
                        .iter()
                        .any(|v| cs.iter().all(|c| c.range.matches(&v.version))),
                };
                if !ok {
                    let culprits = blame(cons.get(dn).map_or(&[][..], |v| v.as_slice()));
                    conflict.extend(culprits);
                    if chosen.contains_key(dn) {
                        conflict.insert(dn.clone());
                    }
                    if self.reg.releases(dn).is_empty() {
                        self.note(|| not_in_index(dn, &cs, self.reg));
                    } else {
                        self.note(|| no_version_msg(dn, &cs, self.hold, self.reg));
                    }
                    continue 'cand;
                }
            }
            chosen.insert(name.clone(), r);
            match self.solve(chosen)? {
                Outcome::Solved => return Ok(Outcome::Solved),
                Outcome::Conflict(c) => {
                    chosen.remove(&name);
                    if !c.contains(&name) {
                        // Our choice played no part: skip our other versions.
                        return Ok(Outcome::Conflict(c));
                    }
                    conflict.extend(c);
                }
            }
        }
        if !any_fit {
            self.note(|| no_version_msg(&name, mine, self.hold, self.reg));
        }
        conflict.remove(&name);
        Ok(Outcome::Conflict(conflict))
    }
}

// chun-01y
/// Packages (not chun.toml) that imposed these constraints.
fn blame(cs: &[Con]) -> BTreeSet<String> {
    cs.iter().filter_map(|c| c.by.clone()).collect()
}

fn constraints(
    roots: &BTreeMap<String, Range>,
    extra: &[(String, Range, String)],
    chosen: &BTreeMap<String, Release>,
) -> Constraints {
    let mut cons: Constraints = BTreeMap::new();
    for (n, r) in roots {
        cons.entry(n.clone()).or_default().push(Con {
            range: r.clone(),
            by: None,
        });
    }
    for (name, range, by) in extra {
        cons.entry(name.clone()).or_default().push(Con {
            range: range.clone(),
            by: Some(by.clone()),
        });
    }
    for (n, rel) in chosen {
        for (dn, dr) in &rel.deps {
            cons.entry(dn.clone()).or_default().push(Con {
                range: dr.clone(),
                by: Some(n.clone()),
            });
        }
    }
    cons
}

fn by_name(c: &Con) -> &str {
    c.by.as_deref().unwrap_or("chun.toml")
}

fn not_in_index(name: &str, cs: &[Con], reg: &dyn Registry) -> String {
    let req: Vec<&str> = cs.iter().map(by_name).collect();
    if let Some(message) = reg.unavailable(name, &req) {
        return message;
    }
    let mut msg = format!(
        "package `{name}` is not in the {} index (required by {})",
        reg.kind(),
        req.join(", ")
    );
    let sug = reg.suggest(name);
    if !sug.is_empty() {
        msg += &format!("\n  hint: did you mean: {}", sug.join(", "));
    }
    msg
}

fn no_version_msg(
    name: &str,
    cs: &[Con],
    hold: &BTreeMap<String, String>,
    reg: &dyn Registry,
) -> String {
    let mut msg = format!("no version of `{name}` satisfies all requirements:");
    for c in cs {
        msg += &format!("\n    {}  (required by {})", c.range, by_name(c));
    }
    // chun-01y
    if let Some(h) = hold.get(name) {
        msg += &format!("\n    ={h}  (locked; `chun update` leaves packages it was not given)");
    }
    let mut vs: Vec<_> = reg
        .releases(name)
        .iter()
        .map(|r| r.version.clone())
        .collect();
    vs.sort();
    let avail: Vec<String> = vs.iter().map(|v| v.to_string()).collect();
    msg += &format!("\n  available: {}", avail.join(", "));
    msg += if hold.contains_key(name) {
        "\n  hint: name it too (`chun update <pkg> ...`), or run `chun update --all` to move everything"
    } else {
        "\n  hint: relax the version range in chun.toml"
    };
    msg
}

// chun-01y
#[cfg(test)]
mod tests {
    use super::*;
    use crate::pkg::semver::Version;

    struct Idx(Vec<Release>);
    impl Registry for Idx {
        fn kind(&self) -> &str {
            "test"
        }
        fn source(&self) -> &str {
            ""
        }
        fn snapshot(&self) -> &str {
            ""
        }
        fn releases(&self, n: &str) -> Vec<&Release> {
            self.0.iter().filter(|r| r.name == n).collect()
        }
        fn suggest(&self, _: &str) -> Vec<String> {
            vec![]
        }
    }
    fn rel(n: &str, v: &str, deps: &[(&str, &str)]) -> Release {
        Release {
            name: n.into(),
            version: Version::parse(v).unwrap(),
            url: String::new(),
            sha256: String::new(),
            deps: deps
                .iter()
                .map(|(d, r)| (d.to_string(), Range::parse(r).unwrap()))
                .collect(),
        }
    }
    fn roots(rs: &[(&str, &str)]) -> BTreeMap<String, Range> {
        rs.iter()
            .map(|(n, r)| (n.to_string(), Range::parse(r).unwrap()))
            .collect()
    }
    fn got(rs: &[Release]) -> Vec<String> {
        rs.iter()
            .map(|r| format!("{}@{}", r.name, r.version))
            .collect()
    }
    /// Six packages with ten versions each, between `a` and `z`.
    fn filler(idx: &mut Vec<Release>, rs: &mut Vec<(&str, &str)>) {
        for n in ["b", "c", "d", "e", "f", "g"] {
            for v in 0..10 {
                idx.push(rel(n, &format!("1.{v}.0"), &[]));
            }
            rs.push((n, ">=1.0.0"));
        }
    }

    #[test]
    fn solvable_graph_with_many_versions_is_fast() {
        let mut idx = vec![
            rel("a", "1.0.0", &[]),
            rel("a", "2.0.0", &[("z", "^2.0.0")]),
            rel("z", "1.0.0", &[]),
            rel("z", "2.0.0", &[]),
        ];
        let mut rs = vec![("a", ">=1.0.0"), ("z", "^1.0.0")];
        filler(&mut idx, &mut rs);
        let out = resolve(&roots(&rs), &BTreeMap::new(), &Idx(idx)).unwrap();
        let g = got(&out);
        assert!(
            g.contains(&"a@1.0.0".into()) && g.contains(&"z@1.0.0".into()),
            "{g:?}"
        );
    }

    #[test]
    fn conflict_far_from_its_cause_backjumps() {
        // a@2 needs q ^2; every h needs q ^1; b..g sit in between.
        let mut idx = vec![
            rel("a", "1.0.0", &[]),
            rel("a", "2.0.0", &[("q", "^2.0.0")]),
            rel("q", "1.0.0", &[]),
            rel("q", "2.0.0", &[]),
        ];
        for v in 0..10 {
            idx.push(rel("h", &format!("1.{v}.0"), &[("q", "^1.0.0")]));
        }
        let mut rs = vec![("a", ">=1.0.0"), ("h", ">=1.0.0")];
        filler(&mut idx, &mut rs);
        let mut s = Search {
            roots: &roots(&rs),
            extra: &[],
            pins: &BTreeMap::new(),
            hold: &BTreeMap::new(),
            reg: &Idx(idx),
            steps: 0,
            first_err: None,
        };
        let mut chosen = BTreeMap::new();
        assert!(matches!(s.solve(&mut chosen).unwrap(), Outcome::Solved));
        assert_eq!(chosen["a"].version.to_string(), "1.0.0");
        assert!(s.steps < 100, "took {} steps", s.steps);
    }

    #[test]
    fn unsolvable_graph_reports_the_conflict_quickly() {
        let mut idx = vec![rel("z", "1.0.0", &[]), rel("z", "2.0.0", &[])];
        for n in ["b", "c", "d", "e", "f"] {
            for v in 0..12 {
                idx.push(rel(n, &format!("1.{v}.0"), &[("z", "^1.0.0")]));
            }
        }
        let rs = [
            ("z", "^2.0.0"),
            ("b", ">=1.0.0"),
            ("c", ">=1.0.0"),
            ("d", ">=1.0.0"),
            ("e", ">=1.0.0"),
            ("f", ">=1.0.0"),
        ];
        let e = resolve(&roots(&rs), &BTreeMap::new(), &Idx(idx)).unwrap_err();
        assert!(e.contains("no version of `z` satisfies"), "{e}");
    }

    #[test]
    fn a_release_must_satisfy_its_own_self_dependency() {
        let idx = Idx(vec![
            rel("a", "2.0.0", &[]),
            rel("a", "3.0.0", &[("a", "^2.0.0")]),
        ]);
        let out = resolve(&roots(&[("a", "*")]), &BTreeMap::new(), &idx).unwrap();
        assert_eq!(got(&out), vec!["a@2.0.0".to_string()]);
    }

    #[test]
    fn held_packages_do_not_move_whatever_their_names() {
        // Same shape under two namings: the held package never moves.
        for (x, u) in [("b", "z"), ("y", "a")] {
            let idx = Idx(vec![
                rel(x, "1.0.0", &[]),
                rel(x, "2.0.0", &[]),
                rel(u, "1.0.0", &[]),
                rel(u, "2.0.0", &[(x, "^2.0.0")]),
            ]);
            let rs = roots(&[(x, ">=1.0.0"), (u, ">=1.0.0")]);
            let hold = BTreeMap::from([(x.to_string(), "1.0.0".to_string())]);
            let out = resolve_held(&rs, &BTreeMap::new(), &hold, &idx).unwrap();
            let g = got(&out);
            assert!(
                g.contains(&format!("{x}@1.0.0")) && g.contains(&format!("{u}@1.0.0")),
                "{g:?}"
            );
        }
    }
}

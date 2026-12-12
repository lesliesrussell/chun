// chun-q6d
//! Deterministic dependency resolution.
//!
//! Highest version satisfying every constraint, except that a version pinned
//! in the existing lockfile is kept while it still satisfies them. Packages
//! are visited in name order, so the same inputs always give the same result.
//!
//! chun-kgg: full backtracking. Packages are decided one at a time, in name
//! order; candidates are tried pinned version first, then newest first. A
//! choice must satisfy every constraint already known on it, and every
//! dependency it declares must accept what is already chosen. When a package
//! has no acceptable version, the search backs up and tries the previous
//! package's next candidate. The first conflict met is reported if no
//! solution exists. A step budget keeps pathological indexes bounded.

use super::semver::Range;
use super::{Registry, Release};
use std::collections::BTreeMap;

type Constraints = BTreeMap<String, Vec<(Range, String)>>;

const STEP_BUDGET: usize = 200_000;

pub fn resolve(
    roots: &BTreeMap<String, Range>,
    pins: &BTreeMap<String, String>,
    reg: &dyn Registry,
) -> Result<Vec<Release>, String> {
    let mut s = Search {
        roots,
        pins,
        reg,
        steps: 0,
        first_err: None,
    };
    let mut chosen = BTreeMap::new();
    match s.solve(&mut chosen) {
        Ok(true) => Ok(chosen.into_values().collect()),
        Ok(false) => Err(s
            .first_err
            .unwrap_or_else(|| "dependency resolution failed".into())),
        Err(e) => Err(e),
    }
}

struct Search<'a> {
    roots: &'a BTreeMap<String, Range>,
    pins: &'a BTreeMap<String, String>,
    reg: &'a dyn Registry,
    steps: usize,
    first_err: Option<String>,
}

impl Search<'_> {
    /// Extends `chosen` to a full solution (true), or leaves it unchanged
    /// (false). Err only when the step budget runs out.
    fn solve(&mut self, chosen: &mut BTreeMap<String, Release>) -> Result<bool, String> {
        self.steps += 1;
        if self.steps > STEP_BUDGET {
            return Err(format!(
                "dependency resolution gave up after {STEP_BUDGET} steps\n  hint: narrow the version ranges in chun.toml"
            ));
        }
        let cons = constraints(self.roots, chosen);
        // Next undecided package, in name order (BTreeMap keys are sorted).
        let Some(name) = cons.keys().find(|n| !chosen.contains_key(*n)).cloned() else {
            return Ok(true);
        };
        let cands = match candidates(&name, &cons[&name], self.pins, self.reg) {
            Ok(c) => c,
            Err(e) => {
                self.first_err.get_or_insert(e);
                return Ok(false);
            }
        };
        for r in cands {
            // Its dependencies must accept what is already chosen.
            if let Some((dn, dr)) = r
                .deps
                .iter()
                .find(|(dn, dr)| chosen.get(dn).is_some_and(|c| !dr.matches(&c.version)))
            {
                if self.first_err.is_none() {
                    let mut cs = cons.get(dn).cloned().unwrap_or_default();
                    cs.push((dr.clone(), r.name.clone()));
                    self.first_err = Some(no_version_msg(dn, &cs, self.reg));
                }
                continue;
            }
            chosen.insert(name.clone(), r);
            if self.solve(chosen)? {
                return Ok(true);
            }
            chosen.remove(&name);
        }
        Ok(false)
    }
}

fn constraints(roots: &BTreeMap<String, Range>, chosen: &BTreeMap<String, Release>) -> Constraints {
    let mut cons: Constraints = BTreeMap::new();
    for (n, r) in roots {
        cons.entry(n.clone())
            .or_default()
            .push((r.clone(), "chun.toml".into()));
    }
    for (n, rel) in chosen {
        for (dn, dr) in &rel.deps {
            cons.entry(dn.clone())
                .or_default()
                .push((dr.clone(), n.clone()));
        }
    }
    cons
}

/// Acceptable versions of `name`, best first (pinned, then newest).
fn candidates(
    name: &str,
    cs: &[(Range, String)],
    pins: &BTreeMap<String, String>,
    reg: &dyn Registry,
) -> Result<Vec<Release>, String> {
    let all = reg.releases(name);
    if all.is_empty() {
        let req: Vec<&str> = cs.iter().map(|(_, by)| by.as_str()).collect();
        let mut msg = format!(
            "package `{name}` is not in the {} index (required by {})",
            reg.kind(),
            req.join(", ")
        );
        let sug = reg.suggest(name);
        if !sug.is_empty() {
            msg += &format!("\n  hint: did you mean: {}", sug.join(", "));
        }
        return Err(msg);
    }
    let mut ok: Vec<Release> = all
        .iter()
        .filter(|r| cs.iter().all(|(rg, _)| rg.matches(&r.version)))
        .map(|r| (*r).clone())
        .collect();
    if ok.is_empty() {
        return Err(no_version_msg(name, cs, reg));
    }
    ok.sort_by(|a, b| b.version.cmp(&a.version));
    if let Some(pv) = pins.get(name)
        && let Some(i) = ok.iter().position(|r| r.version.to_string() == *pv)
    {
        let r = ok.remove(i);
        ok.insert(0, r);
    }
    Ok(ok)
}

fn no_version_msg(name: &str, cs: &[(Range, String)], reg: &dyn Registry) -> String {
    let mut msg = format!("no version of `{name}` satisfies all requirements:");
    for (rg, by) in cs {
        msg += &format!("\n    {rg}  (required by {by})");
    }
    let mut vs: Vec<_> = reg
        .releases(name)
        .iter()
        .map(|r| r.version.clone())
        .collect();
    vs.sort();
    let avail: Vec<String> = vs.iter().map(|v| v.to_string()).collect();
    msg += &format!("\n  available: {}", avail.join(", "));
    msg += "\n  hint: relax the version range in chun.toml";
    msg
}

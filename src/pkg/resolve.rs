// chun-q6d
//! Deterministic dependency resolution.
//!
//! Highest version satisfying every constraint, except that a version pinned
//! in the existing lockfile is kept while it still satisfies them. Packages
//! are visited in name order, so the same inputs always give the same result.
//!
//! chun-icx: constraints are recomputed every step from the roots plus the
//! choices still reachable from them, so replacing a choice also retracts
//! everything it pulled in. A conflict is only reported when no pending
//! package can make progress. There is still no general backtracking.

use super::semver::Range;
use super::{Registry, Release};
use std::collections::{BTreeMap, BTreeSet};

type Constraints = BTreeMap<String, Vec<(Range, String)>>;

pub fn resolve(
    roots: &BTreeMap<String, Range>,
    pins: &BTreeMap<String, String>,
    reg: &dyn Registry,
) -> Result<Vec<Release>, String> {
    let mut chosen: BTreeMap<String, Release> = BTreeMap::new();
    for _ in 0..10_000 {
        let reach = reachable(roots, &chosen);
        chosen.retain(|n, _| reach.contains(n));
        let cons = constraints(roots, &chosen);
        let pending: Vec<&String> = cons
            .iter()
            .filter(|(n, cs)| {
                chosen
                    .get(*n)
                    .is_none_or(|r| !cs.iter().all(|(rg, _)| rg.matches(&r.version)))
            })
            .map(|(n, _)| n)
            .collect();
        if pending.is_empty() {
            return Ok(chosen.into_values().collect());
        }
        let mut first_err = None;
        let mut progressed = false;
        for name in pending {
            match pick(name, &cons[name], pins, reg) {
                Ok(r) => {
                    chosen.insert(name.clone(), r);
                    progressed = true;
                    break;
                }
                Err(e) => {
                    first_err.get_or_insert(e);
                }
            }
        }
        if !progressed {
            return Err(first_err.expect("pending is non-empty"));
        }
    }
    Err("dependency resolution did not converge (cyclic version constraints?)".into())
}

fn reachable(
    roots: &BTreeMap<String, Range>,
    chosen: &BTreeMap<String, Release>,
) -> BTreeSet<String> {
    let mut keep = BTreeSet::new();
    let mut stack: Vec<String> = roots.keys().cloned().collect();
    while let Some(n) = stack.pop() {
        if keep.insert(n.clone())
            && let Some(r) = chosen.get(&n)
        {
            stack.extend(r.deps.iter().map(|(d, _)| d.clone()));
        }
    }
    keep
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

fn pick(
    name: &str,
    cs: &[(Range, String)],
    pins: &BTreeMap<String, String>,
    reg: &dyn Registry,
) -> Result<Release, String> {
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
    let mut ok: Vec<&Release> = all
        .iter()
        .copied()
        .filter(|r| cs.iter().all(|(rg, _)| rg.matches(&r.version)))
        .collect();
    ok.sort_by(|a, b| b.version.cmp(&a.version));
    let pinned = pins
        .get(name)
        .and_then(|pv| ok.iter().find(|r| r.version.to_string() == *pv));
    if let Some(r) = pinned.or(ok.first()) {
        return Ok((*r).clone());
    }
    let mut msg = format!("no version of `{name}` satisfies all requirements:");
    for (rg, by) in cs {
        msg += &format!("\n    {rg}  (required by {by})");
    }
    let mut vs: Vec<_> = all.iter().map(|r| r.version.clone()).collect();
    vs.sort();
    let avail: Vec<String> = vs.iter().map(|v| v.to_string()).collect();
    msg += &format!("\n  available: {}", avail.join(", "));
    msg += "\n  hint: relax the version range in chun.toml";
    Err(msg)
}

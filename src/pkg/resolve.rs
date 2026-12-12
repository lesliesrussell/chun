// chun-q6d
//! Deterministic dependency resolution.
//!
//! Highest version satisfying every constraint, except that a version pinned
//! in the existing lockfile is kept while it still satisfies them. Packages
//! are visited in name order, so the same inputs always give the same result.
//! There is no backtracking: an unsatisfiable set is reported, not worked around.

use super::semver::Range;
use super::{Registry, Release};
use std::collections::{BTreeMap, BTreeSet};

pub fn resolve(
    roots: &BTreeMap<String, Range>,
    pins: &BTreeMap<String, String>,
    reg: &dyn Registry,
) -> Result<Vec<Release>, String> {
    // name -> [(range, required by)]
    let mut cons: BTreeMap<String, Vec<(Range, String)>> = BTreeMap::new();
    for (n, r) in roots {
        cons.entry(n.clone())
            .or_default()
            .push((r.clone(), "chun.toml".into()));
    }
    let mut chosen: BTreeMap<String, Release> = BTreeMap::new();
    for _ in 0..10_000 {
        let next = cons
            .iter()
            .find(|(n, cs)| {
                chosen
                    .get(*n)
                    .is_none_or(|r| !cs.iter().all(|(rg, _)| rg.matches(&r.version)))
            })
            .map(|(n, _)| n.clone());
        let Some(name) = next else {
            return Ok(prune(roots, chosen));
        };
        let cs = &cons[&name];
        let all = reg.releases(&name);
        if all.is_empty() {
            let mut msg = format!("package `{name}` is not in the {} index", reg.kind());
            let req: Vec<&str> = cs.iter().map(|(_, by)| by.as_str()).collect();
            msg += &format!(" (required by {})", req.join(", "));
            let sug = reg.suggest(&name);
            if !sug.is_empty() {
                msg += &format!("\n  hint: did you mean: {}", sug.join(", "));
            }
            return Err(msg);
        }
        let mut ok: Vec<&Release> = all
            .into_iter()
            .filter(|r| cs.iter().all(|(rg, _)| rg.matches(&r.version)))
            .collect();
        ok.sort_by(|a, b| b.version.cmp(&a.version));
        let pick = pins
            .get(&name)
            .and_then(|pv| ok.iter().find(|r| r.version.to_string() == *pv))
            .or(ok.first())
            .copied();
        let Some(pick) = pick else {
            let mut msg = format!("no version of `{name}` satisfies all requirements:");
            for (rg, by) in cs {
                msg += &format!("\n    {rg}  (required by {by})");
            }
            let mut vs: Vec<_> = reg
                .releases(&name)
                .iter()
                .map(|r| r.version.clone())
                .collect();
            vs.sort();
            let avail: Vec<String> = vs.iter().map(|v| v.to_string()).collect();
            msg += &format!("\n  available: {}", avail.join(", "));
            msg += "\n  hint: relax the version range in chun.toml";
            return Err(msg);
        };
        // Replace any previous choice: drop the constraints it introduced.
        if chosen.remove(&name).is_some() {
            for v in cons.values_mut() {
                v.retain(|(_, by)| by != &name);
            }
        }
        for (dn, dr) in &pick.deps {
            cons.entry(dn.clone())
                .or_default()
                .push((dr.clone(), name.clone()));
        }
        chosen.insert(name, pick.clone());
        cons.retain(|_, v| !v.is_empty());
    }
    Err("dependency resolution did not converge (cyclic version constraints?)".into())
}

/// Keeps only packages reachable from the roots, in name order.
fn prune(roots: &BTreeMap<String, Range>, chosen: BTreeMap<String, Release>) -> Vec<Release> {
    let mut keep = BTreeSet::new();
    let mut stack: Vec<String> = roots.keys().cloned().collect();
    while let Some(n) = stack.pop() {
        if keep.insert(n.clone())
            && let Some(r) = chosen.get(&n)
        {
            stack.extend(r.deps.iter().map(|(d, _)| d.clone()));
        }
    }
    chosen
        .into_iter()
        .filter(|(n, _)| keep.contains(n))
        .map(|(_, r)| r)
        .collect()
}

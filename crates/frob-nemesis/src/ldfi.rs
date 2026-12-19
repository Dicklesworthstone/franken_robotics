//! Provenance-Guided Lineage-Driven Fault Injection (`§13.13`, `RCB-18`, Lever M12).
//!
//! Given observed successful execution lineages (each represented as a set of physical/sensor/actuator
//! factors relied upon by that run), LDFI solves for **minimal hitting sets** (fault cut-sets)
//! that sever every observed success path simultaneously.

use std::collections::BTreeSet;

/// Hard perturbation-variable budget (`<= 64` variables before Sobol budget fallback).
pub const LDFI_MAX_VARS: usize = 64;

/// Mode used by the LDFI cut-set solver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LdfiMode {
    ExactCutSet,
    SobolBudgetFallback,
}

/// One observed success lineage: a conjunction of factor IDs that jointly supported a passing run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenanceLineage {
    pub factors: BTreeSet<u32>,
}

impl ProvenanceLineage {
    #[must_use]
    pub fn from_slice(ids: &[u32]) -> Self {
        Self {
            factors: ids.iter().copied().collect(),
        }
    }
}

/// Outcome of an iterative LDFI red-teaming search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LdfiSearchOutcome {
    pub mode: LdfiMode,
    pub probes_executed: usize,
    pub breaking_cutset: Option<BTreeSet<u32>>,
    pub lineages_collected: usize,
}

/// Compute all minimal hitting sets (minimal fault cut-sets) of `lineages`, sorted by cardinality
/// (smallest cut-sets first) and lexicographically (`D0`).
///
/// Enforces `max_cutset_size` and `max_results` bounds for deterministic worst-case latency.
#[must_use]
pub fn minimal_hitting_sets(
    lineages: &[ProvenanceLineage],
    max_cutset_size: usize,
    max_results: usize,
) -> (LdfiMode, Vec<BTreeSet<u32>>) {
    let mut all_vars = BTreeSet::new();
    for lin in lineages {
        for &v in &lin.factors {
            all_vars.insert(v);
        }
    }
    if all_vars.len() > LDFI_MAX_VARS {
        if max_cutset_size == 0 || max_results == 0 {
            return (LdfiMode::SobolBudgetFallback, Vec::new());
        }
        // Budget exceeded: deterministic low-discrepancy single/pair Sobol fallback probes
        let vars: Vec<u32> = all_vars.into_iter().collect();
        let mut fallback = Vec::new();
        for &v in vars.iter().take(max_results) {
            let mut s = BTreeSet::new();
            s.insert(v);
            fallback.push(s);
        }
        if max_cutset_size >= 2 && fallback.len() < max_results && vars.len() >= 2 {
            // Deterministic stratified pair probes covering distinct strides across the variable set.
            let n = vars.len();
            let mut seen_pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
            let mut stride = 1usize;
            while fallback.len() < max_results && stride < n {
                for i in 0..n {
                    if fallback.len() >= max_results {
                        break;
                    }
                    let j = (i + stride) % n;
                    let key = if i < j { (i, j) } else { (j, i) };
                    if seen_pairs.insert(key) {
                        let mut s = BTreeSet::new();
                        s.insert(vars[key.0]);
                        s.insert(vars[key.1]);
                        fallback.push(s);
                    }
                }
                stride += 1;
            }
        }
        return (LdfiMode::SobolBudgetFallback, fallback);
    }
    if lineages.is_empty() || max_cutset_size == 0 || max_results == 0 {
        return (LdfiMode::ExactCutSet, Vec::new());
    }

    // Iterative-deepening exact hitting-set search by cardinality k = 1..=max_cutset_size
    let mut results: Vec<BTreeSet<u32>> = Vec::new();
    let mut current = BTreeSet::new();
    for target_k in 1..=max_cutset_size {
        search_hitting_sets(lineages, target_k, &mut current, &mut results, max_results);
        if results.len() >= max_results {
            break;
        }
    }
    (LdfiMode::ExactCutSet, results)
}

fn search_hitting_sets(
    lineages: &[ProvenanceLineage],
    target_k: usize,
    current: &mut BTreeSet<u32>,
    results: &mut Vec<BTreeSet<u32>>,
    max_results: usize,
) {
    if results.len() >= max_results {
        return;
    }
    // Find first lineage not yet hit by `current`
    let unhit = lineages.iter().find(|lin| lin.factors.is_disjoint(current));
    let Some(clause) = unhit else {
        // Check minimality against already-found smaller hitting sets
        if !results.iter().any(|existing| existing.is_subset(current)) {
            results.push(current.clone());
        }
        return;
    };
    if current.len() >= target_k {
        return;
    }
    // Branch strictly on variables in the unhit clause (LDFI provenance pruning!)
    for &v in &clause.factors {
        if current.contains(&v) {
            continue;
        }
        current.insert(v);
        // Prune immediately if `current` is already a superset of a known minimal hitting set
        if !results.iter().any(|existing| existing.is_subset(current)) {
            search_hitting_sets(lineages, target_k, current, results, max_results);
        }
        current.remove(&v);
        if results.len() >= max_results {
            return;
        }
    }
}

/// Run iterative Provenance-Guided LDFI red-teaming against an oracle `eval_oracle(injected_faults)`.
///
/// The oracle returns `Ok(lineage)` when the system STILL SUCCEEDS under `injected_faults`
/// (supplying the provenance lineage of the surviving path), or `Err(())` when the injected
/// fault cut-set BREAKS the system!
pub fn ldfi_search_faults<F>(
    max_probes: usize,
    max_cutset_size: usize,
    mut eval_oracle: F,
) -> LdfiSearchOutcome
where
    F: FnMut(&BTreeSet<u32>) -> Result<ProvenanceLineage, ()>,
{
    let mut lineages: Vec<ProvenanceLineage> = Vec::new();
    let mut tried: BTreeSet<Vec<u32>> = BTreeSet::new();
    let mut probes = 0usize;
    let mut mode = LdfiMode::ExactCutSet;

    if max_probes == 0 {
        return LdfiSearchOutcome {
            mode,
            probes_executed: 0,
            breaking_cutset: None,
            lineages_collected: 0,
        };
    }

    // Probe 0: baseline fault-free run to harvest initial success provenance lineage
    let empty = BTreeSet::new();
    probes += 1;
    match eval_oracle(&empty) {
        Err(()) => {
            return LdfiSearchOutcome {
                mode,
                probes_executed: probes,
                breaking_cutset: Some(empty),
                lineages_collected: 0,
            };
        }
        Ok(lin) => lineages.push(lin),
    }

    while probes < max_probes {
        let cap = max_probes.max(32).max(tried.len().saturating_add(1));
        let (m, candidates) = minimal_hitting_sets(&lineages, max_cutset_size, cap);
        mode = m;
        let next_cand = candidates.into_iter().find(|c| {
            let key: Vec<u32> = c.iter().copied().collect();
            !tried.contains(&key)
        });
        let Some(cutset) = next_cand else {
            break;
        };
        let key: Vec<u32> = cutset.iter().copied().collect();
        tried.insert(key);
        probes += 1;
        match eval_oracle(&cutset) {
            Err(()) => {
                return LdfiSearchOutcome {
                    mode,
                    probes_executed: probes,
                    breaking_cutset: Some(cutset),
                    lineages_collected: lineages.len(),
                };
            }
            Ok(new_lin) => {
                lineages.push(new_lin);
            }
        }
    }

    LdfiSearchOutcome {
        mode,
        probes_executed: probes,
        breaking_cutset: None,
        lineages_collected: lineages.len(),
    }
}

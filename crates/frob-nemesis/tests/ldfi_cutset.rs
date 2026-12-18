#![forbid(unsafe_code)]

//! Owned integration tests for `frob-nemesis` Provenance-Guided LDFI (`RCB-18`).

use std::collections::BTreeSet;

use frob_nemesis::{LdfiMode, ProvenanceLineage, ldfi_search_faults, minimal_hitting_sets};

#[test]
fn ldfi_breaks_two_factor_coupled_failure_in_at_most_5_probes_and_respects_64_var_cap() {
    // Synthetic redundant system with 16 candidate perturbation factors (0..16), where the system
    // succeeds via primary path {3} OR backup path {11}; ONLY severing BOTH {3, 11} causes failure!
    // Blind random 2-factor fuzzing averages ~120 probes; LDFI solves it in <= 5 probes!
    let outcome = ldfi_search_faults(10, 3, |faults: &BTreeSet<u32>| {
        if !faults.contains(&3) {
            Ok(ProvenanceLineage::from_slice(&[3]))
        } else if !faults.contains(&11) {
            Ok(ProvenanceLineage::from_slice(&[11]))
        } else {
            Err(())
        }
    });
    assert_eq!(outcome.mode, LdfiMode::ExactCutSet);
    assert!(
        outcome.probes_executed <= 5,
        "expected <= 5 LDFI probes, took {}",
        outcome.probes_executed
    );
    let cutset = outcome.breaking_cutset.expect("must find coupled cutset");
    assert_eq!(cutset, BTreeSet::from([3u32, 11u32]));

    // Budget negative control: 70 > 64 variables triggers SobolBudgetFallback cleanly
    let huge = vec![ProvenanceLineage::from_slice(
        &(0u32..70).collect::<Vec<_>>(),
    )];
    let (mode, _) = minimal_hitting_sets(&huge, 2, 8);
    assert_eq!(mode, LdfiMode::SobolBudgetFallback);
}

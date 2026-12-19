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

    // Zero probe budget must not execute any oracle probe.
    let mut called = 0usize;
    let zero_out = ldfi_search_faults(0, 3, |_| {
        called += 1;
        Err(())
    });
    assert_eq!(called, 0);
    assert_eq!(zero_out.probes_executed, 0);
    assert!(zero_out.breaking_cutset.is_none());

    // SobolBudgetFallback (>64 variables) uses probes beyond 32 when max_probes > 32
    let fallback_out = ldfi_search_faults(45, 1, |faults: &BTreeSet<u32>| {
        if faults.contains(&38) {
            Err(())
        } else {
            Ok(ProvenanceLineage::from_slice(
                &(0u32..70).collect::<Vec<_>>(),
            ))
        }
    });
    assert_eq!(fallback_out.mode, LdfiMode::SobolBudgetFallback);
    assert_eq!(fallback_out.breaking_cutset, Some(BTreeSet::from([38u32])));

    // max_cutset_size = 0 must return zero probes even in SobolBudgetFallback
    let (fb_zero_mode, fb_zero_cands) = minimal_hitting_sets(&huge, 0, 8);
    assert_eq!(fb_zero_mode, LdfiMode::SobolBudgetFallback);
    assert!(fb_zero_cands.is_empty());

    // SobolBudgetFallback with max_cutset_size >= 2 emits deterministic pair probes after singletons
    let (fb_pair_mode, fb_pair_cands) = minimal_hitting_sets(&huge, 2, 75);
    assert_eq!(fb_pair_mode, LdfiMode::SobolBudgetFallback);
    assert_eq!(fb_pair_cands.len(), 75);
    assert!(fb_pair_cands[..70].iter().all(|c| c.len() == 1));
    assert!(fb_pair_cands[70..].iter().all(|c| c.len() == 2));

    // And ldfi_search_faults can break a 2-factor cutset under SobolBudgetFallback once singletons pass
    let pair_fb_out = ldfi_search_faults(80, 2, |faults: &BTreeSet<u32>| {
        if faults.contains(&0) && faults.contains(&1) {
            Err(())
        } else {
            Ok(ProvenanceLineage::from_slice(
                &(0u32..70).collect::<Vec<_>>(),
            ))
        }
    });
    assert_eq!(pair_fb_out.mode, LdfiMode::SobolBudgetFallback);
    assert_eq!(
        pair_fb_out.breaking_cutset,
        Some(BTreeSet::from([0u32, 1u32]))
    );
}

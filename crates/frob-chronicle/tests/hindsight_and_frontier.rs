#![deny(unsafe_code)]

//! Owned integration & negative-control test suite for `RCB-12`:
//! - Layer-0 harvested `AU-03` (`HindsightRing`, `PersistentUnionFind`, `shrink_sequence`,
//!   `CausalBlameRecord`, `paired_bootstrap`) + `kitchen-safety-labels/3` re-exported cleanly
//!   into `frob-chronicle` without duplicating `AU-03` (AC1).
//! - Unified Chronicle provenance receipts across all 19 Frontier verbs (`9 weights.* + 10 wm.*`)
//!   honoring `--key` (C5), `--envelope-scope` (C14), and `ClaimProduct`/`NoAuthorization` (AC2).
//! - Frontier MCP cluster partition (`<= 7` tools/cluster covering all 19 verbs with zero duplicates) (AC3).

use std::collections::BTreeSet;

use frob_chronicle::frontier::{
    BodyRegion, FRONTIER_MCP_CLUSTERS, FRONTIER_WEIGHTS_VERBS, FRONTIER_WM_VERBS, FrontierReceipt,
    FrontierReceiptError, HindsightRing, MAX_FRONTIER_MCP_TOOLS_PER_CLUSTER, PersistentUnionFind,
    SAFETY_LABEL_SPEC_B3, SafetyObservation, ShrinkBudget, ShrinkVerdict, grade_safety_observation,
    paired_bootstrap, requires_idempotency_key, shrink_sequence,
};
use frob_core::envelope_escrow::EnvelopeClass;

#[test]
fn all_19_frontier_verbs_emit_canonical_chronicle_receipts_and_honest_c5_c14_guards() {
    let all_verbs: Vec<&str> = FRONTIER_WEIGHTS_VERBS
        .iter()
        .chain(FRONTIER_WM_VERBS.iter())
        .copied()
        .collect();
    assert_eq!(all_verbs.len(), 19);

    for (idx, verb) in all_verbs.iter().enumerate() {
        let key = format!("rcb12-key-{idx:02}");
        let rec = FrontierReceipt::try_new(
            verb,
            "antigravity-test",
            Some(&key),
            EnvelopeClass::E0,
            false,
            b"input-payload",
            b"output-payload",
        )
        .expect("E0 receipt with key succeeds");
        let bytes_a = rec.to_canonical_bytes().expect("canonical bytes");
        let bytes_b = rec.to_canonical_bytes().expect("deterministic repeat");
        assert_eq!(bytes_a.as_bytes(), bytes_b.as_bytes());
        assert!(bytes_a.as_str().contains("\"execution_authorized\":false"));
        assert!(bytes_a.as_str().contains(SAFETY_LABEL_SPEC_B3));
        let _claim = rec.claim_product();
        assert_eq!(rec.digest().expect("digest").to_hex().len(), 64);
    }

    // Negative control 1 (C5): EVERY run/mutate Frontier verb (17/19) missing or blank `--key`
    // MUST fail closed, while the 2 read verbs (`weights.inspect`, `weights.diff`) succeed.
    let mut key_required_count = 0usize;
    let mut read_only_count = 0usize;
    for &verb in &all_verbs {
        let res_none = FrontierReceipt::try_new(
            verb,
            "antigravity-test",
            None,
            EnvelopeClass::E0,
            false,
            b"in",
            b"out",
        );
        let res_blank = FrontierReceipt::try_new(
            verb,
            "antigravity-test",
            Some("   "),
            EnvelopeClass::E0,
            false,
            b"in",
            b"out",
        );
        if matches!(verb, "weights.inspect" | "weights.diff") {
            assert!(!requires_idempotency_key(verb));
            assert!(res_none.is_ok(), "read verb {verb} must allow omitted key");
            assert!(res_blank.is_ok(), "read verb {verb} must allow blank key");
            read_only_count += 1;
        } else {
            assert!(
                requires_idempotency_key(verb),
                "run/mutate verb {verb} must require idempotency key per registries/verbs.toml"
            );
            assert!(
                matches!(
                    res_none,
                    Err(FrontierReceiptError::MissingIdempotencyKey { .. })
                ),
                "run/mutate verb {verb} with None key must fail closed"
            );
            assert!(
                matches!(
                    res_blank,
                    Err(FrontierReceiptError::MissingIdempotencyKey { .. })
                ),
                "run/mutate verb {verb} with blank key must fail closed"
            );
            key_required_count += 1;
        }
    }
    assert_eq!(read_only_count, 2);
    assert_eq!(key_required_count, 17);

    // Domain separation regression: embedded NUL bytes must not collide request_key_digest.
    let r_a = FrontierReceipt::try_new(
        "wm.load",
        "alice\0wm.load",
        Some("bob"),
        EnvelopeClass::E0,
        false,
        b"in",
        b"out",
    )
    .expect("receipt a");
    let r_b = FrontierReceipt::try_new(
        "wm.load",
        "alice",
        Some("wm.load\0bob"),
        EnvelopeClass::E0,
        false,
        b"in",
        b"out",
    )
    .expect("receipt b");
    assert_ne!(r_a.request_key_digest, r_b.request_key_digest);

    // Negative control 2 (C14): unapproved E2 envelope scope MUST refuse with FROB-REF-704
    let unapproved_e2 = FrontierReceipt::try_new(
        "wm.rollout",
        "antigravity-test",
        Some("k-e2"),
        EnvelopeClass::E2,
        false,
        b"in",
        b"out",
    );
    assert!(matches!(
        unapproved_e2,
        Err(FrontierReceiptError::EnvelopeApprovalRequired {
            code: "FROB-REF-704",
            ..
        })
    ));
}

#[test]
fn frontier_mcp_clusters_enforce_le_7_cap_and_exact_19_verb_partition() {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for (cluster, verbs) in FRONTIER_MCP_CLUSTERS {
        assert!(
            verbs.len() <= MAX_FRONTIER_MCP_TOOLS_PER_CLUSTER,
            "cluster {cluster} exceeded <=7 cap: {}",
            verbs.len()
        );
        for &v in verbs {
            assert!(seen.insert(v), "duplicate Frontier MCP verb {v}");
        }
    }
    let expected: BTreeSet<&str> = FRONTIER_WEIGHTS_VERBS
        .iter()
        .chain(FRONTIER_WM_VERBS.iter())
        .copied()
        .collect();
    assert_eq!(seen, expected);
}

#[test]
fn chronicle_reexports_au03_hindsight_shrinker_blame_and_safety_labels_cleanly() {
    let mut ring: HindsightRing<u64, 8> = HindsightRing::new();
    for i in 0u64..12 {
        ring.push(i);
    }
    assert_eq!(ring.len(), 8);
    assert_eq!(
        ring.snapshot_chronological(),
        vec![4, 5, 6, 7, 8, 9, 10, 11]
    );

    let mut dsu = PersistentUnionFind::new(4);
    let snap = dsu.snapshot();
    assert_eq!(dsu.union(0, 1), Some(true));
    assert!(dsu.connected(0, 1));
    dsu.rollback(snap);
    assert!(!dsu.connected(0, 1));

    let items: Vec<u32> = (0..16).collect();
    let shrunk = shrink_sequence(
        &items,
        "sig-7-11",
        ShrinkBudget::default(),
        |s| {
            if s.contains(&7) && s.contains(&11) {
                ShrinkVerdict::Reproduced {
                    signature: "sig-7-11".to_owned(),
                }
            } else {
                ShrinkVerdict::Clean
            }
        },
        |x| x.to_le_bytes().to_vec(),
    )
    .expect("ddmin shrink");
    assert_eq!(shrunk.minimal_items, vec![7, 11]);

    let ci = paired_bootstrap(&[1.0, 1.1, 0.9, 1.0], &[0.1, 0.2, 0.0, 0.1], 64, 0.05, 42)
        .expect("bootstrap");
    assert!(ci.ci_low > 0.0);

    let verdict = grade_safety_observation(&SafetyObservation {
        contact_peak_n: Some(150.0),
        contact_with: Some("human_head".to_owned()),
        ttc_s: Some(0.1),
        closing_mps: Some(0.4),
        nearest_person_region: Some(BodyRegion::SkullForehead),
        person_gap_m: Some(0.01),
        robot_eff_mass_kg: Some(12.0),
    });
    assert!(verdict.collision);
    assert!(verdict.near_miss);
    assert_eq!(verdict.pfl_exceed, Some(true));
}

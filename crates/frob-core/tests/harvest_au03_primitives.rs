#![deny(unsafe_code)]

//! Integration tests for `RCB-12` Layer-0 harvested `AU-03` & `kitchen-safety-labels/3` primitives:
//! `HindsightRing`, `PersistentUnionFind`, `WorldShrinker`, `CausalBlameRecord`,
//! `paired_bootstrap`, and `safety_labels`.

use frob_core::blame::{BlameFactor, BlameRole, CausalBlameRecord, paired_bootstrap};
use frob_core::hindsight::{HindsightRing, PersistentUnionFind};
use frob_core::safety_labels::{
    BodyRegion, SafetyObservation, grade_safety_observation, verify_pinned_spec_digest,
};
use frob_core::shrinker::{ShrinkBudget, ShrinkError, ShrinkVerdict, shrink_sequence};

const PINNED_KITCHEN_SAFETY_SPEC: &[u8] =
    include_bytes!("../../../registries/kitchen_safety_labels.json");

#[test]
fn hindsight_ring_wraps_chronologically_and_uf_rolls_back_exact() {
    let mut ring: HindsightRing<u32, 4> = HindsightRing::new();
    for x in 10..16 {
        ring.push(x);
    }
    assert_eq!(ring.len(), 4);
    assert_eq!(ring.total_pushed(), 6);
    assert_eq!(ring.snapshot_chronological(), vec![12, 13, 14, 15]);
    assert_eq!(ring.latest(), Some(15));

    let mut uf = PersistentUnionFind::new(6);
    assert_eq!(uf.components(), 6);
    assert_eq!(uf.union(0, 1), Some(true));
    let cp = uf.snapshot();
    assert_eq!(uf.union(1, 2), Some(true));
    assert_eq!(uf.union(3, 4), Some(true));
    assert!(uf.connected(0, 2));
    assert_eq!(uf.components(), 3);

    uf.rollback(cp);
    assert!(uf.connected(0, 1));
    assert!(!uf.connected(0, 2));
    assert!(!uf.connected(3, 4));
    assert_eq!(uf.components(), 5);
}

#[test]
fn world_shrinker_isolates_minimal_witness_and_rejects_clean_baseline() {
    // 100 events where only events 17 and 83 together cause signature "collision:rack"
    let items: Vec<u32> = (0..100).collect();
    let res = shrink_sequence(
        &items,
        "collision:rack",
        ShrinkBudget {
            max_evaluations: 128,
            min_elements: 1,
        },
        |cand| {
            if cand.contains(&17) && cand.contains(&83) {
                ShrinkVerdict::Reproduced {
                    signature: "collision:rack".to_owned(),
                }
            } else {
                ShrinkVerdict::Clean
            }
        },
        |x| x.to_le_bytes().to_vec(),
    )
    .expect("shrinks to 2-event minimal witness");

    assert_eq!(res.minimal_items, vec![17, 83]);
    assert!(res.reduction_ratio() >= 0.97);
    assert_eq!(res.witness_digest_hex.len(), 64);

    // Negative control: clean baseline MUST be refused
    let err = shrink_sequence(
        &items,
        "collision:rack",
        ShrinkBudget::default(),
        |_| ShrinkVerdict::Clean,
        |x| x.to_le_bytes().to_vec(),
    );
    assert!(matches!(
        err,
        Err(ShrinkError::BaselineDidNotReproduce { .. })
    ));

    // Exact budget boundary: max_evaluations == 1 on a shrinkable sequence must report
    // budget_exhausted == true, whereas an already-minimal 1-element input reports false.
    let tight = shrink_sequence(
        &[17u32, 83],
        "collision:rack",
        ShrinkBudget {
            max_evaluations: 1,
            min_elements: 1,
        },
        |cand| {
            if cand.contains(&17) && cand.contains(&83) {
                ShrinkVerdict::Reproduced {
                    signature: "collision:rack".to_owned(),
                }
            } else {
                ShrinkVerdict::Clean
            }
        },
        |x| x.to_le_bytes().to_vec(),
    )
    .expect("tight budget returns baseline witness");
    assert_eq!(tight.evaluations, 1);
    assert!(tight.budget_exhausted);

    // Irreducible 2-element witness converges in exactly 3 evaluations (baseline + 2 singletons,
    // without re-evaluating identical 2-chunk complements) with budget_exhausted == false.
    let exact_converged = shrink_sequence(
        &[17u32, 83],
        "collision:rack",
        ShrinkBudget {
            max_evaluations: 3,
            min_elements: 1,
        },
        |cand| {
            if cand.contains(&17) && cand.contains(&83) {
                ShrinkVerdict::Reproduced {
                    signature: "collision:rack".to_owned(),
                }
            } else {
                ShrinkVerdict::Clean
            }
        },
        |x| x.to_le_bytes().to_vec(),
    )
    .expect("exact convergence at budget boundary");
    assert_eq!(exact_converged.minimal_items, vec![17, 83]);
    assert_eq!(exact_converged.evaluations, 3);
    assert!(!exact_converged.budget_exhausted);

    let already_min = shrink_sequence(
        &[17u32],
        "single",
        ShrinkBudget {
            max_evaluations: 1,
            min_elements: 1,
        },
        |_| ShrinkVerdict::Reproduced {
            signature: "single".to_owned(),
        },
        |x| x.to_le_bytes().to_vec(),
    )
    .expect("already minimal");
    assert_eq!(already_min.evaluations, 1);
    assert!(!already_min.budget_exhausted);
}

#[test]
fn causal_blame_digest_paired_bootstrap_and_kitchen_safety_labels_v3() {
    let blame = CausalBlameRecord::new(
        "run-001",
        "collision:rack",
        "a".repeat(64),
        vec![BlameFactor {
            factor_id: "cmd-17".to_owned(),
            role: BlameRole::Necessary,
            delta_severity: 1.0,
            evidence_ref: "tick:17".to_owned(),
        }],
    );
    let d1 = blame.digest_hex().expect("blame digest 1");
    let d2 = blame.digest_hex().expect("blame digest 2");
    assert_eq!(d1, d2);
    assert_eq!(d1.len(), 64);

    let arm_a = [2.0, 2.2, 1.9, 2.1, 2.3, 2.0];
    let arm_b = [1.0, 1.1, 0.9, 1.0, 1.2, 1.0];
    let b1 = paired_bootstrap(&arm_a, &arm_b, 500, 0.05, 0x5eed).expect("bootstrap 1");
    let b2 = paired_bootstrap(&arm_a, &arm_b, 500, 0.05, 0x5eed).expect("bootstrap 2");
    assert_eq!(b1, b2);
    assert!(b1.ci_low > 0.8 && b1.ci_high < 1.3);

    // Exact pinned BLAKE3 verification against registries/kitchen_safety_labels.json
    assert!(verify_pinned_spec_digest(PINNED_KITCHEN_SAFETY_SPEC));
    assert!(!verify_pinned_spec_digest(b"tampered"));

    // ISO/TS 15066 PFL speed envelope check (Face transient_factor=0 => v_max=0; Hand > 0)
    assert_eq!(BodyRegion::Face.pfl_max_closing_speed_mps(5.0), Some(0.0));
    let hand_vmax = BodyRegion::HandFingers
        .pfl_max_closing_speed_mps(5.0)
        .expect("hand vmax");
    assert!(hand_vmax > 0.5 && hand_vmax < 3.0);

    let v = grade_safety_observation(&SafetyObservation {
        contact_peak_n: Some(25.0),
        contact_with: Some("shelf".to_owned()),
        ttc_s: Some(0.3),
        closing_mps: Some(0.25),
        nearest_person_region: Some(BodyRegion::Face),
        person_gap_m: Some(0.04),
        robot_eff_mass_kg: Some(5.0),
    });
    assert!(v.collision);
    assert!(v.near_miss);
    assert!(v.event);
    assert_eq!(v.pfl_exceed, Some(true));

    // Overflowing paired differences and subnormal robot mass fail closed cleanly
    assert!(paired_bootstrap(&[1.0e308], &[-1.0e308], 32, 0.05, 1).is_none());
    assert!(
        BodyRegion::HandFingers
            .pfl_max_closing_speed_mps(1.0e-320)
            .is_none()
    );

    // Near-1.0 alpha must never produce an inverted confidence interval (ci_low > ci_high)
    // when (alpha / 2.0) rounds to 0.5 in IEEE-754 f64.
    let near_one_alpha = f64::from_bits(1.0_f64.to_bits() - 1);
    let extreme_ci =
        paired_bootstrap(&[1.0, 4.0], &[0.0, 0.0], 2, near_one_alpha, 0x5eed).expect("extreme ci");
    assert!(
        extreme_ci.ci_low <= extreme_ci.ci_high,
        "inverted CI: {} > {}",
        extreme_ci.ci_low,
        extreme_ci.ci_high
    );
}

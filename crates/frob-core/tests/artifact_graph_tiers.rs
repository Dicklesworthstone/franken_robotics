#![deny(unsafe_code)]

//! Integration tests for `RCB-14` Proof-Carrying Artifact Graph & Assurance Ladder Tiers A–E
//! (`crates/frob-core/src/artifact_graph.rs`).

use frob_core::artifact_graph::{
    ArtifactGraphError, ArtifactGraphNode, AssuranceTier, ReproPackRef,
};

fn valid_repro() -> ReproPackRef {
    ReproPackRef {
        env_json_sha256: "a".repeat(64),
        manifest_json_sha256: "b".repeat(64),
        repro_lock_sha256: "c".repeat(64),
    }
}

#[test]
fn tiers_a_through_e_and_receipt_gated_promotion() {
    let mut node = ArtifactGraphNode::try_new(
        "CLM-01",
        "EV-01",
        "POL-01",
        "TRC-01",
        None,
        AssuranceTier::TierAGolden,
        valid_repro(),
    )
    .expect("Tier A allowed without offline verify receipt");

    let d1 = node.node_digest_hex().expect("digest 1");
    let d2 = node.node_digest_hex().expect("digest 2");
    assert_eq!(d1, d2);
    assert_eq!(d1.len(), 64);

    // Promote Tier A -> Tier B -> Tier C cleanly
    node.promote_tier(AssuranceTier::TierBPropertyMetamorphic, None)
        .expect("Tier B");
    node.promote_tier(AssuranceTier::TierCScheduleDst, None)
        .expect("Tier C");

    // Negative control: forging Tier D without offline receipt MUST fail closed
    let forged = node.promote_tier(AssuranceTier::TierDOfflineVerifyFarkasSos, None);
    assert!(matches!(
        forged,
        Err(ArtifactGraphError::UnverifiedTierPromotion { .. })
    ));
    assert_eq!(node.tier, AssuranceTier::TierCScheduleDst);

    // Valid 64-hex frob-verify receipt unlocks Tier D
    let receipt_d = "f".repeat(64);
    node.promote_tier(
        AssuranceTier::TierDOfflineVerifyFarkasSos,
        Some(receipt_d.clone()),
    )
    .expect("Tier D with valid receipt");
    assert_eq!(node.tier, AssuranceTier::TierDOfflineVerifyFarkasSos);

    // Negative control: Tier D -> Tier E MUST NOT silently reuse Tier D receipt (None or same hash)
    assert!(matches!(
        node.promote_tier(AssuranceTier::TierELeanZeroSorry, None),
        Err(ArtifactGraphError::UnverifiedTierPromotion { .. })
    ));
    assert!(matches!(
        node.promote_tier(AssuranceTier::TierELeanZeroSorry, Some(receipt_d)),
        Err(ArtifactGraphError::UnverifiedTierPromotion { .. })
    ));
    assert_eq!(node.tier, AssuranceTier::TierDOfflineVerifyFarkasSos);

    // Distinct 64-hex Lean offline receipt cleanly promotes Tier D -> Tier E
    let receipt_e = "e".repeat(64);
    node.promote_tier(AssuranceTier::TierELeanZeroSorry, Some(receipt_e))
        .expect("Tier E with fresh Lean receipt");
    assert_eq!(node.tier, AssuranceTier::TierELeanZeroSorry);

    let d_after = node.node_digest_hex().expect("digest after");
    assert_ne!(d1, d_after);
}

#[test]
fn rejects_direct_tier_e_without_receipt_and_malformed_digests() {
    let err = ArtifactGraphNode::try_new(
        "CLM-E",
        "EV-E",
        "POL-E",
        "TRC-E",
        None,
        AssuranceTier::TierELeanZeroSorry,
        valid_repro(),
    );
    assert!(matches!(
        err,
        Err(ArtifactGraphError::UnverifiedTierPromotion { .. })
    ));

    let bad_repro = ReproPackRef {
        env_json_sha256: "not-hex".to_owned(),
        ..valid_repro()
    };
    let err2 = ArtifactGraphNode::try_new(
        "CLM-BAD",
        "EV-1",
        "POL-1",
        "TRC-1",
        None,
        AssuranceTier::TierAGolden,
        bad_repro,
    );
    assert!(matches!(
        err2,
        Err(ArtifactGraphError::InvalidDigest { .. })
    ));
}

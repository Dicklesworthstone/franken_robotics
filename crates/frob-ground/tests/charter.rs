#![forbid(unsafe_code)]

//! Charter tests for `frob-ground` (`N30a-01`, `ADR-GROUND-08`, `OPEN-GROUND-5`).
//!
//! Note: `INV-GROUND-07.io-source` forbids `std::net`, `std::os::unix::net`, and
//! `std::process::Command` anywhere inside `crates/frob-ground/{src,tests}/`.
//! Compile-fail verification of `tests/compile_fail/no_constructor_takes_a_class.rs`
//! is executed by rustdoc (`cargo test --doc -p frob-ground`) and by real `rustc`
//! inside `crates/xtask/tests/ground_firewall.rs`.

use std::fs;
use std::path::PathBuf;

use frob_core::evidence::{
    ClaimKind, ClaimProduct, ConditionFlag, DetClass, EvidenceClass, FastTier, FlagSet, InputRef,
    RealityScope, Scope, TierMeet,
};
use frob_core::id::hash_blob;
use frob_ground::{GROUND_DECISION_IDS, GroundResult, OPEN_GROUND_5_DEFAULT_AUTHORITY};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn make_estimated_input(tag: &[u8], tier: TierMeet, det: DetClass) -> ClaimProduct {
    ClaimProduct::estimated(
        ClaimKind::Fidelity,
        InputRef::new(hash_blob(tag), "/input"),
        Scope::default(),
        tier,
        det,
        RealityScope::NoClaim,
        FlagSet::new(),
    )
}

fn make_calibrated_input(tag: &[u8], tier: TierMeet, det: DetClass) -> ClaimProduct {
    ClaimProduct::estimated(
        ClaimKind::Fidelity,
        InputRef::new(hash_blob(tag), "/calibrated"),
        Scope::default(),
        tier,
        det,
        RealityScope::CalibratedFamily("cell-a".to_owned()),
        FlagSet::from_flags([ConditionFlag::ModelConditional]),
    )
}

#[test]
fn outputs_are_estimated() {
    assert_eq!(OPEN_GROUND_5_DEFAULT_AUTHORITY, "none");

    // 1. Empty inputs -> Estimated, Reality claim, Static, D0Exact.
    let empty = GroundResult::estimated(7u64, &[]);
    assert_eq!(*empty.value(), 7u64);
    assert_eq!(empty.class(), EvidenceClass::Estimated);
    assert_eq!(empty.claim().class(), EvidenceClass::Estimated);
    assert_eq!(empty.claim().kind(), ClaimKind::Reality);
    assert_eq!(*empty.tier(), TierMeet::Static);
    assert_eq!(empty.determinism(), DetClass::D0Exact);

    // 2. Calibrated input -> stays Estimated (ADR-GROUND-08) while preserving conditions & reality scope.
    let calibrated = make_calibrated_input(b"calibrated-1", TierMeet::Referee, DetClass::D0Exact);
    assert_eq!(calibrated.class(), EvidenceClass::Estimated);
    let from_calibrated =
        GroundResult::estimated("calibrated-card", std::slice::from_ref(&calibrated));
    assert_eq!(from_calibrated.class(), EvidenceClass::Estimated);
    assert_eq!(from_calibrated.claim().class(), EvidenceClass::Estimated);
    assert_eq!(from_calibrated.claim().kind(), ClaimKind::Reality);
    assert_eq!(
        *from_calibrated.claim().reality(),
        RealityScope::CalibratedFamily("cell-a".to_owned())
    );
    assert!(
        from_calibrated
            .claim()
            .conditions()
            .contains(ConditionFlag::ModelConditional)
    );

    // 3. Mixed calibrated + uncalibrated inputs -> Estimated with RealityScope::NoClaim meet.
    let est = make_estimated_input(b"est-1", TierMeet::Static, DetClass::D1CrossBackend);
    assert_eq!(est.class(), EvidenceClass::Estimated);
    let from_mixed = GroundResult::estimated(123i32, &[calibrated, est]);
    assert_eq!(from_mixed.class(), EvidenceClass::Estimated);
    assert_eq!(from_mixed.claim().class(), EvidenceClass::Estimated);
    assert_eq!(*from_mixed.claim().reality(), RealityScope::NoClaim);
    assert_eq!(from_mixed.into_value(), 123i32);
}

#[test]
fn class_is_weakest_input_tier_and_determinism() {
    let d0_static = make_calibrated_input(b"d0-static", TierMeet::Static, DetClass::D0Exact);
    let d2_referee = make_estimated_input(b"d2-referee", TierMeet::Referee, DetClass::D2PerBackend);

    // D0 + D2 -> D2; Static + Referee -> Referee; class stays Estimated.
    let res = GroundResult::estimated("fit", &[d0_static.clone(), d2_referee.clone()]);
    assert_eq!(res.class(), EvidenceClass::Estimated);
    assert_eq!(res.determinism(), DetClass::D2PerBackend);
    assert_eq!(*res.tier(), TierMeet::Referee);

    // Order independence (meet is commutative).
    let res_rev = GroundResult::estimated("fit", &[d2_referee, d0_static]);
    assert_eq!(res_rev.class(), EvidenceClass::Estimated);
    assert_eq!(res_rev.determinism(), DetClass::D2PerBackend);
    assert_eq!(*res_rev.tier(), TierMeet::Referee);

    // Referee + Fast(BatchCpu) -> Fast(BatchCpu); D0 + D3 -> D3.
    let fast_d3 = make_estimated_input(
        b"fast-d3",
        TierMeet::fast(FastTier::BatchCpu),
        DetClass::D3Tolerance,
    );
    let ref_d0 = make_calibrated_input(b"ref-d0", TierMeet::Referee, DetClass::D0Exact);
    let combined = GroundResult::estimated("band", &[ref_d0, fast_d3]);
    assert_eq!(combined.class(), EvidenceClass::Estimated);
    assert_eq!(combined.determinism(), DetClass::D3Tolerance);
    assert_eq!(*combined.tier(), TierMeet::fast(FastTier::BatchCpu));
}

#[test]
fn no_constructor_takes_a_class() {
    // 1. Source audit: src/lib.rs exposes no public constructor accepting EvidenceClass
    //    and no public doorway to Tested, Certified, or Proved.
    let lib_src = fs::read_to_string(crate_dir().join("src/lib.rs")).expect("read src/lib.rs");
    for forbidden in [
        "pub fn new(",
        "pub fn with_class(",
        "pub fn tested(",
        "pub fn certified(",
        "pub fn proved(",
        "EvidenceClass::Tested",
        "EvidenceClass::Certified",
        "EvidenceClass::Proved",
        "ClaimProduct::tested",
        "ClaimProduct::proof_certified",
        "ClaimProduct::proof_proved",
    ] {
        // Ignore occurrences inside rustdoc compile_fail examples (lines starting with `///`).
        let non_doc_hit = lib_src
            .lines()
            .any(|ln| !ln.trim_start().starts_with("///") && ln.contains(forbidden));
        assert!(
            !non_doc_hit,
            "frob-ground src/lib.rs must never expose `{forbidden}` outside compile_fail docs"
        );
    }

    // 2. Compile-fail fixture exists (executed by xtask/tests/ground_firewall.rs + rustdoc).
    let cf_path = crate_dir().join("tests/compile_fail/no_constructor_takes_a_class.rs");
    assert!(
        cf_path.is_file(),
        "compile-fail fixture must exist at {}",
        cf_path.display()
    );
    assert_eq!(GROUND_DECISION_IDS.len(), 10);
}

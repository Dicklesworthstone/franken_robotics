//! Authorized `Tested` leaf doorway and `GATE-LEMMA-06` weakest-input verifier for the
//! Gauntlet harness (`N34-07`, `BD-005`, `CX-014`).
//!
//! This file is explicitly listed in `xtask::check_unsafe::DOORWAY_SITES` as the sole
//! `frob-conformance` module permitted to invoke [`ClaimProduct::tested`].
//! Determinism D0; prints nothing (rule L-7); zero `unsafe`.

use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, EvidenceClass, FlagSet, InputRef, RealityScope, Scope,
    TierMeet,
};

/// Construct a `Tested` leaf [`ClaimProduct`] through the authorized `frob-conformance`
/// harness doorway (`N34-07` rule 11).
#[allow(deprecated)]
#[must_use]
pub fn issue_tested_leaf(
    kind: ClaimKind,
    input: InputRef,
    scope: Scope,
    tier: TierMeet,
    determinism: DetClass,
    reality: RealityScope,
    conditions: FlagSet,
) -> ClaimProduct {
    ClaimProduct::tested(kind, input, scope, tier, determinism, reality, conditions)
}

/// Verify `GATE-LEMMA-06` weakest-input-wins on a combined [`ClaimProduct`] against its
/// constituent `inputs`:
/// - `product.class()` must equal the meet of input classes (capped at `Tested` for
///   non-`Proof` claims);
/// - `product.weakest()` must identify the minimum-ordered input among the weakest-class
///   inputs.
///
/// Rejects any max-class or upward-class combination defect (such as
/// `BD-005:combine-takes-maximum-class` / `CX-014`).
pub fn check_gate_lemma_06_weakest_input(
    product: &ClaimProduct,
    inputs: &[ClaimProduct],
) -> Result<(), String> {
    let Some(min_class) = inputs
        .iter()
        .map(ClaimProduct::class)
        .reduce(EvidenceClass::meet)
    else {
        return Err("GATE-LEMMA-06: empty input slice".to_owned());
    };
    let expected_class = if product.kind() == ClaimKind::Proof {
        min_class
    } else {
        min_class.meet(EvidenceClass::Tested)
    };
    let expected_weakest = inputs
        .iter()
        .filter(|p| p.class() == min_class)
        .map(ClaimProduct::weakest)
        .min()
        .ok_or_else(|| "GATE-LEMMA-06: failed to identify weakest input".to_owned())?;

    if product.class() != expected_class {
        return Err(format!(
            "GATE-LEMMA-06: combined class `{}` violates weakest-input-wins (expected `{expected_class}`, weakest input `{}`)",
            product.class(),
            expected_weakest.field_path
        ));
    }
    if product.weakest() != expected_weakest {
        return Err(format!(
            "GATE-LEMMA-06: combined weakest input `{}` disagrees with actual weakest input `{}`",
            product.weakest().field_path,
            expected_weakest.field_path
        ));
    }
    Ok(())
}

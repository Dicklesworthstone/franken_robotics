#![forbid(unsafe_code)]

//! Permitted doorway study runner for `frob-arena` (`RCB-07D`, `N34-07` Rule 11 `DOORWAY_SITES`).
//!
//! This module is the ONLY authorized site in `frob-arena` that may invoke `ClaimProduct::tested`
//! (with item-level `#[allow(deprecated)]`), minting `EvidenceClass::Tested` claims exclusively
//! from completed denominator-preserving [`Scorecard`](crate::scorecard::Scorecard) evaluations.
//!
//! Zero bare `f64` in public signatures (Rule L-6); zero `unsafe`; zero stdout/stderr (Rule L-7).

use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::hash_blob;

use crate::scorecard::Scorecard;

/// Completed study runner output pairing a denominator-preserving [`Scorecard`] with its
/// doorway-minted [`EvidenceClass::Tested`](frob_core::evidence::EvidenceClass::Tested) claim.
#[derive(Debug, Clone, PartialEq)]
pub struct StudyRunVerdict {
    pub scorecard: Scorecard,
    pub claim: ClaimProduct,
}

/// Mint a [`ClaimProduct`] at `EvidenceClass::Tested` for a completed `Scorecard` run.
///
/// Strictly confined to `crates/frob-arena/src/runner.rs` (`DOORWAY_SITES`).
#[allow(deprecated)]
#[must_use]
pub fn issue_tested_scorecard_claim(
    scorecard: Scorecard,
    tier: TierMeet,
    determinism: DetClass,
    conditions: FlagSet,
) -> StudyRunVerdict {
    let summary_bytes = format!(
        "scorecard:{}:rows={}:total={}:passed={}:infeasible={}",
        scorecard.battery_name,
        scorecard.rows.len(),
        scorecard.total_episodes,
        scorecard.total_passed,
        scorecard.total_infeasible,
    );
    let digest = hash_blob(summary_bytes.as_bytes());
    let claim = ClaimProduct::tested(
        ClaimKind::DesignComparison,
        InputRef::new(
            digest,
            format!("/arena/scorecard/{}", scorecard.battery_name),
        ),
        Scope::default(),
        tier,
        determinism,
        RealityScope::NoClaim,
        conditions,
    );
    StudyRunVerdict { scorecard, claim }
}

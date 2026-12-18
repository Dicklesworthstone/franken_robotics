#![deny(unsafe_code)]

//! Permitted doorway evidence-issuing module for `frob-lemma` (`RCB-07E`, `N34-07` Rule 11
//! `DOORWAY_SITES`).
//!
//! This module is the ONLY authorized site in `frob-lemma` that may invoke
//! `ClaimProduct::proof_certified` / `ClaimProduct::proof_proved` (with item-level
//! `#[allow(deprecated)]`) after an independent auditor (`frob-verify`) has accepted a
//! `WrittenBundle`. `frob-lemma` never imports `frob-cert` (`cert.writer-links-reader`).
//!
//! Zero bare `f64` in public signatures (Rule L-6); zero `unsafe`; zero stdout/stderr (Rule L-7).

use frob_core::auth::NoAuthorization;
use frob_core::evidence::{
    ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::Blake3;

/// Attestation returned by an external independent auditor (`frob-verify`) before issuing a claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditorAcceptAttestation {
    pub bundle_digest: Blake3,
    pub query_digest: Blake3,
    pub merkle_root: Blake3,
    pub auditor_version: String,
    pub equations_reviewed: bool,
}

/// Issued proof claim paired with static `NoAuthorization::VALUE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedProofClaim {
    pub bundle_digest: Blake3,
    pub claim: ClaimProduct,
    pub authorization: NoAuthorization,
}

/// Issue a `Certified` proof claim strictly from an accepted auditor attestation (`DOORWAY_SITES`).
#[allow(deprecated)]
#[must_use]
pub fn issue_certified_proof_claim(
    attestation: &AuditorAcceptAttestation,
    tier: TierMeet,
    determinism: DetClass,
    conditions: FlagSet,
) -> IssuedProofClaim {
    let claim = ClaimProduct::proof_certified(
        InputRef::new(
            attestation.bundle_digest,
            format!("/lemma/certified/{}", attestation.merkle_root.to_hex()),
        ),
        Scope::default(),
        tier,
        determinism,
        RealityScope::NoClaim,
        conditions,
    );
    IssuedProofClaim {
        bundle_digest: attestation.bundle_digest,
        claim,
        authorization: NoAuthorization::VALUE,
    }
}

/// Issue a `Proved` proof claim strictly when an auditor attestation also carries
/// `equations_reviewed == true` (`DOORWAY_SITES`). Falls back to `Certified` otherwise.
#[allow(deprecated)]
#[must_use]
pub fn issue_proved_proof_claim(
    attestation: &AuditorAcceptAttestation,
    tier: TierMeet,
    determinism: DetClass,
    conditions: FlagSet,
) -> IssuedProofClaim {
    if !attestation.equations_reviewed {
        return issue_certified_proof_claim(attestation, tier, determinism, conditions);
    }
    let claim = ClaimProduct::proof_proved(
        InputRef::new(
            attestation.bundle_digest,
            format!("/lemma/proved/{}", attestation.merkle_root.to_hex()),
        ),
        Scope::default(),
        tier,
        determinism,
        RealityScope::NoClaim,
        conditions,
    );
    IssuedProofClaim {
        bundle_digest: attestation.bundle_digest,
        claim,
        authorization: NoAuthorization::VALUE,
    }
}

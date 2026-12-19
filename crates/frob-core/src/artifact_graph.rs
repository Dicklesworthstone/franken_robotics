#![deny(unsafe_code)]

//! Proof-Carrying Artifact Graph & Formal Assurance Ladder Tiers A–E (`RCB-14`,
//! Lever M17, `§0.7` & `§0.11`).
//!
//! Determinism class D0; zero `unsafe`; zero `serde`; zero stdout/stderr (rule L-7).
//! Rejects promoting any artifact node to `TierD_OfflineVerifyFarkasSos` or
//! `TierE_LeanZeroSorry` without a cryptographically valid 64-hex offline verification
//! receipt hash!

use crate::auth::NoAuthorization;
use crate::canon::{self, CanonError, Canonical, CanonicalBytes, Value};

/// Five-rung Formal Assurance Ladder (`§0.11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AssuranceTier {
    TierAGolden,
    TierBPropertyMetamorphic,
    TierCScheduleDst,
    TierDOfflineVerifyFarkasSos,
    TierELeanZeroSorry,
}

impl AssuranceTier {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TierAGolden => "TierA_Golden",
            Self::TierBPropertyMetamorphic => "TierB_PropertyMetamorphic",
            Self::TierCScheduleDst => "TierC_ScheduleDST",
            Self::TierDOfflineVerifyFarkasSos => "TierD_OfflineVerifyFarkasSOS",
            Self::TierELeanZeroSorry => "TierE_LeanZeroSorry",
        }
    }

    /// Tiers D and E require a cryptographically valid 64-hex offline receipt hash.
    #[must_use]
    pub const fn requires_offline_receipt(self) -> bool {
        matches!(
            self,
            Self::TierDOfflineVerifyFarkasSos | Self::TierELeanZeroSorry
        )
    }
}

/// Reproducibility pack digests embedded in every [`ArtifactGraphNode`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReproPackRef {
    pub env_json_sha256: String,
    pub manifest_json_sha256: String,
    pub repro_lock_sha256: String,
}

impl ReproPackRef {
    pub fn validate(&self) -> Result<(), ArtifactGraphError> {
        for (field, val) in [
            ("env_json_sha256", self.env_json_sha256.as_str()),
            ("manifest_json_sha256", self.manifest_json_sha256.as_str()),
            ("repro_lock_sha256", self.repro_lock_sha256.as_str()),
        ] {
            if !is_hex_64(val) {
                return Err(ArtifactGraphError::InvalidDigest {
                    field,
                    observed: val.to_owned(),
                });
            }
        }
        Ok(())
    }
}

/// Content-addressed artifact node (`schema = "frob.artifact-node/1"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactGraphNode {
    pub schema: String,
    pub claim_id: String,
    pub evidence_id: String,
    pub policy_id: String,
    pub trace_id: String,
    pub receipt_hash: Option<String>,
    pub tier: AssuranceTier,
    pub repro_pack: ReproPackRef,
    pub no_auth: NoAuthorization,
}

/// Failure modes for artifact graph construction and tier promotion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtifactGraphError {
    EmptyField(&'static str),
    InvalidDigest {
        field: &'static str,
        observed: String,
    },
    UnverifiedTierPromotion {
        requested: AssuranceTier,
        detail: String,
    },
}

impl ArtifactGraphNode {
    pub const SCHEMA: &'static str = "frob.artifact-node/1";

    /// Construct and validate an artifact node, failing closed on missing offline receipts for Tiers D/E.
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        claim_id: impl Into<String>,
        evidence_id: impl Into<String>,
        policy_id: impl Into<String>,
        trace_id: impl Into<String>,
        receipt_hash: Option<String>,
        tier: AssuranceTier,
        repro_pack: ReproPackRef,
    ) -> Result<Self, ArtifactGraphError> {
        let claim_id = claim_id.into();
        let evidence_id = evidence_id.into();
        let policy_id = policy_id.into();
        let trace_id = trace_id.into();
        for (field, v) in [
            ("claim_id", claim_id.as_str()),
            ("evidence_id", evidence_id.as_str()),
            ("policy_id", policy_id.as_str()),
            ("trace_id", trace_id.as_str()),
        ] {
            if v.trim().is_empty() {
                return Err(ArtifactGraphError::EmptyField(field));
            }
        }
        repro_pack.validate()?;

        if let Some(ref rh) = receipt_hash
            && !is_hex_64(rh)
        {
            return Err(ArtifactGraphError::InvalidDigest {
                field: "receipt_hash",
                observed: rh.clone(),
            });
        }
        if tier.requires_offline_receipt() && receipt_hash.is_none() {
            return Err(ArtifactGraphError::UnverifiedTierPromotion {
                requested: tier,
                detail: format!(
                    "tier `{}` requires a matching 64-hex frob-verify / Lean offline receipt_hash",
                    tier.as_str()
                ),
            });
        }

        Ok(Self {
            schema: Self::SCHEMA.to_owned(),
            claim_id,
            evidence_id,
            policy_id,
            trace_id,
            receipt_hash,
            tier,
            repro_pack,
            no_auth: NoAuthorization::new(),
        })
    }

    /// Attempt to promote `self` to `target_tier`, requiring a valid 64-hex offline receipt for Tiers D/E.
    pub fn promote_tier(
        &mut self,
        target_tier: AssuranceTier,
        offline_receipt_hash: Option<String>,
    ) -> Result<(), ArtifactGraphError> {
        if target_tier < self.tier {
            return Err(ArtifactGraphError::UnverifiedTierPromotion {
                requested: target_tier,
                detail: format!(
                    "cannot demote via promote_tier from {} to {}",
                    self.tier.as_str(),
                    target_tier.as_str()
                ),
            });
        }
        if target_tier > self.tier && target_tier.requires_offline_receipt() {
            let Some(ref fresh_rh) = offline_receipt_hash else {
                return Err(ArtifactGraphError::UnverifiedTierPromotion {
                    requested: target_tier,
                    detail: format!(
                        "cannot promote from `{}` to `{}` without a fresh 64-hex offline verification receipt",
                        self.tier.as_str(),
                        target_tier.as_str()
                    ),
                });
            };
            if self.tier.requires_offline_receipt()
                && self.receipt_hash.as_deref() == Some(fresh_rh.as_str())
            {
                return Err(ArtifactGraphError::UnverifiedTierPromotion {
                    requested: target_tier,
                    detail: format!(
                        "cannot reuse `{}` receipt to promote to `{}`",
                        self.tier.as_str(),
                        target_tier.as_str()
                    ),
                });
            }
        }
        let next_receipt = offline_receipt_hash.or_else(|| self.receipt_hash.clone());
        if let Some(ref rh) = next_receipt
            && !is_hex_64(rh)
        {
            return Err(ArtifactGraphError::InvalidDigest {
                field: "receipt_hash",
                observed: rh.clone(),
            });
        }
        if target_tier.requires_offline_receipt() && next_receipt.is_none() {
            return Err(ArtifactGraphError::UnverifiedTierPromotion {
                requested: target_tier,
                detail: format!(
                    "cannot promote to `{}` without a 64-hex offline verification receipt",
                    target_tier.as_str()
                ),
            });
        }
        self.tier = target_tier;
        self.receipt_hash = next_receipt;
        Ok(())
    }

    /// Canonical D0 JSON bytes (`frob.artifact-node/1`).
    pub fn to_canonical_bytes(&self) -> Result<CanonicalBytes, CanonError> {
        canon::to_canonical(self)
    }

    /// Domain-separated 64-hex BLAKE3 node digest.
    pub fn node_digest_hex(&self) -> Result<String, CanonError> {
        let bytes = self.to_canonical_bytes()?;
        let mut pre = Vec::with_capacity(Self::SCHEMA.len() + 1 + bytes.as_bytes().len());
        pre.extend_from_slice(Self::SCHEMA.as_bytes());
        pre.push(0);
        pre.extend_from_slice(bytes.as_bytes());
        Ok(hex_32(fs_blake3::hash_bytes(&pre).as_bytes()))
    }
}

impl Canonical for ArtifactGraphNode {
    fn write(&self, value: Value<'_>) -> Result<(), CanonError> {
        value.object(|o| {
            o.str("schema", Self::SCHEMA)?;
            o.str("claim_id", &self.claim_id)?;
            o.str("evidence_id", &self.evidence_id)?;
            o.str("policy_id", &self.policy_id)?;
            o.str("trace_id", &self.trace_id)?;
            match &self.receipt_hash {
                Some(rh) => o.str("receipt_hash", rh)?,
                None => o.null("receipt_hash")?,
            }
            o.str("tier", self.tier.as_str())?;
            o.object("repro_pack", |rp| {
                rp.str("env_json_sha256", &self.repro_pack.env_json_sha256)?;
                rp.str(
                    "manifest_json_sha256",
                    &self.repro_pack.manifest_json_sha256,
                )?;
                rp.str("repro_lock_sha256", &self.repro_pack.repro_lock_sha256)
            })?;
            o.bool(
                "execution_authorized",
                self.no_auth.execution_authorized.as_bool(),
            )?;
            o.bool(
                "hardware_safety_signoff",
                self.no_auth.hardware_safety_signoff.as_bool(),
            )?;
            o.bool(
                "sim_to_real_certified",
                self.no_auth.sim_to_real_certified.as_bool(),
            )
        })
    }
}

fn is_hex_64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn hex_32(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(HEX[usize::from(b >> 4)] as char);
        out.push(HEX[usize::from(b & 0x0f)] as char);
    }
    out
}

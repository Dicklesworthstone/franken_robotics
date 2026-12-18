#![deny(unsafe_code)]

//! Unified Chronicle provenance receipts for the 19 Frontier verbs (`weights.*` + `wm.*`)
//! and Layer-0 harvested `AU-03` + `kitchen-safety-labels/3` bridges (`RCB-12`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr printing (rule L-7).

use frob_core::auth::NoAuthorization;
use frob_core::canon::{CanonError, Canonical, CanonicalBytes, Value, to_canonical};
use frob_core::envelope_escrow::EnvelopeClass;
use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::{Blake3, hash_blob};

pub use frob_core::blame::{CausalBlameRecord, PairedBootstrapResult, paired_bootstrap};
pub use frob_core::hindsight::{HindsightRing, PersistentUnionFind, UnionFindCheckpoint};
pub use frob_core::safety_labels::{
    BodyRegion, SAFETY_LABEL_SPEC_B3, SAFETY_LABEL_SPEC_ID, SafetyObservation, SafetyTickVerdict,
    grade_safety_observation, verify_pinned_spec_digest,
};
pub use frob_core::shrinker::{
    ShrinkBudget, ShrinkError, ShrinkResult, ShrinkVerdict, shrink_sequence,
};

/// Schema identifier for Frontier Chronicle provenance receipts.
pub const FRONTIER_RECEIPT_SCHEMA: &str = "frob.chronicle.frontier-receipt/1";

/// Maximum permitted tools per MCP cluster (`README.md` §Surface, `RCB-12` AC3).
pub const MAX_FRONTIER_MCP_TOOLS_PER_CLUSTER: usize = 7;

/// All 9 `weights.*` Frontier verbs registered in `registries/verbs.toml`.
pub const FRONTIER_WEIGHTS_VERBS: [&str; 9] = [
    "weights.inspect",
    "weights.diff",
    "weights.xray",
    "weights.dormant",
    "weights.patch",
    "weights.compose",
    "weights.bisect",
    "weights.eval",
    "weights.promote",
];

/// All 10 `wm.*` Frontier verbs registered in `registries/verbs.toml`.
pub const FRONTIER_WM_VERBS: [&str; 10] = [
    "wm.load",
    "wm.infer",
    "wm.audit-physics",
    "wm.probe-latent",
    "wm.dream-vs-referee",
    "wm.decode-check",
    "wm.rollout",
    "wm.head-refine",
    "wm.export-audit",
    "wm.render-set",
];

/// Canonical `<= 7`-tool MCP cluster partition covering all 19 Frontier verbs.
pub const FRONTIER_MCP_CLUSTERS: [(&str, &[&str]); 4] = [
    (
        "weights-read",
        &[
            "weights.inspect",
            "weights.diff",
            "weights.xray",
            "weights.dormant",
        ],
    ),
    (
        "weights-edit",
        &[
            "weights.patch",
            "weights.compose",
            "weights.bisect",
            "weights.eval",
            "weights.promote",
        ],
    ),
    (
        "wm-runtime",
        &[
            "wm.load",
            "wm.infer",
            "wm.probe-latent",
            "wm.rollout",
            "wm.head-refine",
        ],
    ),
    (
        "wm-audit",
        &[
            "wm.audit-physics",
            "wm.dream-vs-referee",
            "wm.decode-check",
            "wm.export-audit",
            "wm.render-set",
        ],
    ),
];

/// Structured refusal returned when minting a Frontier Chronicle provenance receipt fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrontierReceiptError {
    UnknownFrontierVerb {
        verb: String,
    },
    MissingIdempotencyKey {
        verb: String,
    },
    EnvelopeApprovalRequired {
        verb: String,
        class: EnvelopeClass,
        code: &'static str,
    },
    CanonicalEncoding(String),
}

/// Returns `true` iff `verb` is one of the 19 registered Frontier verbs (`weights.*` / `wm.*`).
#[must_use]
pub fn is_frontier_verb(verb: &str) -> bool {
    FRONTIER_WEIGHTS_VERBS.contains(&verb) || FRONTIER_WM_VERBS.contains(&verb)
}

/// Returns `true` iff `verb` is a mutating/run Frontier verb requiring `--key` (Convention 5).
///
/// Matches `registries/verbs.toml`: every `weights.*` / `wm.*` verb except the two `read`
/// verbs (`weights.inspect`, `weights.diff`) has `kind` in `{run, mutate}` with
/// `key_optional = false`.
#[must_use]
pub fn requires_idempotency_key(verb: &str) -> bool {
    is_frontier_verb(verb) && !matches!(verb, "weights.inspect" | "weights.diff")
}

/// Durable Frontier provenance receipt honoring `--key` (C5), `--envelope-scope` (C14),
/// and `ClaimProduct` / `NoAuthorization` envelopes (`RCB-12` AC2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontierReceipt {
    pub schema: String,
    pub verb: String,
    pub principal: String,
    pub idempotency_key: String,
    pub request_key_digest: String,
    pub envelope_scope: EnvelopeClass,
    pub input_digest: Blake3,
    pub output_digest: Blake3,
    pub claim_kind: ClaimKind,
    pub det_class: DetClass,
    pub reality_scope: RealityScope,
    pub no_auth: NoAuthorization,
    pub safety_spec_b3: String,
}

impl FrontierReceipt {
    /// Construct and validate a Frontier provenance receipt, failing closed on:
    /// - unregistered verb,
    /// - missing `--key` on run/mutating verbs (C5),
    /// - `E1..E3` envelope scope without explicit approval (`FROB-REF-704`, C14).
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        verb: &str,
        principal: &str,
        idempotency_key: Option<&str>,
        envelope_scope: EnvelopeClass,
        envelope_approved: bool,
        input_bytes: &[u8],
        output_bytes: &[u8],
    ) -> Result<Self, FrontierReceiptError> {
        if !is_frontier_verb(verb) {
            return Err(FrontierReceiptError::UnknownFrontierVerb {
                verb: verb.to_owned(),
            });
        }
        let key_str = idempotency_key.unwrap_or("").trim();
        if requires_idempotency_key(verb) && key_str.is_empty() {
            return Err(FrontierReceiptError::MissingIdempotencyKey {
                verb: verb.to_owned(),
            });
        }
        if envelope_scope > EnvelopeClass::E0 && !envelope_approved {
            return Err(FrontierReceiptError::EnvelopeApprovalRequired {
                verb: verb.to_owned(),
                class: envelope_scope,
                code: "FROB-REF-704",
            });
        }

        let input_digest = hash_blob(input_bytes);
        let output_digest = hash_blob(output_bytes);
        struct KeyTuple<'a>(&'a str, &'a str, &'a str);
        impl Canonical for KeyTuple<'_> {
            fn write(&self, value: Value<'_>) -> Result<(), CanonError> {
                value.array(|a| {
                    a.push_str(self.0);
                    a.push_str(self.1);
                    a.push_str(self.2);
                    Ok(())
                })
            }
        }
        let req_material = to_canonical(&KeyTuple(principal, verb, key_str))
            .map_err(|e| FrontierReceiptError::CanonicalEncoding(e.to_string()))?;
        let request_key_digest = hash_blob(req_material.as_bytes()).to_hex();

        Ok(Self {
            schema: FRONTIER_RECEIPT_SCHEMA.to_owned(),
            verb: verb.to_owned(),
            principal: principal.to_owned(),
            idempotency_key: key_str.to_owned(),
            request_key_digest,
            envelope_scope,
            input_digest,
            output_digest,
            claim_kind: ClaimKind::Parity,
            det_class: DetClass::D0Exact,
            reality_scope: RealityScope::NoClaim,
            no_auth: NoAuthorization::VALUE,
            safety_spec_b3: SAFETY_LABEL_SPEC_B3.to_owned(),
        })
    }

    /// Build the corresponding `frob_core::evidence::ClaimProduct` leaf bound to this receipt.
    #[must_use]
    pub fn claim_product(&self) -> ClaimProduct {
        ClaimProduct::estimated(
            self.claim_kind,
            InputRef::new(self.input_digest, format!("/frontier/{}", self.verb)),
            Scope::default(),
            TierMeet::Static,
            self.det_class,
            self.reality_scope.clone(),
            FlagSet::new(),
        )
    }

    /// Encode to canonical JSON bytes (`frob_core::canon`).
    pub fn to_canonical_bytes(&self) -> Result<CanonicalBytes, FrontierReceiptError> {
        to_canonical(self).map_err(|e| FrontierReceiptError::CanonicalEncoding(e.to_string()))
    }

    /// Content-addressed BLAKE3 digest of this canonical receipt.
    pub fn digest(&self) -> Result<Blake3, FrontierReceiptError> {
        Ok(hash_blob(self.to_canonical_bytes()?.as_bytes()))
    }
}

impl Canonical for FrontierReceipt {
    fn write(&self, value: Value<'_>) -> Result<(), CanonError> {
        value.object(|o| {
            o.str("schema", &self.schema)?;
            o.str("verb", &self.verb)?;
            o.str("principal", &self.principal)?;
            o.str("idempotency_key", &self.idempotency_key)?;
            o.str("request_key_digest", &self.request_key_digest)?;
            o.str("envelope_scope", self.envelope_scope.as_str())?;
            o.str("input_digest", &self.input_digest.to_hex())?;
            o.str("output_digest", &self.output_digest.to_hex())?;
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
            )?;
            o.str("safety_spec_b3", &self.safety_spec_b3)
        })
    }
}

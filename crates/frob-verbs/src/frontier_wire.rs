#![deny(unsafe_code)]

//! Unified Frontier verb provenance & `ClaimProduct` wiring for all 19 `weights.*` / `wm.*`
//! verbs (`RCB-12`), honoring `UBR-03` (zero unconditional `frob-chronicle`/`frob-fsim` link)
//! and `<= 7`-tool MCP cluster caps.
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr (rule L-7).

use frob_core::auth::NoAuthorization;
use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::{Blake3, hash_blob};

/// Maximum permitted tools in any single MCP cluster (`RCB-12`, `RCB-13`).
pub const MAX_MCP_TOOLS_PER_CLUSTER: usize = 7;

/// All 9 `weights.*` Frontier verbs wired into Chronicle provenance.
pub const WEIGHTS_VERBS: [&str; 9] = [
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

/// All 10 `wm.*` Frontier verbs wired into Chronicle provenance.
pub const WM_VERBS: [&str; 10] = [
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

/// Bounded `<= 7`-tool MCP cluster map covering all 19 Frontier verbs.
pub const FRONTIER_CLUSTERS: [(&str, &[&str]); 4] = [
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

/// Canonical provenance envelope attached to every Frontier verb invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontierVerbWireReceipt {
    pub verb: String,
    pub cluster: &'static str,
    pub idempotency_key: String,
    pub model_id: String,
    pub seed: u64,
    pub payload_digest: Blake3,
    pub claim: ClaimProduct,
    pub authorization: NoAuthorization,
}

/// Resolve the bounded MCP cluster name for a Frontier verb, returning `None` if unknown.
#[must_use]
pub fn cluster_for_frontier_verb(verb: &str) -> Option<&'static str> {
    for &(cluster, members) in &FRONTIER_CLUSTERS {
        if members.contains(&verb) {
            return Some(cluster);
        }
    }
    None
}

/// True iff `verb` is one of the 19 registered Frontier (`weights.*` / `wm.*`) verbs.
#[must_use]
pub fn is_frontier_verb(verb: &str) -> bool {
    WEIGHTS_VERBS.contains(&verb) || WM_VERBS.contains(&verb)
}

/// Construct a deterministic `FrontierVerbWireReceipt` carrying an `Estimated` `ClaimProduct`,
/// `RealityScope::NoClaim`, and static `NoAuthorization::VALUE`.
#[must_use]
pub fn wire_frontier_verb_provenance(
    verb: &str,
    idempotency_key: &str,
    model_id: &str,
    seed: u64,
    payload_bytes: &[u8],
) -> Option<FrontierVerbWireReceipt> {
    let cluster = cluster_for_frontier_verb(verb)?;
    let digest = hash_blob(payload_bytes);
    let claim = ClaimProduct::estimated(
        ClaimKind::Fidelity,
        InputRef::new(digest, format!("/frontier/{verb}")),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    Some(FrontierVerbWireReceipt {
        verb: verb.to_owned(),
        cluster,
        idempotency_key: idempotency_key.to_owned(),
        model_id: model_id.to_owned(),
        seed,
        payload_digest: digest,
        claim,
        authorization: NoAuthorization::VALUE,
    })
}

/// Verify that all 4 Frontier clusters obey `<= 7` tools/cluster and partition all 19 verbs exactly.
#[must_use]
pub fn verify_frontier_cluster_partition() -> bool {
    let mut count = 0usize;
    for &(_name, members) in &FRONTIER_CLUSTERS {
        if members.len() > MAX_MCP_TOOLS_PER_CLUSTER {
            return false;
        }
        count += members.len();
    }
    count == WEIGHTS_VERBS.len() + WM_VERBS.len()
        && WEIGHTS_VERBS
            .iter()
            .chain(WM_VERBS.iter())
            .all(|v| cluster_for_frontier_verb(v).is_some())
}

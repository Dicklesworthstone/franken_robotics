#![forbid(unsafe_code)]

//! Bounded `<= 7`-tool MCP clusters exposing all 19 Frontier `weights.*` (9) and `wm.*` (10)
//! verbs (`RCB-12`, `RCB-13`), aligned directly with `frob_verbs::frontier_wire`.

use frob_verbs::frontier_wire::{
    FRONTIER_CLUSTERS, FrontierVerbWireReceipt, wire_frontier_verb_provenance,
};

use super::McpCluster;

/// Four bounded `<= 7`-tool MCP clusters partitioning all 19 Frontier verbs.
pub const WEIGHTS_WM_CLUSTERS: [McpCluster; 4] = [
    McpCluster {
        name: FRONTIER_CLUSTERS[0].0,
        purpose: "Inspect, diff, x-ray, and detect dormant parameters in policy weights",
        verbs: FRONTIER_CLUSTERS[0].1,
    },
    McpCluster {
        name: FRONTIER_CLUSTERS[1].0,
        purpose: "Patch, compose, bisect, evaluate, and promote policy weights",
        verbs: FRONTIER_CLUSTERS[1].1,
    },
    McpCluster {
        name: FRONTIER_CLUSTERS[2].0,
        purpose: "Load world models, run inference, probe latents, roll out, and refine heads",
        verbs: FRONTIER_CLUSTERS[2].1,
    },
    McpCluster {
        name: FRONTIER_CLUSTERS[3].0,
        purpose: "Audit world-model physics, dream-vs-referee parity, decoding, export, and render",
        verbs: FRONTIER_CLUSTERS[3].1,
    },
];

/// Dispatch provenance wiring for any of the 19 Frontier `weights.*` / `wm.*` MCP tools.
#[must_use]
pub fn record_frontier_mcp_call(
    verb: &str,
    idempotency_key: &str,
    model_id: &str,
    seed: u64,
    payload_bytes: &[u8],
) -> Option<FrontierVerbWireReceipt> {
    wire_frontier_verb_provenance(verb, idempotency_key, model_id, seed, payload_bytes)
}

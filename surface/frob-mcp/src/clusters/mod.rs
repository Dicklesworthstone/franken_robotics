#![forbid(unsafe_code)]

//! Bounded `<= 7`-tool MCP task cluster definitions (`RCB-05A`, `RCB-12`, `RCB-13`).

pub mod weights_wm;

use std::collections::BTreeSet;
use std::fmt;

use frob_verbs::registry::{MAX_TOOLS_PER_TASK_CLUSTER, VerbEntry, lookup, tool_name};

/// One bounded MCP task cluster (`tools.len() <= MAX_TOOLS_PER_TASK_CLUSTER == 7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpCluster {
    pub name: &'static str,
    pub purpose: &'static str,
    pub verbs: &'static [&'static str],
}

/// Structured validation error for MCP cluster cap or registry parity violations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClusterError {
    ExceedsCap {
        cluster: String,
        tool_count: usize,
        max_allowed: usize,
    },
    UnregisteredVerb {
        cluster: String,
        verb: String,
    },
    DuplicateTool {
        cluster: String,
        tool: String,
    },
    EmptyCluster {
        cluster: String,
    },
}

impl fmt::Display for ClusterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ExceedsCap {
                cluster,
                tool_count,
                max_allowed,
            } => write!(
                f,
                "MCP cluster `{cluster}` has {tool_count} tools, exceeding hard cap {max_allowed}"
            ),
            Self::UnregisteredVerb { cluster, verb } => {
                write!(
                    f,
                    "MCP cluster `{cluster}` names unregistered verb `{verb}`"
                )
            }
            Self::DuplicateTool { cluster, tool } => {
                write!(
                    f,
                    "MCP cluster `{cluster}` declares duplicate tool `{tool}`"
                )
            }
            Self::EmptyCluster { cluster } => {
                write!(f, "MCP cluster `{cluster}` cannot be empty")
            }
        }
    }
}

impl std::error::Error for ClusterError {}

/// Operator cluster (`<= 7` tools, all 4 M0 operator verbs in `registries/verbs.toml`).
pub const OPERATOR_CLUSTER: McpCluster = McpCluster {
    name: "operator",
    purpose: "Workbench health, capability discovery, agent guide, and schema lookup",
    verbs: &["doctor", "capabilities", "robot-docs", "schema"],
};

/// Session lifecycle cluster (`<= 7` tools, all 4 M0 session verbs in `registries/verbs.toml`).
pub const SESSION_CLUSTER: McpCluster = McpCluster {
    name: "session",
    purpose: "Open, focus, inspect, and close scoped workbench sessions",
    verbs: &[
        "session.open",
        "session.focus",
        "session.show",
        "session.close",
    ],
};

/// Simulation cluster (`<= 7` tools, all 3 registered `sim.*` verbs in `registries/verbs.toml`).
pub const M1_DESIGN_SIM_CLUSTER: McpCluster = McpCluster {
    name: "sim",
    purpose: "Simulation execution, replay, and cost estimation",
    verbs: &["sim.run", "sim.replay", "sim.estimate"],
};

/// Control cluster (`<= 7` tools, all registered `control.*` verbs in `registries/verbs.toml`).
pub const CONTROL_CLUSTER: McpCluster = McpCluster {
    name: "control",
    purpose: "Control inspection and physical symmetry checks",
    verbs: &["control.show", "control.symmetry"],
};

/// Evaluation cluster (`<= 7` tools, all registered `eval.*` verbs in `registries/verbs.toml`).
pub const EVAL_CLUSTER: McpCluster = McpCluster {
    name: "eval",
    purpose: "Evaluation batteries and cross-tier rank-agreement studies",
    verbs: &["eval.run", "eval.rank-agreement"],
};

/// All canonical MCP clusters registered by `surface/frob-mcp`.
#[must_use]
pub fn all_clusters() -> Vec<McpCluster> {
    let mut out = vec![
        OPERATOR_CLUSTER,
        SESSION_CLUSTER,
        M1_DESIGN_SIM_CLUSTER,
        CONTROL_CLUSTER,
        EVAL_CLUSTER,
    ];
    out.extend_from_slice(&weights_wm::WEIGHTS_WM_CLUSTERS);
    out
}

/// Validate a cluster slice against the hard `<= 7` tool cap and `frob_verbs::registry::VERBS`.
pub fn validate_clusters(
    clusters: &[McpCluster],
) -> Result<Vec<(String, &'static VerbEntry)>, ClusterError> {
    let mut resolved = Vec::new();
    for cluster in clusters {
        if cluster.verbs.is_empty() {
            return Err(ClusterError::EmptyCluster {
                cluster: cluster.name.to_owned(),
            });
        }
        if cluster.verbs.len() > MAX_TOOLS_PER_TASK_CLUSTER {
            return Err(ClusterError::ExceedsCap {
                cluster: cluster.name.to_owned(),
                tool_count: cluster.verbs.len(),
                max_allowed: MAX_TOOLS_PER_TASK_CLUSTER,
            });
        }
        let mut seen = BTreeSet::new();
        for &verb in cluster.verbs {
            let entry = lookup(verb).ok_or_else(|| ClusterError::UnregisteredVerb {
                cluster: cluster.name.to_owned(),
                verb: verb.to_owned(),
            })?;
            let mcp_tool = tool_name(entry.name);
            if !seen.insert(mcp_tool.clone()) {
                return Err(ClusterError::DuplicateTool {
                    cluster: cluster.name.to_owned(),
                    tool: mcp_tool,
                });
            }
            resolved.push((mcp_tool, entry));
        }
    }
    Ok(resolved)
}

#![forbid(unsafe_code)]

//! Bounded `<= 7`-tool MCP task cluster definitions (`RCB-05A`, `RCB-12`, `RCB-13`).

pub mod weights_wm;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use frob_verbs::registry::{MAX_TOOLS_PER_TASK_CLUSTER, VERBS, VerbEntry, lookup, tool_name};

/// One bounded MCP task cluster (`tools.len() <= MAX_TOOLS_PER_TASK_CLUSTER == 7`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpCluster {
    pub name: Cow<'static, str>,
    pub purpose: Cow<'static, str>,
    pub verbs: Cow<'static, [&'static str]>,
}

impl McpCluster {
    /// Construct a compile-time static MCP cluster definition.
    #[must_use]
    pub const fn static_cluster(
        name: &'static str,
        purpose: &'static str,
        verbs: &'static [&'static str],
    ) -> Self {
        Self {
            name: Cow::Borrowed(name),
            purpose: Cow::Borrowed(purpose),
            verbs: Cow::Borrowed(verbs),
        }
    }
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
pub const OPERATOR_CLUSTER: McpCluster = McpCluster::static_cluster(
    "operator",
    "Workbench health, capability discovery, agent guide, and schema lookup",
    &["doctor", "capabilities", "robot-docs", "schema"],
);

/// Session lifecycle cluster (`<= 7` tools, all 4 M0 session verbs in `registries/verbs.toml`).
pub const SESSION_CLUSTER: McpCluster = McpCluster::static_cluster(
    "session",
    "Open, focus, inspect, and close scoped workbench sessions",
    &[
        "session.open",
        "session.focus",
        "session.show",
        "session.close",
    ],
);

/// Simulation cluster (`<= 7` tools, all 3 registered `sim.*` verbs in `registries/verbs.toml`).
pub const M1_DESIGN_SIM_CLUSTER: McpCluster = McpCluster::static_cluster(
    "sim",
    "Simulation execution, replay, and cost estimation",
    &["sim.run", "sim.replay", "sim.estimate"],
);

/// All canonical MCP clusters registered by `surface/frob-mcp`.
///
/// Curated static clusters (`operator`, `session`, `sim`, and the 4 `weights.*`/`wm.*` Frontier
/// clusters) come first; every remaining verb in `frob_verbs::registry::VERBS` is grouped by its
/// authoritative registry `cluster` and deterministically chunked to `<= MAX_TOOLS_PER_TASK_CLUSTER`
/// (7) tools with unique cluster names so MCP parity never drifts when new `VERBS-*` rows land.
#[must_use]
pub fn all_clusters() -> Vec<McpCluster> {
    let mut out = vec![OPERATOR_CLUSTER, SESSION_CLUSTER, M1_DESIGN_SIM_CLUSTER];
    out.extend(weights_wm::WEIGHTS_WM_CLUSTERS.iter().cloned());

    let mut used_names: BTreeSet<String> = out.iter().map(|c| c.name.as_ref().to_owned()).collect();
    let mut covered: BTreeSet<&'static str> = BTreeSet::new();
    for cluster in &out {
        for &verb in cluster.verbs.as_ref() {
            covered.insert(verb);
        }
    }

    let mut by_cluster: BTreeMap<&'static str, Vec<&'static str>> = BTreeMap::new();
    for entry in &VERBS {
        if !covered.contains(entry.name) {
            by_cluster
                .entry(entry.cluster)
                .or_default()
                .push(entry.name);
        }
    }

    for (cluster_name, verbs) in by_cluster {
        let total_chunks = verbs.len().div_ceil(MAX_TOOLS_PER_TASK_CLUSTER);
        let name_taken = used_names.contains(cluster_name);
        for (idx, chunk) in verbs.chunks(MAX_TOOLS_PER_TASK_CLUSTER).enumerate() {
            let candidate = if total_chunks == 1 && !name_taken {
                Cow::Borrowed(cluster_name)
            } else {
                let mut suffix = if name_taken { idx + 2 } else { idx + 1 };
                let mut cand = format!("{cluster_name}-{suffix}");
                while used_names.contains(&cand) {
                    suffix += 1;
                    cand = format!("{cluster_name}-{suffix}");
                }
                Cow::Owned(cand)
            };
            used_names.insert(candidate.as_ref().to_owned());
            let purpose = match cluster_name {
                "control" => Cow::Borrowed("Control inspection and physical symmetry checks"),
                "eval" => {
                    Cow::Borrowed("Evaluation batteries and cross-tier rank-agreement studies")
                }
                "analyze" => Cow::Borrowed("Static mechanical and observed symmetry analysis"),
                "train" => Cow::Borrowed("Policy training admission and run lifecycle"),
                _ => Cow::Owned(format!(
                    "Registered `{cluster_name}` workbench verbs ({} tools, <= {} cap)",
                    chunk.len(),
                    MAX_TOOLS_PER_TASK_CLUSTER
                )),
            };
            out.push(McpCluster {
                name: candidate,
                purpose,
                verbs: Cow::Owned(chunk.to_vec()),
            });
        }
    }
    out
}

/// Validate a cluster slice against the hard `<= 7` tool cap, global uniqueness, and
/// `frob_verbs::registry::VERBS`.
pub fn validate_clusters(
    clusters: &[McpCluster],
) -> Result<Vec<(String, &'static VerbEntry)>, ClusterError> {
    let mut resolved = Vec::new();
    let mut seen_global = BTreeSet::new();
    for cluster in clusters {
        if cluster.verbs.is_empty() {
            return Err(ClusterError::EmptyCluster {
                cluster: cluster.name.as_ref().to_owned(),
            });
        }
        if cluster.verbs.len() > MAX_TOOLS_PER_TASK_CLUSTER {
            return Err(ClusterError::ExceedsCap {
                cluster: cluster.name.as_ref().to_owned(),
                tool_count: cluster.verbs.len(),
                max_allowed: MAX_TOOLS_PER_TASK_CLUSTER,
            });
        }
        for &verb in cluster.verbs.as_ref() {
            let entry = lookup(verb).ok_or_else(|| ClusterError::UnregisteredVerb {
                cluster: cluster.name.as_ref().to_owned(),
                verb: verb.to_owned(),
            })?;
            let mcp_tool = tool_name(entry.name);
            if !seen_global.insert(mcp_tool.clone()) {
                return Err(ClusterError::DuplicateTool {
                    cluster: cluster.name.as_ref().to_owned(),
                    tool: mcp_tool,
                });
            }
            resolved.push((mcp_tool, entry));
        }
    }
    Ok(resolved)
}

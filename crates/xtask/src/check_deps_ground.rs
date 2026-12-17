#![deny(unsafe_code)]

//! `xtask check-deps` file-in, file-out firewall for `frob-ground`
//! (`N30a-01`, §30.1, §30.3 `ADR-GROUND-01`, §30.20 `INV-GROUND-07`).
//!
//! Enforces two rules over the core workspace whenever `frob-ground` is present:
//! 1. `INV-GROUND-07.io-crate`: `frob-ground`'s resolved dependency graph
//!    (default and `--all-features`, plus declared optional/feature-gated direct
//!    dependencies) must contain zero crates or crate+feature combinations from
//!    `registries/deny/ground-io.toml` (serial, USB, CAN, EtherCAT, Bluetooth,
//!    raw sockets, HTTP clients, middleware). Findings name the denied crate and
//!    the dependency/feature path that pulls it in.
//! 2. `INV-GROUND-07.io-source`: Rust sources under `crates/frob-ground/src` and
//!    `crates/frob-ground/tests` must contain zero uses of `std::net`,
//!    `std::os::unix::net`, or `std::process::Command` (comment- and
//!    string-literal-aware scan). Findings name the workspace-relative file and
//!    1-based line number.
//!
//! Reports structured `facts.ground_firewall` in `check-deps --json` including
//! `denied_crate_count`, `denied_source_count`, `deny_list_entries`, and the
//! canonical BLAKE3 `deny_list_digest`.
//!
//! Determinism class D0: findings and facts are sorted deterministically;
//! zero `unsafe`; prints nothing (rule L-7); reads TOML strictly through
//! `frob_core::registry::toml`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Fields, Value};

use crate::crate_map::Finding;
use crate::metadata::{PackageMeta, ResolvedWorkspace, normalize_rel_path};
use crate::report::FactValue;

/// Crate governed by the Ground file-in/file-out firewall (`INV-GROUND-07`).
pub const GROUND_CRATE_NAME: &str = "frob-ground";

/// Repository-relative path to the Ground I/O denylist (`N30a-01`).
pub const GROUND_IO_DENY_REL: &str = "registries/deny/ground-io.toml";

/// Expected `schema` header in `registries/deny/ground-io.toml`.
pub const GROUND_IO_DENY_SCHEMA: &str = "frob.deny.ground-io/1";

/// Rule identifier for a denied I/O crate or crate+feature in `frob-ground`'s
/// resolved dependency graph (`INV-GROUND-07`, `N30a-01`).
pub const RULE_GROUND_IO_CRATE: &str = "INV-GROUND-07.io-crate";

/// Rule identifier for a denied `std::net`, `std::os::unix::net`, or
/// `std::process::Command` use in `crates/frob-ground/{src,tests}` (`INV-GROUND-07`, `N30a-01`).
pub const RULE_GROUND_IO_SOURCE: &str = "INV-GROUND-07.io-source";

/// All Ground firewall rule identifiers registered in `check_deps::OWNED_RULES`.
pub const GROUND_FIREWALL_RULES: &[&str] = &[RULE_GROUND_IO_CRATE, RULE_GROUND_IO_SOURCE];

/// One `[[deny]]` entry parsed from `registries/deny/ground-io.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroundDenyEntry {
    /// Exact crate name or trailing `*` prefix pattern (e.g. `"serialport"`).
    pub crate_pattern: String,
    /// Optional Cargo feature name (e.g. `"net"` on `"tokio"`). When `None`,
    /// any presence of the crate is denied.
    pub feature: Option<String>,
    /// Functional I/O category (`serial`, `can`, `usb`, `ethercat`, `bluetooth`, `socket`, `http-client`).
    pub category: String,
    /// Rationale for denying the crate in `frob-ground`.
    pub reason: String,
}

impl GroundDenyEntry {
    /// Returns true if `pkg_name` matches `self.crate_pattern` (exact or trailing `*` prefix).
    #[must_use]
    pub fn matches_crate(&self, pkg_name: &str) -> bool {
        if let Some(prefix) = self.crate_pattern.strip_suffix('*') {
            pkg_name.starts_with(prefix)
        } else {
            pkg_name == self.crate_pattern
        }
    }
}

/// Parsed `registries/deny/ground-io.toml` denylist and its canonical BLAKE3 digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroundIoDenyList {
    pub schema: String,
    pub invariant: String,
    pub target_crate: String,
    pub entries: Vec<GroundDenyEntry>,
    pub digest: String,
}

/// Error loading or validating `registries/deny/ground-io.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroundDenyLoadError {
    pub message: String,
}

impl GroundDenyLoadError {
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for GroundDenyLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for GroundDenyLoadError {}

/// Load and strictly validate `registries/deny/ground-io.toml` from `path`.
pub fn load_ground_io_deny_list(path: &Path) -> Result<GroundIoDenyList, GroundDenyLoadError> {
    let bytes = fs::read(path).map_err(|e| {
        GroundDenyLoadError::new(format!("failed to read `{}`: {e}", path.display()))
    })?;
    parse_ground_io_deny_list_bytes(&bytes, &path.display().to_string())
}

/// Strictly parse and validate `registries/deny/ground-io.toml` bytes using
/// `frob_core::registry::toml` (D0; zero I/O).
pub fn parse_ground_io_deny_list_bytes(
    bytes: &[u8],
    source_label: &str,
) -> Result<GroundIoDenyList, GroundDenyLoadError> {
    let digest = format!("blake3:{}", hash_blob(bytes).to_hex());
    let root = toml::parse(bytes)
        .map_err(|e| GroundDenyLoadError::new(format!("{source_label}: TOML parse error: {e}")))?;

    let mut top = Fields::new(root, source_label);
    let raw_schema = top
        .opt_str("schema")
        .map_err(|e| GroundDenyLoadError::new(format!("{source_label}: {e}")))?;
    let raw_invariant = top
        .opt_str("invariant")
        .map_err(|e| GroundDenyLoadError::new(format!("{source_label}: {e}")))?;
    let raw_target = top
        .opt_str("target_crate")
        .map_err(|e| GroundDenyLoadError::new(format!("{source_label}: {e}")))?;
    let raw_deny = top
        .opt_array("deny")
        .map_err(|e| GroundDenyLoadError::new(format!("{source_label}: {e}")))?;
    top.finish()
        .map_err(|e| GroundDenyLoadError::new(format!("{source_label}: {e}")))?;

    let schema = raw_schema.ok_or_else(|| {
        GroundDenyLoadError::new(format!(
            "{source_label}: missing required `schema = \"{GROUND_IO_DENY_SCHEMA}\"`"
        ))
    })?;
    if schema != GROUND_IO_DENY_SCHEMA {
        return Err(GroundDenyLoadError::new(format!(
            "{source_label}: expected schema `{GROUND_IO_DENY_SCHEMA}`, got `{schema}`"
        )));
    }

    let invariant = raw_invariant.ok_or_else(|| {
        GroundDenyLoadError::new(format!(
            "{source_label}: missing required `invariant = \"INV-GROUND-07\"`"
        ))
    })?;
    if invariant != "INV-GROUND-07" {
        return Err(GroundDenyLoadError::new(format!(
            "{source_label}: expected `invariant = \"INV-GROUND-07\"`, got `{invariant}`"
        )));
    }

    let target_crate = raw_target.ok_or_else(|| {
        GroundDenyLoadError::new(format!(
            "{source_label}: missing required `target_crate = \"{GROUND_CRATE_NAME}\"`"
        ))
    })?;
    if target_crate != GROUND_CRATE_NAME {
        return Err(GroundDenyLoadError::new(format!(
            "{source_label}: expected `target_crate = \"{GROUND_CRATE_NAME}\"`, got `{target_crate}`"
        )));
    }

    let items = raw_deny.ok_or_else(|| {
        GroundDenyLoadError::new(format!(
            "{source_label}: missing required `[[deny]]` array of tables"
        ))
    })?;
    if items.is_empty() {
        return Err(GroundDenyLoadError::new(format!(
            "{source_label}: `[[deny]]` must contain at least one entry"
        )));
    }

    let mut entries = Vec::with_capacity(items.len());
    let mut seen_keys: BTreeSet<(String, Option<String>)> = BTreeSet::new();
    for (idx, sp) in items.into_iter().enumerate() {
        let row_label = format!("deny[{idx}]");
        let Value::Table(tbl) = sp.value else {
            return Err(GroundDenyLoadError::new(format!(
                "{source_label}: {row_label} must be a table, found {}",
                sp.value.type_name()
            )));
        };
        let mut f = Fields::new(tbl, &row_label);
        let raw_crate = f
            .opt_str("crate")
            .map_err(|e| GroundDenyLoadError::new(format!("{source_label}: {e}")))?;
        let raw_feature = f
            .opt_str("feature")
            .map_err(|e| GroundDenyLoadError::new(format!("{source_label}: {e}")))?;
        let raw_category = f
            .opt_str("category")
            .map_err(|e| GroundDenyLoadError::new(format!("{source_label}: {e}")))?;
        let raw_reason = f
            .opt_str("reason")
            .map_err(|e| GroundDenyLoadError::new(format!("{source_label}: {e}")))?;
        f.finish()
            .map_err(|e| GroundDenyLoadError::new(format!("{source_label}: {e}")))?;

        let crate_pattern = raw_crate.filter(|s| !s.trim().is_empty()).ok_or_else(|| {
            GroundDenyLoadError::new(format!(
                "{source_label}: {row_label} missing non-empty `crate`"
            ))
        })?;
        let feature = match raw_feature {
            Some(s) if s.trim().is_empty() => {
                return Err(GroundDenyLoadError::new(format!(
                    "{source_label}: {row_label} `feature` must be non-empty when present"
                )));
            }
            other => other,
        };
        let category = raw_category
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                GroundDenyLoadError::new(format!(
                    "{source_label}: {row_label} missing non-empty `category`"
                ))
            })?;
        let reason = raw_reason.filter(|s| !s.trim().is_empty()).ok_or_else(|| {
            GroundDenyLoadError::new(format!(
                "{source_label}: {row_label} missing non-empty `reason`"
            ))
        })?;

        if !seen_keys.insert((crate_pattern.clone(), feature.clone())) {
            return Err(GroundDenyLoadError::new(format!(
                "{source_label}: duplicate [[deny]] entry for crate `{crate_pattern}` feature {:?}",
                feature
            )));
        }

        entries.push(GroundDenyEntry {
            crate_pattern,
            feature,
            category,
            reason,
        });
    }

    Ok(GroundIoDenyList {
        schema,
        invariant,
        target_crate,
        entries,
        digest,
    })
}

/// Structured summary emitted under `facts.ground_firewall` in `xtask check-deps --json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroundFirewallFacts {
    pub present: bool,
    pub denied_crate_count: usize,
    pub denied_source_count: usize,
    pub deny_list_path: String,
    pub deny_list_entries: usize,
    pub deny_list_digest: Option<String>,
}

impl GroundFirewallFacts {
    #[must_use]
    pub fn absent(repo_root: &Path) -> Self {
        let deny_path = repo_root.join(GROUND_IO_DENY_REL);
        let (entries, digest) = match load_ground_io_deny_list(&deny_path) {
            Ok(list) => (list.entries.len(), Some(list.digest)),
            Err(_) => (0, None),
        };
        Self {
            present: false,
            denied_crate_count: 0,
            denied_source_count: 0,
            deny_list_path: GROUND_IO_DENY_REL.to_owned(),
            deny_list_entries: entries,
            deny_list_digest: digest,
        }
    }

    #[must_use]
    pub fn to_fact_value(&self) -> FactValue {
        let mut obj = BTreeMap::new();
        obj.insert("present".to_owned(), FactValue::Bool(self.present));
        obj.insert(
            "denied_crate_count".to_owned(),
            FactValue::int_usize(self.denied_crate_count),
        );
        obj.insert(
            "denied_source_count".to_owned(),
            FactValue::int_usize(self.denied_source_count),
        );
        obj.insert(
            "deny_list_path".to_owned(),
            FactValue::str(&self.deny_list_path),
        );
        obj.insert(
            "deny_list_entries".to_owned(),
            FactValue::int_usize(self.deny_list_entries),
        );
        obj.insert(
            "deny_list_digest".to_owned(),
            match &self.deny_list_digest {
                Some(d) => FactValue::str(d),
                None => FactValue::Null,
            },
        );
        FactValue::Object(obj)
    }
}

/// Evaluate `INV-GROUND-07.io-crate` and `INV-GROUND-07.io-source` on the core workspace.
///
/// When `frob-ground` is not a member of `declared_members`, returns absent facts and
/// emits zero findings (keeping synthetic workspaces without `frob-ground` unaffected).
pub fn evaluate_ground_firewall(
    repo_root: &Path,
    declared_members: &[PackageMeta],
    resolved: &ResolvedWorkspace,
    resolved_all: Option<&ResolvedWorkspace>,
    findings: &mut Vec<Finding>,
) -> GroundFirewallFacts {
    let Some(ground_pkg) = declared_members
        .iter()
        .find(|m| m.name == GROUND_CRATE_NAME)
    else {
        return GroundFirewallFacts::absent(repo_root);
    };

    let deny_path = repo_root.join(GROUND_IO_DENY_REL);
    let deny_list = match load_ground_io_deny_list(&deny_path) {
        Ok(list) => Some(list),
        Err(err) => {
            findings.push(Finding {
                rule: RULE_GROUND_IO_CRATE,
                subject: format!("{GROUND_CRATE_NAME}:{GROUND_IO_DENY_REL}"),
                path: GROUND_IO_DENY_REL.to_owned(),
                line: None,
                message: format!(
                    "`frob-ground` firewall denylist `{GROUND_IO_DENY_REL}` could not be loaded: {err} (INV-GROUND-07 fail-closed)"
                ),
                repair: format!(
                    "restore a valid `{GROUND_IO_DENY_REL}` with schema `{GROUND_IO_DENY_SCHEMA}`"
                ),
            });
            None
        }
    };

    let mut denied_crate_count = 0usize;
    let (deny_list_entries, deny_list_digest) = if let Some(ref list) = deny_list {
        denied_crate_count =
            check_ground_io_crates(ground_pkg, resolved, resolved_all, list, findings);
        (list.entries.len(), Some(list.digest.clone()))
    } else {
        (0, None)
    };

    let ground_dir = ground_pkg.crate_dir();
    let denied_source_count = scan_ground_source_firewall(repo_root, ground_dir, findings);

    GroundFirewallFacts {
        present: true,
        denied_crate_count,
        denied_source_count,
        deny_list_path: GROUND_IO_DENY_REL.to_owned(),
        deny_list_entries,
        deny_list_digest,
    }
}

// ============================================================================
// Rule 1: `INV-GROUND-07.io-crate`
// ============================================================================

/// Map each direct dependency key (crate name or rename) on `ground_pkg` to the
/// sorted list of `frob-ground` features that activate it.
fn map_enabling_features(ground_pkg: &PackageMeta) -> BTreeMap<String, Vec<String>> {
    let mut dep_keys: BTreeMap<String, String> = BTreeMap::new();
    for dep in &ground_pkg.dependencies {
        let key = dep.rename.as_deref().unwrap_or(&dep.name).to_owned();
        dep_keys.insert(key, dep.name.clone());
    }

    let mut by_crate: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (feat_name, items) in &ground_pkg.features {
        for item in items {
            let trimmed = item.trim();
            let candidate = if let Some(rest) = trimmed.strip_prefix("dep:") {
                rest
            } else if let Some((head, _)) = trimmed.split_once('/') {
                head.trim_end_matches('?')
            } else {
                trimmed
            };
            if let Some(pkg_name) = dep_keys.get(candidate) {
                by_crate
                    .entry(pkg_name.clone())
                    .or_default()
                    .insert(feat_name.clone());
            }
        }
    }

    // Optional dependencies without an explicit `dep:` feature also have an implicit feature of the same name.
    for dep in &ground_pkg.dependencies {
        if dep.optional {
            let key = dep.rename.as_deref().unwrap_or(&dep.name);
            let explicitly_hidden = ground_pkg
                .features
                .values()
                .any(|items| items.iter().any(|it| it.trim() == format!("dep:{key}")));
            if !explicitly_hidden {
                by_crate
                    .entry(dep.name.clone())
                    .or_default()
                    .insert(key.to_owned());
            }
        }
    }

    by_crate
        .into_iter()
        .map(|(k, v)| (k, v.into_iter().collect()))
        .collect()
}

fn check_ground_io_crates(
    ground_pkg: &PackageMeta,
    resolved: &ResolvedWorkspace,
    resolved_all: Option<&ResolvedWorkspace>,
    deny_list: &GroundIoDenyList,
    findings: &mut Vec<Finding>,
) -> usize {
    let enabling_features = map_enabling_features(ground_pkg);
    let mut reported_hits: BTreeSet<(String, Option<String>)> = BTreeSet::new();
    let mut denied_crates: BTreeSet<String> = BTreeSet::new();

    // Check `--all-features` first so feature-gated paths are reported with full resolved chains,
    // then also check the default resolved graph.
    let graphs: Vec<(&str, &ResolvedWorkspace)> = match resolved_all {
        Some(ra) => vec![("--all-features", ra), ("default", resolved)],
        None => vec![("default", resolved)],
    };

    for (graph_label, res) in graphs {
        let Some(root_id) = find_ground_node_id(ground_pkg, res) else {
            continue;
        };
        let parents = bfs_parents_from(root_id, res);
        let mut reachable: Vec<(&str, &str)> = parents
            .keys()
            .filter(|&&id| id != root_id)
            .filter_map(|&id| res.packages.get(id).map(|p| (p.name.as_str(), id)))
            .collect();
        reachable.sort();

        for (pkg_name, pkg_id) in reachable {
            let active_features: BTreeSet<&str> = res
                .nodes
                .get(pkg_id)
                .map(|n| n.features.iter().map(String::as_str).collect())
                .unwrap_or_default();

            for entry in &deny_list.entries {
                if !entry.matches_crate(pkg_name) {
                    continue;
                }
                if let Some(ref req_feat) = entry.feature
                    && !active_features.contains(req_feat.as_str())
                {
                    continue;
                }

                denied_crates.insert(pkg_name.to_owned());
                let key = (pkg_name.to_owned(), entry.feature.clone());
                if !reported_hits.insert(key) {
                    continue;
                }

                let chain =
                    reconstruct_ground_chain(root_id, pkg_id, &parents, res, &enabling_features);
                let feat_clause = match &entry.feature {
                    Some(feat) => format!(" with denied feature `{feat}`"),
                    None => String::new(),
                };
                let target_label = match &entry.feature {
                    Some(feat) => format!("{pkg_name}[feature={feat}]"),
                    None => pkg_name.to_owned(),
                };

                findings.push(Finding {
                    rule: RULE_GROUND_IO_CRATE,
                    subject: format!("{GROUND_CRATE_NAME} -> {target_label}"),
                    path: ground_pkg.rel_manifest.clone(),
                    line: None,
                    message: format!(
                        "`{GROUND_CRATE_NAME}` resolves denied {cat} crate `{pkg_name}`{feat_clause} in `{graph_label}` graph via `{chain}` ({reason}; INV-GROUND-07, ADR-GROUND-01)",
                        cat = entry.category,
                        reason = entry.reason,
                    ),
                    repair: format!(
                        "remove `{pkg_name}`{feat_clause} from `{}` (including optional features); `frob-ground` is strictly file-in, file-out",
                        ground_pkg.rel_manifest
                    ),
                });
            }
        }
    }

    // Defensive check over declared direct dependencies (covers optional/feature-gated deps
    // even if `--all-features` metadata resolution failed).
    for dep in &ground_pkg.dependencies {
        for entry in &deny_list.entries {
            if !entry.matches_crate(&dep.name) {
                continue;
            }
            if let Some(ref req_feat) = entry.feature {
                let explicit = dep.features.iter().any(|f| f == req_feat);
                let via_default = req_feat == "default" && dep.uses_default_features;
                if !explicit && !via_default {
                    continue;
                }
            }
            denied_crates.insert(dep.name.clone());
            let key = (dep.name.clone(), entry.feature.clone());
            if !reported_hits.insert(key) {
                continue;
            }

            let feat_prefix = match enabling_features.get(&dep.name) {
                Some(feats) if !feats.is_empty() => format!("[feature={}]", feats.join(",")),
                _ => String::new(),
            };
            let feat_clause = match &entry.feature {
                Some(feat) => format!(" with denied feature `{feat}`"),
                None => String::new(),
            };
            let target_label = match &entry.feature {
                Some(feat) => format!("{}[feature={feat}]", dep.name),
                None => dep.name.clone(),
            };
            let chain = format!("{GROUND_CRATE_NAME}{feat_prefix} -> {target_label}");

            findings.push(Finding {
                rule: RULE_GROUND_IO_CRATE,
                subject: format!("{GROUND_CRATE_NAME} -> {target_label}"),
                path: ground_pkg.rel_manifest.clone(),
                line: None,
                message: format!(
                    "`{GROUND_CRATE_NAME}` declares denied {cat} dependency `{dep_name}`{feat_clause} ({kind}) via `{chain}` ({reason}; INV-GROUND-07, ADR-GROUND-01)",
                    cat = entry.category,
                    dep_name = dep.name,
                    kind = dep.kind,
                    reason = entry.reason,
                ),
                repair: format!(
                    "remove `{}`{feat_clause} from `{}`; `frob-ground` is strictly file-in, file-out",
                    dep.name, ground_pkg.rel_manifest
                ),
            });
        }
    }

    denied_crates.len()
}

fn find_ground_node_id<'a>(
    ground_pkg: &PackageMeta,
    res: &'a ResolvedWorkspace,
) -> Option<&'a str> {
    if let Some((id, _)) = res.packages.get_key_value(&ground_pkg.id) {
        return Some(id.as_str());
    }
    res.packages
        .iter()
        .find(|(_, p)| p.name == GROUND_CRATE_NAME)
        .map(|(id, _)| id.as_str())
}

fn bfs_parents_from<'a>(
    root_id: &'a str,
    res: &'a ResolvedWorkspace,
) -> BTreeMap<&'a str, Option<&'a str>> {
    let mut parent: BTreeMap<&'a str, Option<&'a str>> = BTreeMap::new();
    let mut queue: VecDeque<&'a str> = VecDeque::new();
    parent.insert(root_id, None);
    queue.push_back(root_id);

    while let Some(curr) = queue.pop_front() {
        let Some(node) = res.nodes.get(curr) else {
            continue;
        };
        let mut children: Vec<&str> = node.dependencies.iter().map(String::as_str).collect();
        for dep in &node.deps {
            children.push(dep.pkg.as_str());
        }
        children.sort_unstable();
        children.dedup();
        for child in children {
            if !parent.contains_key(child) {
                parent.insert(child, Some(curr));
                queue.push_back(child);
            }
        }
    }

    parent
}

fn reconstruct_ground_chain(
    root_id: &str,
    target_id: &str,
    parents: &BTreeMap<&str, Option<&str>>,
    res: &ResolvedWorkspace,
    enabling_features: &BTreeMap<String, Vec<String>>,
) -> String {
    let mut ids: Vec<&str> = Vec::new();
    let mut cursor = Some(target_id);
    while let Some(id) = cursor {
        ids.push(id);
        if id == root_id {
            break;
        }
        cursor = parents.get(id).copied().flatten();
    }
    ids.reverse();

    let mut segments: Vec<String> = Vec::with_capacity(ids.len());
    for (idx, id) in ids.iter().enumerate() {
        let name = res
            .packages
            .get(*id)
            .map(|p| p.name.as_str())
            .unwrap_or(*id);
        if idx == 0 {
            // Annotate the first hop if it enters `frob-ground` through a Cargo feature.
            let first_hop_name = ids
                .get(1)
                .and_then(|next_id| res.packages.get(*next_id))
                .map(|p| p.name.as_str());
            if let Some(next_name) = first_hop_name
                && let Some(feats) = enabling_features.get(next_name)
                && !feats.is_empty()
            {
                segments.push(format!("{name}[feature={}]", feats.join(",")));
                continue;
            }
        }
        segments.push(name.to_owned());
    }
    segments.join(" -> ")
}

// ============================================================================
// Rule 2: `INV-GROUND-07.io-source`
// ============================================================================

fn scan_ground_source_firewall(
    repo_root: &Path,
    ground_dir: &Path,
    findings: &mut Vec<Finding>,
) -> usize {
    let mut files: Vec<PathBuf> = Vec::new();
    for sub in ["src", "tests"] {
        collect_rs_files(&ground_dir.join(sub), &mut files);
    }
    files.sort();
    files.dedup();

    let before = findings.len();
    for file in &files {
        let Ok(raw) = fs::read_to_string(file) else {
            continue;
        };
        let rel_path = path_rel_to(repo_root, file);
        let stripped = strip_rust_comments_keep_lines(&raw);
        let masked = mask_rust_strings_keep_lines(&stripped);
        scan_forbidden_ground_std_paths(&masked, &rel_path, findings);
    }
    findings.len().saturating_sub(before)
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if !dir.is_dir() {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_rs_files(&path, out);
        } else if meta.is_file() && path.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn path_rel_to(repo_root: &Path, path: &Path) -> String {
    path.strip_prefix(repo_root)
        .map(normalize_rel_path)
        .unwrap_or_else(|_| normalize_rel_path(path))
}

#[derive(Debug, Clone)]
struct CodeToken {
    text: String,
    line: u32,
}

fn ground_source_finding(rel_path: &str, line: u32, api: &str, detail: &str) -> Finding {
    Finding {
        rule: RULE_GROUND_IO_SOURCE,
        subject: format!("{rel_path}:{line} ({api})"),
        path: rel_path.to_owned(),
        line: Some(line),
        message: format!(
            "`{GROUND_CRATE_NAME}` source `{rel_path}:{line}` contains {detail} (`{api}`; INV-GROUND-07, ADR-GROUND-01)"
        ),
        repair: format!(
            "remove `{api}` from `{rel_path}` (line {line}); `frob-ground` is strictly file-in, file-out and reads inputs only through the chunk store and artifact reader"
        ),
    }
}

fn scan_forbidden_ground_std_paths(code_only: &str, rel_path: &str, findings: &mut Vec<Finding>) {
    let tokens = tokenize_code_with_lines(code_only);
    let n = tokens.len();
    let mut emitted: BTreeSet<(u32, &'static str)> = BTreeSet::new();

    let mut push_once = |line: u32, api: &'static str, detail: &str| {
        if emitted.insert((line, api)) {
            findings.push(ground_source_finding(rel_path, line, api, detail));
        }
    };

    let mut i = 0;
    while i < n {
        if tokens[i].text == "std" && i + 2 < n && tokens[i + 1].text == "::" {
            let line = tokens[i].line;
            let mut expanded: Vec<(Vec<&str>, Option<&str>)> = Vec::new();
            let mut prefix: Vec<&str> = vec!["std"];
            let next_i = expand_use_tree(&tokens, i + 2, &mut prefix, &mut expanded, 0);

            for (path, alias) in expanded {
                match path.as_slice() {
                    ["std", "net", ..] => {
                        push_once(line, "std::net", "forbidden `std::net` networking access");
                    }
                    ["std", "process", "Command", ..] | ["std", "process", "*"] => {
                        push_once(
                            line,
                            "std::process::Command",
                            "forbidden `std::process::Command` process spawning access",
                        );
                    }
                    ["std", "process"] => {
                        let local = alias.unwrap_or("process");
                        if has_ident_colon_path(&tokens, &[local, "Command"]) {
                            push_once(
                                line,
                                "std::process::Command",
                                "forbidden `std::process` import used for `Command`",
                            );
                        }
                    }
                    ["std", "os", "unix", "net", ..] | ["std", "os", "unix", "*"] => {
                        push_once(
                            line,
                            "std::os::unix::net",
                            "forbidden `std::os::unix::net` socket access",
                        );
                    }
                    ["std", "os", "unix"] => {
                        let local = alias.unwrap_or("unix");
                        if has_ident_colon_path(&tokens, &[local, "net"]) {
                            push_once(
                                line,
                                "std::os::unix::net",
                                "forbidden `std::os::unix` import used for `net`",
                            );
                        }
                    }
                    ["std", "os"] => {
                        let local = alias.unwrap_or("os");
                        if has_ident_colon_path(&tokens, &[local, "unix", "net"]) {
                            push_once(
                                line,
                                "std::os::unix::net",
                                "forbidden `std::os` import used for `unix::net`",
                            );
                        }
                    }
                    _ => {}
                }
            }

            i = next_i.max(i + 1);
            continue;
        }
        i += 1;
    }
}

/// Recursively expand a Rust path or nested `use` brace tree starting at `pos` under `prefix`.
/// Returns the token index immediately following the parsed tree.
fn expand_use_tree<'a>(
    tokens: &'a [CodeToken],
    mut pos: usize,
    prefix: &mut Vec<&'a str>,
    out: &mut Vec<(Vec<&'a str>, Option<&'a str>)>,
    depth: usize,
) -> usize {
    const MAX_TREE_DEPTH: usize = 16;
    if pos >= tokens.len() || depth > MAX_TREE_DEPTH {
        return pos;
    }

    if tokens[pos].text == "{" {
        pos += 1;
        while pos < tokens.len() {
            match tokens[pos].text.as_str() {
                "}" => return pos + 1,
                "," => pos += 1,
                _ => {
                    let next = expand_use_tree(tokens, pos, prefix, out, depth + 1);
                    if next <= pos {
                        pos += 1;
                    } else {
                        pos = next;
                    }
                }
            }
        }
        return pos;
    }

    let saved_len = prefix.len();
    loop {
        if pos >= tokens.len() {
            break;
        }
        let tok = tokens[pos].text.as_str();
        if tok == "*" {
            prefix.push("*");
            pos += 1;
            out.push((prefix.clone(), None));
            prefix.truncate(saved_len);
            return pos;
        }
        if tok == "{" {
            let next = expand_use_tree(tokens, pos, prefix, out, depth + 1);
            prefix.truncate(saved_len);
            return next;
        }
        if !is_path_ident(tok) {
            break;
        }
        if tok != "self" {
            prefix.push(tok);
        }
        pos += 1;
        if pos < tokens.len() && tokens[pos].text == "::" {
            pos += 1;
            continue;
        }
        let mut alias = None;
        if pos + 1 < tokens.len()
            && tokens[pos].text == "as"
            && is_path_ident(&tokens[pos + 1].text)
        {
            alias = Some(tokens[pos + 1].text.as_str());
            pos += 2;
        }
        out.push((prefix.clone(), alias));
        prefix.truncate(saved_len);
        return pos;
    }

    if prefix.len() > saved_len {
        out.push((prefix.clone(), None));
    }
    prefix.truncate(saved_len);
    pos
}

fn is_path_ident(s: &str) -> bool {
    let mut bytes = s.bytes();
    bytes.next().is_some_and(is_ident_start) && bytes.all(is_ident_continue)
}

fn has_ident_colon_path(tokens: &[CodeToken], segs: &[&str]) -> bool {
    if segs.is_empty() {
        return false;
    }
    let needed = segs.len() * 2 - 1;
    if tokens.len() < needed {
        return false;
    }
    'outer: for start in 0..=tokens.len() - needed {
        for (idx, &seg) in segs.iter().enumerate() {
            if tokens[start + idx * 2].text != seg {
                continue 'outer;
            }
            if idx + 1 < segs.len() && tokens[start + idx * 2 + 1].text != "::" {
                continue 'outer;
            }
        }
        return true;
    }
    false
}

fn tokenize_code_with_lines(code: &str) -> Vec<CodeToken> {
    let mut out = Vec::new();
    let bytes = code.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut line: u32 = 1;

    while i < len {
        let b = bytes[i];
        if b == b'\n' {
            line = line.saturating_add(1);
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b':' && i + 1 < len && bytes[i + 1] == b':' {
            out.push(CodeToken {
                text: "::".to_owned(),
                line,
            });
            i += 2;
            continue;
        }
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < len && is_ident_continue(bytes[i]) {
                i += 1;
            }
            out.push(CodeToken {
                text: code[start..i].to_owned(),
                line,
            });
            continue;
        }
        out.push(CodeToken {
            text: (b as char).to_string(),
            line,
        });
        i += 1;
    }
    out
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn has_n_hashes(bytes: &[u8], start: usize, n: usize) -> bool {
    start + n <= bytes.len() && bytes[start..start + n].iter().all(|&b| b == b'#')
}

fn match_raw_string_start(bytes: &[u8], idx: usize) -> Option<(usize, usize)> {
    let len = bytes.len();
    let r_pos = if bytes[idx] == b'r' {
        idx
    } else if (bytes[idx] == b'b' || bytes[idx] == b'c') && idx + 1 < len && bytes[idx + 1] == b'r'
    {
        idx + 1
    } else {
        return None;
    };

    if idx > 0 && is_ident_continue(bytes[idx - 1]) {
        return None;
    }

    let mut j = r_pos + 1;
    let mut hashes = 0usize;
    while j < len && bytes[j] == b'#' {
        hashes += 1;
        j += 1;
    }
    if j < len && bytes[j] == b'"' {
        Some((hashes, j))
    } else {
        None
    }
}

fn match_char_literal_end(bytes: &[u8], start: usize) -> Option<usize> {
    let len = bytes.len();
    if start + 2 >= len || bytes[start] != b'\'' {
        return None;
    }
    if bytes[start + 1] == b'\\' {
        let mut j = start + 2;
        if j < len && bytes[j] == b'u' && j + 1 < len && bytes[j + 1] == b'{' {
            j += 2;
            while j < len && bytes[j] != b'}' && bytes[j] != b'\n' {
                j += 1;
            }
            if j + 1 < len && bytes[j] == b'}' && bytes[j + 1] == b'\'' {
                return Some(j + 2);
            }
            return None;
        }
        if j < len && bytes[j] == b'x' && j + 3 < len && bytes[j + 3] == b'\'' {
            return Some(j + 4);
        }
        if j + 1 < len && bytes[j + 1] == b'\'' {
            return Some(j + 2);
        }
        return None;
    }
    let b1 = bytes[start + 1];
    if b1 != b'\'' && b1 != b'\n' && b1 != b'\r' {
        let char_len = if b1 < 0x80 {
            1
        } else if b1 & 0xE0 == 0xC0 {
            2
        } else if b1 & 0xF0 == 0xE0 {
            3
        } else if b1 & 0xF8 == 0xF0 {
            4
        } else {
            return None;
        };
        let end_quote = start + 1 + char_len;
        if end_quote < len && bytes[end_quote] == b'\'' {
            return Some(end_quote + 1);
        }
    }
    None
}

/// Strip `//` line comments and nested `/* ... */` block comments while preserving
/// exact newline positions and leaving string/char literals untouched.
fn strip_rust_comments_keep_lines(src: &str) -> String {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut out = Vec::with_capacity(len);
    let mut i = 0;
    let mut in_str = false;
    let mut raw_hashes: Option<usize> = None;
    let mut block_depth: usize = 0;

    while i < len {
        let b = bytes[i];
        if block_depth > 0 {
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                block_depth += 1;
                out.extend_from_slice(b"  ");
                i += 2;
                continue;
            }
            if b == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                block_depth -= 1;
                out.extend_from_slice(b"  ");
                i += 2;
                continue;
            }
            out.push(if b == b'\n' { b'\n' } else { b' ' });
            i += 1;
            continue;
        }

        if let Some(hashes) = raw_hashes {
            out.push(b);
            if b == b'"' && has_n_hashes(bytes, i + 1, hashes) {
                out.extend_from_slice(&bytes[i + 1..i + 1 + hashes]);
                raw_hashes = None;
                i += 1 + hashes;
                continue;
            }
            i += 1;
            continue;
        }

        if in_str {
            out.push(b);
            if b == b'\\' && i + 1 < len {
                out.push(bytes[i + 1]);
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }

        if let Some((hashes, quote_idx)) = match_raw_string_start(bytes, i) {
            out.extend_from_slice(&bytes[i..=quote_idx]);
            raw_hashes = Some(hashes);
            i = quote_idx + 1;
            continue;
        }

        if b == b'\''
            && let Some(end_idx) = match_char_literal_end(bytes, i)
        {
            out.extend_from_slice(&bytes[i..end_idx]);
            i = end_idx;
            continue;
        }

        if b == b'"' {
            in_str = true;
            out.push(b);
            i += 1;
            continue;
        }

        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            while i < len && bytes[i] != b'\n' {
                out.push(b' ');
                i += 1;
            }
            continue;
        }

        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            block_depth = 1;
            out.extend_from_slice(b"  ");
            i += 2;
            continue;
        }

        out.push(b);
        i += 1;
    }

    String::from_utf8_lossy(&out).into_owned()
}

/// Replace contents of string and char literals with spaces while preserving newlines
/// so string literals like `"std::net::TcpStream"` do not trigger source findings.
fn mask_rust_strings_keep_lines(comment_stripped: &str) -> String {
    let bytes = comment_stripped.as_bytes();
    let len = bytes.len();
    let mut out = Vec::with_capacity(len);
    let mut i = 0;
    let mut in_str = false;
    let mut raw_hashes: Option<usize> = None;

    while i < len {
        let b = bytes[i];
        if let Some(hashes) = raw_hashes {
            if b == b'"' && has_n_hashes(bytes, i + 1, hashes) {
                out.resize(out.len() + 1 + hashes, b' ');
                raw_hashes = None;
                i += 1 + hashes;
                continue;
            }
            out.push(if b == b'\n' { b'\n' } else { b' ' });
            i += 1;
            continue;
        }

        if in_str {
            if b == b'\\' && i + 1 < len {
                out.push(b' ');
                out.push(if bytes[i + 1] == b'\n' { b'\n' } else { b' ' });
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
                out.push(b' ');
                i += 1;
                continue;
            }
            out.push(if b == b'\n' { b'\n' } else { b' ' });
            i += 1;
            continue;
        }

        if let Some((hashes, quote_idx)) = match_raw_string_start(bytes, i) {
            out.resize(out.len() + (quote_idx - i + 1), b' ');
            raw_hashes = Some(hashes);
            i = quote_idx + 1;
            continue;
        }

        if b == b'\''
            && let Some(end_idx) = match_char_literal_end(bytes, i)
        {
            for &ch in &bytes[i..end_idx] {
                out.push(if ch == b'\n' { b'\n' } else { b' ' });
            }
            i = end_idx;
            continue;
        }

        if b == b'"' {
            in_str = true;
            out.push(b' ');
            i += 1;
            continue;
        }

        out.push(b);
        i += 1;
    }

    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan_snippet(src: &str) -> Vec<Finding> {
        let stripped = strip_rust_comments_keep_lines(src);
        let masked = mask_rust_strings_keep_lines(&stripped);
        let mut findings = Vec::new();
        scan_forbidden_ground_std_paths(&masked, "crates/frob-ground/src/lib.rs", &mut findings);
        findings
    }

    #[test]
    fn nested_use_trees_and_aliases_cannot_bypass_ground_source_firewall() {
        for (src, expected_api) in [
            ("use std::{process::{Command}};\n", "std::process::Command"),
            ("use std::{process::*};\n", "std::process::Command"),
            (
                "use std::{process as p};\nfn f() { let _ = p::Command::new(\"sh\"); }\n",
                "std::process::Command",
            ),
            (
                "use std::{os::{unix::{net::UnixStream}}};\n",
                "std::os::unix::net",
            ),
            ("use std::os::{unix::{net::*}};\n", "std::os::unix::net"),
            (
                "use std::os::unix as u;\nfn f() { let _ = u::net::UnixStream::connect(\"/tmp/s\"); }\n",
                "std::os::unix::net",
            ),
            ("let ch = '—';\nuse std::{net::{TcpStream}};\n", "std::net"),
        ] {
            let hits = scan_snippet(src);
            assert!(
                hits.iter()
                    .any(|f| f.rule == RULE_GROUND_IO_SOURCE && f.message.contains(expected_api)),
                "expected {expected_api} finding for `{src}`, got: {hits:?}"
            );
        }

        // Benign std::process::exit and string/comment mentions must stay clean.
        let clean = "\
use std::{collections::BTreeMap, process::exit};
// std::net::TcpStream
pub fn ok() {
    let _s = \"std::process::Command\";
    let _c = 'é';
    let _ = (BTreeMap::<u32, u32>::new(), exit);
}
";
        assert!(
            scan_snippet(clean).is_empty(),
            "benign std imports must not false-positive"
        );
    }
}

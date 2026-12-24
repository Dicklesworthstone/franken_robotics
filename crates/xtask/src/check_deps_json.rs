//! `xtask check-deps` JSON-library guard (`N34-04`, §34.14, §33.17, §41.5, GATE-WS-05).
//!
//! Enforces six rules over every workspace and every binary target against the
//! `[json_library]` table in `franken-stack.lock`:
//! 1. `json.multiple-versions`: more than one JSON-library package in a binary's closure.
//! 2. `json.version-drift`: resolved version differs from `[json_library].version`.
//! 3. `json.direct-outside-boundary`: a crate outside `[json_library].allowed_in` names
//!    `serde_json` (or the configured JSON package) or `serde` as a direct normal dependency.
//! 4. `json.feature-drift`: a binary's own unified feature set differs from its key in
//!    `[json_library.features]` (in either direction), or a binary lacks a key.
//! 5. `json.unlisted-binary`: a binary links the JSON library although no crate in its
//!    closure belongs to `[json_library].allowed_in` (`frob-verify` must link none).
//! 6. `json.exact-pin-conflict`: under all-features resolution, two packages in a workspace's
//!    graph state different exact version requirements on the JSON library (reported cleanly
//!    from resolver diagnostics or graph inspection; never a bare crash).
//!
//! Determinism class D0: findings, binary lines, and JSON facts are strictly sorted;
//! zero `unsafe`; prints nothing (rule L-7); reads manifests strictly via
//! `frob_core::registry::toml` and `cargo metadata`/`cargo tree`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use frob_core::registry::toml::{self, Table, Value};

use crate::crate_map::Finding;
use crate::metadata::{
    CargoTreeInvertResult, DepKind, PackageMeta, ResolvedPackage, ResolvedWorkspace, WorkspaceRoot,
    normalize_rel_path, run_cargo_tree_invert_features,
};
use crate::report::FactValue;
use crate::stack::lock::{JsonLibraryTable, LockError, LockHook, StackLock};

/// Rule identifier: a binary's closure holds more than one JSON-library package.
pub const RULE_JSON_MULTIPLE_VERSIONS: &str = "json.multiple-versions";
/// Rule identifier: a binary resolves a JSON-library version other than `[json_library].version`.
pub const RULE_JSON_VERSION_DRIFT: &str = "json.version-drift";
/// Rule identifier: a crate outside `[json_library].allowed_in` directly depends (normal) on `serde_json` or `serde`.
pub const RULE_JSON_DIRECT_OUTSIDE_BOUNDARY: &str = "json.direct-outside-boundary";
/// Rule identifier: a binary's unified feature set differs from `[json_library.features]` or lacks a key.
pub const RULE_JSON_FEATURE_DRIFT: &str = "json.feature-drift";
/// Rule identifier: a binary links the JSON library with no `allowed_in` crate in its closure.
pub const RULE_JSON_UNLISTED_BINARY: &str = "json.unlisted-binary";

/// The two packages that build the referee worker. It links FrankenSim and nothing of ours above it, so the
/// library comes with FrankenSim. `json.direct-outside-boundary` still keeps both from naming it (`N33c-12`).
const WORKER_PACKAGES: [&str; 2] = ["frob-fsim", "frob-fsim-worker"];
/// Rule identifier: conflicting exact version pins on the JSON library under all-features resolution.
pub const RULE_JSON_EXACT_PIN_CONFLICT: &str = "json.exact-pin-conflict";

/// All six rule identifiers owned by the JSON-library guard (`N34-04`).
pub const JSON_GUARD_RULES: &[&str] = &[
    RULE_JSON_MULTIPLE_VERSIONS,
    RULE_JSON_VERSION_DRIFT,
    RULE_JSON_DIRECT_OUTSIDE_BOUNDARY,
    RULE_JSON_FEATURE_DRIFT,
    RULE_JSON_UNLISTED_BINARY,
    RULE_JSON_EXACT_PIN_CONFLICT,
];

const EXACT_PIN_REPAIR: &str = "run the conflicting oracle as a worker process in its own workspace and open or cite the upstream work item to relax its exact `serde_json` pin";

/// `stack::lock::LockHook` validating the `[json_library]` table when present (`N34-04`).
#[derive(Debug, Default, Clone, Copy)]
pub struct JsonLibraryHook;

impl LockHook for JsonLibraryHook {
    fn validate(&self, lock: &StackLock) -> Result<(), LockError> {
        let Some(cfg) = &lock.json_library else {
            return Ok(());
        };
        if semver::Version::parse(&cfg.version).is_err() {
            return Err(LockError::new(
                6,
                "invalid-json-library-version",
                "json_library",
                "version",
                format!(
                    "`[json_library].version` `{}` must be a single exact semver version (e.g. `1.0.154`)",
                    cfg.version
                ),
            ));
        }
        let mut seen_allowed = BTreeSet::new();
        for c in &cfg.allowed_in {
            if !seen_allowed.insert(c.as_str()) {
                return Err(LockError::new(
                    1,
                    "duplicate-allowed-in",
                    "json_library",
                    "allowed_in",
                    format!("duplicate crate `{c}` in `[json_library].allowed_in`"),
                ));
            }
        }
        for (bin, feats) in &cfg.features {
            let mut seen_feats = BTreeSet::new();
            for feat in feats {
                if !seen_feats.insert(feat.as_str()) {
                    return Err(LockError::new(
                        1,
                        "duplicate-feature",
                        "json_library.features",
                        bin,
                        format!("duplicate feature `{feat}` for binary `{bin}`"),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// One resolved JSON-library package instance in a binary's closure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonLibInstance {
    pub version: String,
    pub source: String,
    pub features: Vec<String>,
    /// Dependency path starting at the binary package and ending at the JSON library package.
    pub path: Vec<String>,
    /// For each enabled feature, one dependency path starting at the binary package and ending
    /// at the crate that enabled that feature.
    pub feature_enablers: BTreeMap<String, Vec<String>>,
}

/// Per-binary JSON-library fact emitted in `facts.json_library.binaries` (`N34-04`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinaryJsonFact {
    pub workspace: String,
    pub package: String,
    pub binary: String,
    pub library: String,
    pub count: usize,
    pub all_features_count: usize,
    pub version: String,
    pub source: String,
    pub features: Vec<String>,
    pub all_features: Vec<String>,
    pub packages: Vec<JsonLibInstance>,
}

impl BinaryJsonFact {
    /// Deterministic single-line per-binary summary required by `N34-04` step 2 / AC1.
    #[must_use]
    pub fn format_report_line(&self) -> String {
        let feats = self.features.join(",");
        format!(
            "{}  version={}  source={}  count={}  all_features_count={}  features=[{}]",
            self.binary, self.version, self.source, self.count, self.all_features_count, feats
        )
    }

    #[must_use]
    pub fn to_fact_value(&self) -> FactValue {
        let mut obj = BTreeMap::new();
        obj.insert(
            "all_features".to_owned(),
            FactValue::str_array(self.all_features.clone()),
        );
        obj.insert(
            "all_features_count".to_owned(),
            FactValue::int_usize(self.all_features_count),
        );
        obj.insert("binary".to_owned(), FactValue::str(&self.binary));
        obj.insert("count".to_owned(), FactValue::int_usize(self.count));
        obj.insert(
            "features".to_owned(),
            FactValue::str_array(self.features.clone()),
        );
        obj.insert("library".to_owned(), FactValue::str(&self.library));
        obj.insert("line".to_owned(), FactValue::str(self.format_report_line()));
        obj.insert("package".to_owned(), FactValue::str(&self.package));
        let pkgs = self
            .packages
            .iter()
            .map(|inst| {
                let mut m = BTreeMap::new();
                m.insert(
                    "features".to_owned(),
                    FactValue::str_array(inst.features.clone()),
                );
                m.insert("path".to_owned(), FactValue::str_array(inst.path.clone()));
                m.insert("source".to_owned(), FactValue::str(&inst.source));
                m.insert("version".to_owned(), FactValue::str(&inst.version));
                FactValue::Object(m)
            })
            .collect();
        obj.insert("packages".to_owned(), FactValue::Array(pkgs));
        obj.insert("source".to_owned(), FactValue::str(&self.source));
        obj.insert("version".to_owned(), FactValue::str(&self.version));
        obj.insert("workspace".to_owned(), FactValue::str(&self.workspace));
        FactValue::Object(obj)
    }
}

/// Workspace-unified JSON-library set read from `cargo metadata` (printed as a fact beside
/// per-binary sets and never compared, because it over-approximates each binary).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceUnifiedJsonFact {
    pub versions: Vec<String>,
    pub features: Vec<String>,
}

impl WorkspaceUnifiedJsonFact {
    #[must_use]
    pub fn to_fact_value(&self) -> FactValue {
        let mut obj = BTreeMap::new();
        obj.insert(
            "features".to_owned(),
            FactValue::str_array(self.features.clone()),
        );
        obj.insert(
            "versions".to_owned(),
            FactValue::str_array(self.versions.clone()),
        );
        FactValue::Object(obj)
    }
}

/// Aggregated JSON-library guard facts emitted under `facts["json_library"]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JsonGuardFacts {
    pub configured: bool,
    pub package: String,
    pub expected_version: String,
    pub allowed_in: Vec<String>,
    pub workspace_unified: BTreeMap<String, WorkspaceUnifiedJsonFact>,
    pub binaries: Vec<BinaryJsonFact>,
}

impl JsonGuardFacts {
    #[must_use]
    pub fn from_lock(lock: &StackLock) -> Self {
        match &lock.json_library {
            Some(cfg) => Self {
                configured: true,
                package: cfg.package.clone(),
                expected_version: cfg.version.clone(),
                allowed_in: cfg.allowed_in.clone(),
                workspace_unified: BTreeMap::new(),
                binaries: Vec::new(),
            },
            None => Self::default(),
        }
    }

    pub fn sort(&mut self) {
        self.binaries.sort_by(|a, b| {
            a.binary
                .cmp(&b.binary)
                .then_with(|| a.workspace.cmp(&b.workspace))
                .then_with(|| a.package.cmp(&b.package))
        });
    }

    #[must_use]
    pub fn report_lines(&self) -> Vec<String> {
        self.binaries
            .iter()
            .map(BinaryJsonFact::format_report_line)
            .collect()
    }

    #[must_use]
    pub fn to_fact_value(&self) -> FactValue {
        let mut obj = BTreeMap::new();
        obj.insert(
            "allowed_in".to_owned(),
            FactValue::str_array(self.allowed_in.clone()),
        );
        obj.insert(
            "binaries".to_owned(),
            FactValue::Array(self.binaries.iter().map(|b| b.to_fact_value()).collect()),
        );
        obj.insert("configured".to_owned(), FactValue::Bool(self.configured));
        obj.insert(
            "expected_version".to_owned(),
            FactValue::str(&self.expected_version),
        );
        obj.insert("package".to_owned(), FactValue::str(&self.package));
        obj.insert(
            "report_lines".to_owned(),
            FactValue::str_array(self.report_lines()),
        );
        let ws_map: BTreeMap<String, FactValue> = self
            .workspace_unified
            .iter()
            .map(|(k, v)| (k.clone(), v.to_fact_value()))
            .collect();
        obj.insert("workspace_unified".to_owned(), FactValue::Object(ws_map));
        FactValue::Object(obj)
    }
}

/// Inspect a `cargo metadata` resolution failure for an exact-pin conflict on
/// `[json_library].package` (`N34-04`, `N33c-38`, `N41-02`).
///
/// Returns `true` when the failure is a JSON-library exact-pin conflict and
/// `json.exact-pin-conflict` was emitted (so the caller avoids emitting a duplicate
/// generic `resolve.all-features` finding).
pub fn evaluate_json_resolution_conflict(
    repo_root: &Path,
    ws: &WorkspaceRoot,
    declared_members: &[PackageMeta],
    cfg: &JsonLibraryTable,
    detail: &str,
    findings: &mut Vec<Finding>,
) -> bool {
    let pins = collect_declared_and_path_exact_pins(repo_root, declared_members, &cfg.package);
    let distinct_reqs: BTreeSet<&str> = pins.iter().map(|p| p.req.as_str()).collect();
    let mentions_pkg = detail_mentions_package(detail, &cfg.package);

    if distinct_reqs.len() < 2 && !mentions_pkg {
        return false;
    }

    let manifest_rel = if ws.rel_dir.is_empty() {
        "Cargo.toml".to_owned()
    } else {
        format!("{}/Cargo.toml", ws.rel_dir)
    };

    let message = if distinct_reqs.len() >= 2 {
        let summary = format_exact_pin_summary(&pins);
        format!(
            "workspace `{}` has conflicting exact requirements on `{}` under all-features resolution: {summary}; resolver error: {}",
            ws.name,
            cfg.package,
            compact_detail(detail)
        )
    } else {
        format!(
            "workspace `{}` failed resolution on `{}` due to conflicting version requirements: {}",
            ws.name,
            cfg.package,
            compact_detail(detail)
        )
    };

    findings.push(Finding {
        rule: RULE_JSON_EXACT_PIN_CONFLICT,
        subject: format!("{}:{}", ws.name, cfg.package),
        path: manifest_rel,
        line: None,
        message,
        repair: EXACT_PIN_REPAIR.to_owned(),
    });
    true
}

/// Evaluate all six `N34-04` JSON-library guard rules for one workspace when
/// `stack_lock.json_library` is configured.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_json_workspace(
    repo_root: &Path,
    ws: &WorkspaceRoot,
    declared_members: &[PackageMeta],
    resolved_default: &ResolvedWorkspace,
    resolved_all: Option<&ResolvedWorkspace>,
    cfg: &JsonLibraryTable,
    findings: &mut Vec<Finding>,
) -> (Vec<BinaryJsonFact>, WorkspaceUnifiedJsonFact) {
    // 1. Direct outside-boundary check (`json.direct-outside-boundary`).
    check_direct_outside_boundary(declared_members, cfg, findings);

    // 2. Exact-pin conflict check on the resolved all-features graph (catches multi-source
    //    conflicting exact pins even when Cargo resolves both sources into Cargo.lock).
    let active_all = resolved_all.unwrap_or(resolved_default);
    check_resolved_exact_pin_conflicts(repo_root, ws, declared_members, active_all, cfg, findings);

    // 3. Workspace-unified fact from `cargo metadata` (reported beside per-binary facts, never compared).
    let ws_unified = collect_workspace_unified(resolved_default, &cfg.package);

    // 4. Per-binary resolution via `cargo tree -p <pkg> -e features -i <lib> --prefix depth`.
    let members_by_id: BTreeMap<&str, &PackageMeta> = declared_members
        .iter()
        .map(|m| (m.id.as_str(), m))
        .collect();

    let mut binaries: Vec<(&str, &ResolvedPackage, String)> = Vec::new();
    for member_id in &resolved_default.workspace_members {
        if let Some(pkg) = resolved_default.packages.get(member_id) {
            for bin_name in &pkg.bin_targets {
                binaries.push((member_id.as_str(), pkg, bin_name.clone()));
            }
        }
    }
    binaries.sort_by(|a, b| {
        a.2.cmp(&b.2)
            .then_with(|| a.1.name.cmp(&b.1.name))
            .then_with(|| a.0.cmp(b.0))
    });

    // Cache `cargo tree` lookups per `(package_name, all_features)` so multi-binary packages
    // (e.g. `frob-conformance`) only invoke `cargo tree` once per mode.
    let mut tree_cache: BTreeMap<(String, bool), Result<Vec<JsonLibInstance>, String>> =
        BTreeMap::new();
    let mut closure_allowed_cache: BTreeMap<(String, bool), bool> = BTreeMap::new();
    let mut binary_facts = Vec::with_capacity(binaries.len());

    for (pkg_id, pkg, bin_name) in binaries {
        let rel_manifest = members_by_id
            .get(pkg_id)
            .map(|m| m.rel_manifest.clone())
            .unwrap_or_else(|| {
                pkg.rel_dir.as_deref().map_or_else(
                    || "Cargo.toml".to_owned(),
                    |d| {
                        if d.is_empty() {
                            "Cargo.toml".to_owned()
                        } else {
                            format!("{d}/Cargo.toml")
                        }
                    },
                )
            });

        let default_res = tree_cache
            .entry((pkg.name.clone(), false))
            .or_insert_with(|| {
                query_package_json_instances(ws, &pkg.name, &cfg.package, resolved_default, false)
            })
            .clone();

        let all_res = if let Some(ra) = resolved_all {
            tree_cache
                .entry((pkg.name.clone(), true))
                .or_insert_with(|| {
                    query_package_json_instances(ws, &pkg.name, &cfg.package, ra, true)
                })
                .clone()
        } else {
            default_res.clone()
        };

        let default_instances = match default_res {
            Ok(insts) => insts,
            Err(err) => {
                // Fallback to workspace resolved graph walk if `cargo tree` fails unexpectedly.
                let fallback = fallback_resolved_instances(resolved_default, pkg_id, &cfg.package);
                if fallback.is_empty() {
                    findings.push(Finding {
                        rule: RULE_JSON_FEATURE_DRIFT,
                        subject: format!("{} ({bin_name})", pkg.name),
                        path: rel_manifest.clone(),
                        line: None,
                        message: format!(
                            "failed to query `{}` features for binary `{bin_name}` via `cargo tree`: {err}",
                            cfg.package
                        ),
                        repair: "ensure `Cargo.lock` is current and offline cache is populated"
                            .to_owned(),
                    });
                }
                fallback
            }
        };

        let all_instances = match all_res {
            Ok(insts) => insts,
            Err(_) => {
                if let Some(ra) = resolved_all {
                    fallback_resolved_instances(ra, pkg_id, &cfg.package)
                } else {
                    default_instances.clone()
                }
            }
        };

        // Check `json.multiple-versions` on default and `--all-features` closures.
        let mut reported_multi = false;
        if default_instances.len() > 1 {
            reported_multi = true;
            findings.push(build_multiple_versions_finding(
                &bin_name,
                &pkg.name,
                &rel_manifest,
                &cfg.package,
                "default",
                &default_instances,
            ));
        }
        if !reported_multi && all_instances.len() > 1 {
            findings.push(build_multiple_versions_finding(
                &bin_name,
                &pkg.name,
                &rel_manifest,
                &cfg.package,
                "all-features",
                &all_instances,
            ));
        }

        // Check `json.version-drift` across every instance linked by this binary.
        let mut seen_bad_versions: BTreeSet<(String, String)> = BTreeSet::new();
        for inst in default_instances.iter().chain(all_instances.iter()) {
            if inst.version != cfg.version
                && seen_bad_versions.insert((inst.version.clone(), inst.source.clone()))
            {
                findings.push(Finding {
                    rule: RULE_JSON_VERSION_DRIFT,
                    subject: format!("{bin_name} -> {}@{}", cfg.package, inst.version),
                    path: rel_manifest.clone(),
                    line: None,
                    message: format!(
                        "binary `{bin_name}` (package `{}`) links `{}` version `{}` ({}), but `franken-stack.lock` `[json_library].version` records `{}` (path: {})",
                        pkg.name,
                        cfg.package,
                        inst.version,
                        inst.source,
                        cfg.version,
                        inst.path.join(" -> ")
                    ),
                    repair: format!(
                        "align `{}` to `{}` across the workspace or record an approved pin move in `franken-stack.lock`",
                        cfg.package, cfg.version
                    ),
                });
            }
        }

        // Check `json.unlisted-binary`: if the binary links the JSON library, at least one
        // crate in its closure must belong to `[json_library].allowed_in`.
        let default_has_allowed = *closure_allowed_cache
            .entry((pkg.name.clone(), false))
            .or_insert_with(|| {
                closure_contains_allowed_crate(resolved_default, pkg_id, &cfg.allowed_in)
            });
        let all_has_allowed = if let Some(ra) = resolved_all {
            *closure_allowed_cache
                .entry((pkg.name.clone(), true))
                .or_insert_with(|| closure_contains_allowed_crate(ra, pkg_id, &cfg.allowed_in))
        } else {
            default_has_allowed
        };

        let unlisted_instance = if !default_instances.is_empty() && !default_has_allowed {
            Some((&default_instances[0], "default"))
        } else if !all_instances.is_empty() && !all_has_allowed {
            Some((&all_instances[0], "all-features"))
        } else {
            None
        };
        if let Some((inst, mode)) = unlisted_instance
            && !WORKER_PACKAGES.contains(&pkg.name.as_str())
        {
            findings.push(Finding {
                rule: RULE_JSON_UNLISTED_BINARY,
                subject: format!("{bin_name} -> {}", cfg.package),
                path: rel_manifest.clone(),
                line: None,
                message: format!(
                    "binary `{bin_name}` (package `{}`) links `{}` `{}` under {mode} resolution although no crate in its closure is in `[json_library].allowed_in` ({:?}); path: {}",
                    pkg.name,
                    cfg.package,
                    inst.version,
                    cfg.allowed_in,
                    inst.path.join(" -> ")
                ),
                repair: format!(
                    "remove `{}` from `{bin_name}`'s dependency closure (only binaries linking one of {:?} may link `{}`)",
                    cfg.package, cfg.allowed_in, cfg.package
                ),
            });
        }

        // Compute the binary's unified feature set and feature -> enabler path map.
        let (actual_features, enabler_map) = merge_instance_features(&default_instances);
        let (all_features_vec, _) = merge_instance_features(&all_instances);

        // Check `json.feature-drift` against `[json_library.features]`.
        let lock_key = lookup_binary_feature_key(ws, &bin_name, &cfg.features);
        match lock_key {
            None => {
                findings.push(Finding {
                    rule: RULE_JSON_FEATURE_DRIFT,
                    subject: format!("{bin_name}:missing-key"),
                    path: "franken-stack.lock".to_owned(),
                    line: None,
                    message: format!(
                        "binary `{bin_name}` (workspace `{}`, package `{}`) has no key in `[json_library.features]` of `franken-stack.lock` (resolved `{}` features: {:?})",
                        ws.name, pkg.name, cfg.package, actual_features
                    ),
                    repair: format!(
                        "add `{bin_name} = {:?}` to `[json_library.features]` in `franken-stack.lock` after reviewing the unified feature set",
                        actual_features
                    ),
                });
            }
            Some(expected_raw) => {
                let actual_set: BTreeSet<&str> =
                    actual_features.iter().map(String::as_str).collect();
                let expected_set: BTreeSet<&str> =
                    expected_raw.iter().map(String::as_str).collect();

                let added: Vec<&str> = actual_set.difference(&expected_set).copied().collect();
                let removed: Vec<&str> = expected_set.difference(&actual_set).copied().collect();

                if !added.is_empty() || !removed.is_empty() {
                    let mut parts = Vec::new();
                    if !added.is_empty() {
                        let added_desc: Vec<String> = added
                            .iter()
                            .map(|f| match enabler_map.get(*f) {
                                Some(path) if !path.is_empty() => {
                                    format!("`{f}` (enabled via {})", path.join(" -> "))
                                }
                                _ => format!("`{f}`"),
                            })
                            .collect();
                        parts.push(format!("added: {}", added_desc.join(", ")));
                    }
                    if !removed.is_empty() {
                        let rem_desc: Vec<String> =
                            removed.iter().map(|f| format!("`{f}`")).collect();
                        parts.push(format!("removed: {}", rem_desc.join(", ")));
                    }
                    let expected_sorted: Vec<&str> = expected_set.iter().copied().collect();
                    findings.push(Finding {
                        rule: RULE_JSON_FEATURE_DRIFT,
                        subject: format!("{bin_name}:features"),
                        path: rel_manifest.clone(),
                        line: None,
                        message: format!(
                            "binary `{bin_name}` `{}` unified feature set drifted ({}): resolved {:?}, stack lock expects {:?}",
                            cfg.package,
                            parts.join("; "),
                            actual_features,
                            expected_sorted
                        ),
                        repair: format!(
                            "either remove the dependency changing `{}` features or record a pin move updating `[json_library.features].{bin_name}` in `franken-stack.lock` and re-run the golden corpus",
                            cfg.package
                        ),
                    });
                }
            }
        }

        let (ver_str, src_str) = match default_instances.len() {
            0 => ("none".to_owned(), "none".to_owned()),
            1 => (
                default_instances[0].version.clone(),
                default_instances[0].source.clone(),
            ),
            _ => (
                default_instances
                    .iter()
                    .map(|i| i.version.as_str())
                    .collect::<Vec<_>>()
                    .join(","),
                "multiple".to_owned(),
            ),
        };

        binary_facts.push(BinaryJsonFact {
            workspace: ws.name.clone(),
            package: pkg.name.clone(),
            binary: bin_name,
            library: cfg.package.clone(),
            count: default_instances.len(),
            all_features_count: all_instances.len(),
            version: ver_str,
            source: src_str,
            features: actual_features,
            all_features: all_features_vec,
            packages: default_instances,
        });
    }

    (binary_facts, ws_unified)
}

// ============================================================================
// Direct outside-boundary check (`json.direct-outside-boundary`)
// ============================================================================

fn crate_in_allowed_list(pkg_name: &str, rel_dir: Option<&str>, allowed_in: &[String]) -> bool {
    allowed_in.iter().any(|allowed| {
        allowed == pkg_name
            || rel_dir.is_some_and(|d| d == allowed)
            || allowed
                .rsplit_once('/')
                .is_some_and(|(_, tail)| tail == pkg_name)
    })
}

fn check_direct_outside_boundary(
    declared_members: &[PackageMeta],
    cfg: &JsonLibraryTable,
    findings: &mut Vec<Finding>,
) {
    for pkg in declared_members {
        if crate_in_allowed_list(&pkg.name, Some(&pkg.rel_dir), &cfg.allowed_in) {
            continue;
        }
        for dep in &pkg.dependencies {
            if dep.kind != DepKind::Normal {
                continue;
            }
            if dep.name == cfg.package || dep.name == "serde" {
                findings.push(Finding {
                    rule: RULE_JSON_DIRECT_OUTSIDE_BOUNDARY,
                    subject: format!("{} -> {}", pkg.name, dep.name),
                    path: pkg.rel_manifest.clone(),
                    line: None,
                    message: format!(
                        "crate `{}` declares a direct normal dependency on `{}` outside `[json_library].allowed_in` ({:?})",
                        pkg.name, dep.name, cfg.allowed_in
                    ),
                    repair: format!(
                        "remove `{}` from `{}`; only the listed boundary crates may directly depend on `{}` or `serde`",
                        dep.name, pkg.rel_manifest, cfg.package
                    ),
                });
            }
        }
    }
}

// ============================================================================
// Exact-pin conflict inspection (`json.exact-pin-conflict`)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ExactPinOrigin {
    req: String,
    pkg_name: String,
    manifest: String,
}

fn collect_declared_and_path_exact_pins(
    repo_root: &Path,
    declared_members: &[PackageMeta],
    lib_pkg: &str,
) -> Vec<ExactPinOrigin> {
    let mut visited_manifests: BTreeSet<PathBuf> = BTreeSet::new();
    let mut queue: VecDeque<PathBuf> = VecDeque::new();
    let mut pins: BTreeSet<ExactPinOrigin> = BTreeSet::new();

    for m in declared_members {
        for dep in &m.dependencies {
            if dep.name == lib_pkg {
                for exact_req in exact_pin_comparators(&dep.req) {
                    pins.insert(ExactPinOrigin {
                        req: exact_req,
                        pkg_name: m.name.clone(),
                        manifest: m.rel_manifest.clone(),
                    });
                }
            }
            if let Some(ref p) = dep.path {
                let target_manifest = p.join("Cargo.toml");
                if target_manifest.is_file() && visited_manifests.insert(target_manifest.clone()) {
                    queue.push_back(target_manifest);
                }
            }
        }
        visited_manifests.insert(m.manifest_path.clone());
    }

    // Recursively walk local path dependencies' Cargo.toml files (e.g. a planted sibling or
    // optional dummy crate) to collect all exact pins even when Cargo resolver failed.
    while let Some(manifest_path) = queue.pop_front() {
        let Ok(bytes) = fs::read(&manifest_path) else {
            continue;
        };
        let Ok(root) = toml::parse(&bytes) else {
            continue;
        };
        let pkg_name = root
            .get("package")
            .and_then(Value::as_table)
            .and_then(|t| t.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("<unknown>")
            .to_owned();
        let pkg_dir = manifest_path.parent().unwrap_or(Path::new("."));
        let rel_manifest = manifest_path
            .strip_prefix(repo_root)
            .map(normalize_rel_path)
            .unwrap_or_else(|_| normalize_rel_path(&manifest_path));

        for section in ["dependencies", "build-dependencies", "dev-dependencies"] {
            if let Some(dep_tbl) = root.get(section).and_then(Value::as_table) {
                collect_pins_from_dep_table(
                    dep_tbl,
                    &pkg_name,
                    &rel_manifest,
                    pkg_dir,
                    lib_pkg,
                    &mut visited_manifests,
                    &mut queue,
                    &mut pins,
                );
            }
        }
        if let Some(target_tbl) = root.get("target").and_then(Value::as_table) {
            for (_, target_sp) in target_tbl.iter() {
                if let Some(tt) = target_sp.value.as_table() {
                    for section in ["dependencies", "build-dependencies", "dev-dependencies"] {
                        if let Some(dep_tbl) = tt.get(section).and_then(Value::as_table) {
                            collect_pins_from_dep_table(
                                dep_tbl,
                                &pkg_name,
                                &rel_manifest,
                                pkg_dir,
                                lib_pkg,
                                &mut visited_manifests,
                                &mut queue,
                                &mut pins,
                            );
                        }
                    }
                }
            }
        }
    }

    pins.into_iter().collect()
}

#[allow(clippy::too_many_arguments)]
fn collect_pins_from_dep_table(
    dep_tbl: &Table,
    pkg_name: &str,
    rel_manifest: &str,
    pkg_dir: &Path,
    lib_pkg: &str,
    visited_manifests: &mut BTreeSet<PathBuf>,
    queue: &mut VecDeque<PathBuf>,
    pins: &mut BTreeSet<ExactPinOrigin>,
) {
    for (dep_key, sp) in dep_tbl.iter() {
        match &sp.value {
            Value::Str(req) => {
                if dep_key == lib_pkg {
                    for exact_req in exact_pin_comparators(req) {
                        pins.insert(ExactPinOrigin {
                            req: exact_req,
                            pkg_name: pkg_name.to_owned(),
                            manifest: rel_manifest.to_owned(),
                        });
                    }
                }
            }
            Value::Table(dt) => {
                let actual_name = dt
                    .get("package")
                    .and_then(Value::as_str)
                    .unwrap_or(dep_key.as_str());
                if actual_name == lib_pkg
                    && let Some(req) = dt.get("version").and_then(Value::as_str)
                {
                    for exact_req in exact_pin_comparators(req) {
                        pins.insert(ExactPinOrigin {
                            req: exact_req,
                            pkg_name: pkg_name.to_owned(),
                            manifest: rel_manifest.to_owned(),
                        });
                    }
                }
                if let Some(path_str) = dt.get("path").and_then(Value::as_str) {
                    let target_manifest = pkg_dir.join(path_str).join("Cargo.toml");
                    let clean = fs::canonicalize(&target_manifest).unwrap_or(target_manifest);
                    if clean.is_file() && visited_manifests.insert(clean.clone()) {
                        queue.push_back(clean);
                    }
                }
            }
            _ => {}
        }
    }
}

fn check_resolved_exact_pin_conflicts(
    repo_root: &Path,
    ws: &WorkspaceRoot,
    declared_members: &[PackageMeta],
    resolved_all: &ResolvedWorkspace,
    cfg: &JsonLibraryTable,
    findings: &mut Vec<Finding>,
) {
    let mut pins: BTreeSet<ExactPinOrigin> = BTreeSet::new();

    // Collect exact pins across all resolved packages in the all-features closure.
    for pkg in resolved_all.packages.values() {
        let rel_manifest = pkg
            .manifest_path
            .strip_prefix(repo_root)
            .map(normalize_rel_path)
            .unwrap_or_else(|_| normalize_rel_path(&pkg.manifest_path));
        for dep in &pkg.dependencies {
            if dep.name == cfg.package {
                for exact_req in exact_pin_comparators(&dep.req) {
                    pins.insert(ExactPinOrigin {
                        req: exact_req,
                        pkg_name: pkg.name.clone(),
                        manifest: rel_manifest.clone(),
                    });
                }
            }
        }
    }
    // Also include declared workspace members and path-reachable optional deps.
    for p in collect_declared_and_path_exact_pins(repo_root, declared_members, &cfg.package) {
        pins.insert(p);
    }

    let pin_vec: Vec<ExactPinOrigin> = pins.into_iter().collect();
    let distinct_reqs: BTreeSet<&str> = pin_vec.iter().map(|p| p.req.as_str()).collect();
    if distinct_reqs.len() >= 2 {
        let manifest_rel = if ws.rel_dir.is_empty() {
            "Cargo.toml".to_owned()
        } else {
            format!("{}/Cargo.toml", ws.rel_dir)
        };
        let summary = format_exact_pin_summary(&pin_vec);
        findings.push(Finding {
            rule: RULE_JSON_EXACT_PIN_CONFLICT,
            subject: format!("{}:{}", ws.name, cfg.package),
            path: manifest_rel,
            line: None,
            message: format!(
                "workspace `{}` has conflicting exact requirements on `{}` under all-features resolution: {summary}",
                ws.name, cfg.package
            ),
            repair: EXACT_PIN_REPAIR.to_owned(),
        });
    }
}

fn exact_pin_comparators(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if let Ok(req) = semver::VersionReq::parse(trimmed) {
        req.comparators
            .into_iter()
            .filter(|c| c.op == semver::Op::Exact)
            .map(|c| c.to_string())
            .collect()
    } else if let Some(rest) = trimmed.strip_prefix('=')
        && !rest.trim().is_empty()
        && !trimmed.contains(',')
    {
        vec![format!("={}", rest.trim())]
    } else {
        Vec::new()
    }
}

fn format_exact_pin_summary(pins: &[ExactPinOrigin]) -> String {
    pins.iter()
        .map(|p| format!("`{}` required by `{}` ({})", p.req, p.pkg_name, p.manifest))
        .collect::<Vec<_>>()
        .join("; ")
}

fn detail_mentions_package(detail: &str, pkg_name: &str) -> bool {
    detail.contains(&format!("`{pkg_name}`"))
        || detail.contains(&format!(" {pkg_name} "))
        || detail.contains(&format!("for package `{pkg_name}"))
        || detail.contains(&format!("{pkg_name} v"))
}

fn compact_detail(detail: &str) -> String {
    detail
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(6)
        .collect::<Vec<_>>()
        .join(" | ")
}

// ============================================================================
// Per-binary `cargo tree -e features -i <lib>` query & parser
// ============================================================================

fn query_package_json_instances(
    ws: &WorkspaceRoot,
    pkg_name: &str,
    lib_pkg: &str,
    resolved: &ResolvedWorkspace,
    all_features: bool,
) -> Result<Vec<JsonLibInstance>, String> {
    match run_cargo_tree_invert_features(ws, pkg_name, lib_pkg, all_features) {
        CargoTreeInvertResult::NotInClosure => Ok(Vec::new()),
        CargoTreeInvertResult::Matched(stdout) => {
            let mut out = Vec::new();
            if let Some(inst) =
                parse_cargo_tree_invert_features(&stdout, lib_pkg, pkg_name, resolved)
            {
                out.push(inst);
            }
            Ok(out)
        }
        CargoTreeInvertResult::Ambiguous(_) => {
            // Cargo refused bare `<lib_pkg>` because the closure holds > 1 matching package.
            // Retry per `<lib_pkg>@<version>` (falling back to full package ID if two sources
            // share one version), per N34-04 step 2.
            let mut versions: BTreeSet<&str> = BTreeSet::new();
            let mut matching_ids: Vec<(&str, &str)> = Vec::new();
            for pkg in resolved.packages.values() {
                if pkg.name == lib_pkg {
                    versions.insert(pkg.version.as_str());
                    matching_ids.push((pkg.version.as_str(), pkg.id.as_str()));
                }
            }
            let mut instances = Vec::new();
            for ver in versions {
                let spec = format!("{lib_pkg}@{ver}");
                match run_cargo_tree_invert_features(ws, pkg_name, &spec, all_features) {
                    CargoTreeInvertResult::Matched(stdout) => {
                        if let Some(inst) =
                            parse_cargo_tree_invert_features(&stdout, lib_pkg, pkg_name, resolved)
                        {
                            instances.push(inst);
                        }
                    }
                    CargoTreeInvertResult::NotInClosure => {}
                    CargoTreeInvertResult::Ambiguous(_) => {
                        for &(v, id) in &matching_ids {
                            if v != ver {
                                continue;
                            }
                            if let CargoTreeInvertResult::Matched(stdout) =
                                run_cargo_tree_invert_features(ws, pkg_name, id, all_features)
                                && let Some(inst) = parse_cargo_tree_invert_features(
                                    &stdout, lib_pkg, pkg_name, resolved,
                                )
                            {
                                instances.push(inst);
                            }
                        }
                    }
                    CargoTreeInvertResult::Failed(e) => return Err(e),
                }
            }
            instances.sort_by(|a, b| {
                a.version
                    .cmp(&b.version)
                    .then_with(|| a.source.cmp(&b.source))
            });
            Ok(instances)
        }
        CargoTreeInvertResult::Failed(e) => Err(e),
    }
}

#[derive(Debug, Clone)]
enum TreeEntryKind {
    LibRoot { version: String, source: String },
    LibFeature(String),
    Package { name: String },
}

#[derive(Debug, Clone)]
struct ParsedTreeLine {
    depth: usize,
    kind: TreeEntryKind,
    deduped: bool,
}

/// Parse `cargo tree -p <target_pkg> -e features -i <lib_pkg> --prefix depth` stdout into
/// one [`JsonLibInstance`] containing exact version, source, sorted unified features
/// (excluding meta-feature `"default"`), a dependency path from `target_pkg` to `lib_pkg`,
/// and for every enabled feature a dependency path from `target_pkg` ending at the enabling crate.
#[must_use]
pub fn parse_cargo_tree_invert_features(
    stdout: &str,
    lib_pkg: &str,
    target_pkg: &str,
    resolved: &ResolvedWorkspace,
) -> Option<JsonLibInstance> {
    let mut lines: Vec<ParsedTreeLine> = Vec::new();
    for raw in stdout.lines() {
        let trimmed = raw.trim_end();
        if trimmed.is_empty() {
            continue;
        }
        let digit_len = trimmed.bytes().take_while(u8::is_ascii_digit).count();
        if digit_len == 0 {
            continue;
        }
        let Ok(depth) = trimmed[..digit_len].parse::<usize>() else {
            continue;
        };
        let rest_raw = trimmed[digit_len..].trim();
        let (rest, deduped) = match rest_raw.strip_suffix("(*)") {
            Some(r) => (r.trim_end(), true),
            None => (rest_raw, false),
        };
        let rest = rest
            .strip_suffix("(command-line)")
            .map(str::trim_end)
            .unwrap_or(rest);

        if depth == 0 {
            let (name, version, path_hint) = parse_tree_pkg_header(rest)?;
            if name != lib_pkg {
                continue;
            }
            let source = resolve_source_label(lib_pkg, &version, path_hint.as_deref(), resolved);
            lines.push(ParsedTreeLine {
                depth,
                kind: TreeEntryKind::LibRoot { version, source },
                deduped,
            });
            continue;
        }

        if let Some((feat_pkg, feat_name)) = parse_tree_feature_line(rest) {
            if feat_pkg == lib_pkg {
                lines.push(ParsedTreeLine {
                    depth,
                    kind: TreeEntryKind::LibFeature(feat_name),
                    deduped,
                });
            } else {
                // Feature node of an intermediate/enabling crate (e.g. `dummy feature "default"`):
                // treat as its owning package so chains remain clean crate-to-crate paths.
                lines.push(ParsedTreeLine {
                    depth,
                    kind: TreeEntryKind::Package { name: feat_pkg },
                    deduped,
                });
            }
            continue;
        }

        if let Some((pkg_name, _, _)) = parse_tree_pkg_header(rest) {
            lines.push(ParsedTreeLine {
                depth,
                kind: TreeEntryKind::Package { name: pkg_name },
                deduped,
            });
        }
    }

    let (root_ver, root_src) = lines.iter().find_map(|l| match &l.kind {
        TreeEntryKind::LibRoot { version, source } => Some((version.clone(), source.clone())),
        _ => None,
    })?;

    // Pass 1: for every package line, walk its inverted subtree to collect a canonical chain
    // `[target_pkg, ..., pkg_name]` (starts at target binary package, ends at `pkg_name`).
    // Also record every feature of `lib_pkg` and direct dependency edges on `lib_pkg`.
    let mut pkg_paths_to_target: BTreeMap<String, Vec<String>> = BTreeMap::new();
    pkg_paths_to_target.insert(target_pkg.to_owned(), vec![target_pkg.to_owned()]);

    let mut features_set: BTreeSet<String> = BTreeSet::new();
    let mut feature_direct_enablers: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut feature_implied_by: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut direct_dependents_of_lib: BTreeSet<String> = BTreeSet::new();

    // Maintain active ancestor stack indexed by depth.
    let mut stack: Vec<TreeEntryKind> = Vec::new();
    for (idx, entry) in lines.iter().enumerate() {
        while stack.len() > entry.depth {
            stack.pop();
        }
        let is_leaf = lines
            .get(idx + 1)
            .is_none_or(|next| next.depth <= entry.depth);

        match &entry.kind {
            TreeEntryKind::LibFeature(feat) => {
                if feat != "default" {
                    features_set.insert(feat.clone());
                }
                if let Some(TreeEntryKind::LibFeature(parent_feat)) = stack.last()
                    && parent_feat != feat
                {
                    feature_implied_by
                        .entry(parent_feat.clone())
                        .or_default()
                        .insert(feat.clone());
                }
            }
            TreeEntryKind::Package { name, .. } => {
                // If parent is `LibRoot`, `name` depends directly on `lib_pkg`.
                if let Some(TreeEntryKind::LibRoot { .. }) = stack.last() {
                    direct_dependents_of_lib.insert(name.clone());
                }
                // If parent is `LibFeature(f)` (possibly nested under other `LibFeature`s),
                // `name` enables every `LibFeature` directly above it on the stack!
                if matches!(stack.last(), Some(TreeEntryKind::LibFeature(_))) {
                    for anc in stack.iter().rev() {
                        match anc {
                            TreeEntryKind::LibFeature(f) => {
                                feature_direct_enablers
                                    .entry(f.clone())
                                    .or_default()
                                    .insert(name.clone());
                            }
                            TreeEntryKind::LibRoot { .. } => break,
                            TreeEntryKind::Package { .. } => break,
                        }
                    }
                    direct_dependents_of_lib.insert(name.clone());
                }
            }
            TreeEntryKind::LibRoot { .. } => {}
        }

        stack.push(entry.kind.clone());

        // When a non-deduped leaf reaches `target_pkg` (or any package at the bottom of an
        // expanded chain), record `[target_pkg, ..., anc_pkg]` for every package ancestor on the stack.
        if !entry.deduped && is_leaf {
            let mut pkg_chain: Vec<String> = Vec::new();
            for node in &stack {
                if let TreeEntryKind::Package { name, .. } = node
                    && pkg_chain.last().map(String::as_str) != Some(name.as_str())
                {
                    pkg_chain.push(name.clone());
                }
            }
            // In inverted tree, `pkg_chain` is `[enabler, ..., target_pkg]`.
            if pkg_chain.last().map(String::as_str) == Some(target_pkg) {
                for pos in 0..pkg_chain.len() {
                    let mut forward: Vec<String> = pkg_chain[pos..].iter().rev().cloned().collect();
                    forward.dedup();
                    let end_pkg = pkg_chain[pos].clone();
                    update_shortest_path(&mut pkg_paths_to_target, end_pkg, forward);
                }
            }
        }
    }

    // Pass 2: propagate paths through inverted package edges for any package whose first
    // expansion hit a deduped `(*)` child further down the tree.
    let mut inverted_parents: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut stack2: Vec<TreeEntryKind> = Vec::new();
    for entry in &lines {
        while stack2.len() > entry.depth {
            stack2.pop();
        }
        if let (
            Some(TreeEntryKind::Package { name: parent, .. }),
            TreeEntryKind::Package { name: child, .. },
        ) = (stack2.last(), &entry.kind)
            && parent != child
        {
            inverted_parents
                .entry(parent.clone())
                .or_default()
                .insert(child.clone());
        }
        stack2.push(entry.kind.clone());
    }

    // Fixed-point relaxation (at most a handful of hops) so `(*)` nodes inherit paths to `target_pkg`.
    for _ in 0..16 {
        let mut changed = false;
        for (pkg, toward_target) in &inverted_parents {
            for next_pkg in toward_target {
                if let Some(base_path) = pkg_paths_to_target.get(next_pkg).cloned() {
                    let mut candidate = base_path;
                    if candidate.last().map(String::as_str) != Some(pkg.as_str()) {
                        candidate.push(pkg.clone());
                    }
                    if update_shortest_path(&mut pkg_paths_to_target, pkg.clone(), candidate) {
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    // Propagate enablers through `parent_feat <- child_feat` (handles `(*)` deduped feature nodes).
    for _ in 0..8 {
        let mut changed = false;
        for (parent_feat, child_feats) in &feature_implied_by {
            for child_feat in child_feats {
                if let Some(enablers) = feature_direct_enablers.get(child_feat).cloned() {
                    let slot = feature_direct_enablers
                        .entry(parent_feat.clone())
                        .or_default();
                    for e in enablers {
                        if slot.insert(e) {
                            changed = true;
                        }
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    // Build feature -> enabler path (`[target_pkg, ..., enabling_crate]`).
    let mut feature_enablers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (feat, enablers) in &feature_direct_enablers {
        if feat == "default" {
            continue;
        }
        let mut best: Option<Vec<String>> = None;
        for enabler in enablers {
            let candidate = pkg_paths_to_target
                .get(enabler)
                .cloned()
                .unwrap_or_else(|| {
                    if enabler == target_pkg {
                        vec![target_pkg.to_owned()]
                    } else {
                        vec![target_pkg.to_owned(), enabler.clone()]
                    }
                });
            let replace = match &best {
                None => true,
                Some(prev) => {
                    candidate.len() < prev.len()
                        || (candidate.len() == prev.len() && candidate < *prev)
                }
            };
            if replace {
                best = Some(candidate);
            }
        }
        if let Some(p) = best {
            feature_enablers.insert(feat.clone(), p);
        }
    }

    // Build one dependency path from `target_pkg` to `lib_pkg@root_ver`.
    let mut best_lib_path: Option<Vec<String>> = None;
    for dep_pkg in &direct_dependents_of_lib {
        let mut candidate = pkg_paths_to_target
            .get(dep_pkg)
            .cloned()
            .unwrap_or_else(|| {
                if dep_pkg == target_pkg {
                    vec![target_pkg.to_owned()]
                } else {
                    vec![target_pkg.to_owned(), dep_pkg.clone()]
                }
            });
        candidate.push(format!("{lib_pkg}@{root_ver}"));
        let replace = match &best_lib_path {
            None => true,
            Some(prev) => {
                candidate.len() < prev.len() || (candidate.len() == prev.len() && candidate < *prev)
            }
        };
        if replace {
            best_lib_path = Some(candidate);
        }
    }
    let path = best_lib_path
        .unwrap_or_else(|| vec![target_pkg.to_owned(), format!("{lib_pkg}@{root_ver}")]);

    Some(JsonLibInstance {
        version: root_ver,
        source: root_src,
        features: features_set.into_iter().collect(),
        path,
        feature_enablers,
    })
}

fn update_shortest_path(
    map: &mut BTreeMap<String, Vec<String>>,
    key: String,
    candidate: Vec<String>,
) -> bool {
    match map.get(&key) {
        None => {
            map.insert(key, candidate);
            true
        }
        Some(prev)
            if candidate.len() < prev.len()
                || (candidate.len() == prev.len() && candidate < *prev) =>
        {
            map.insert(key, candidate);
            true
        }
        Some(_) => false,
    }
}

fn parse_tree_feature_line(rest: &str) -> Option<(String, String)> {
    let (pkg, after) = rest.split_once(" feature \"")?;
    let feat = after.split('"').next()?;
    let pkg_name = pkg.trim();
    if pkg_name.is_empty() || feat.is_empty() {
        return None;
    }
    Some((pkg_name.to_owned(), feat.to_owned()))
}

fn parse_tree_pkg_header(rest: &str) -> Option<(String, String, Option<String>)> {
    let mut parts = rest.split_whitespace();
    let name = parts.next()?.to_owned();
    let ver_tok = parts.next()?;
    let version = ver_tok.strip_prefix('v')?.to_owned();
    let path_hint = rest.find('(').and_then(|s| {
        let tail = &rest[s + 1..];
        let end = tail.find(')')?;
        let inner = tail[..end].trim();
        if inner.is_empty() || inner == "*" || inner == "proc-macro" {
            None
        } else {
            Some(inner.to_owned())
        }
    });
    Some((name, version, path_hint))
}

fn resolve_source_label(
    lib_pkg: &str,
    version: &str,
    path_hint: Option<&str>,
    resolved: &ResolvedWorkspace,
) -> String {
    if let Some(p) = path_hint {
        return format!("path:{p}");
    }
    for pkg in resolved.packages.values() {
        if pkg.name == lib_pkg && pkg.version == version {
            if let Some(ref src) = pkg.source {
                return src.clone();
            }
            if let Some(ref rel) = pkg.rel_dir {
                return format!("path:{rel}");
            }
            if let Some(ref sib) = pkg.sibling_rel_path {
                return format!("path:{sib}");
            }
            return format!("path:{}", normalize_rel_path(&pkg.manifest_path));
        }
    }
    "crates-io".to_owned()
}

// ============================================================================
// Graph helpers (closure boundary check, workspace-unified facts, fallback walk)
// ============================================================================

fn closure_contains_allowed_crate(
    resolved: &ResolvedWorkspace,
    root_pkg_id: &str,
    allowed_in: &[String],
) -> bool {
    let mut visited: BTreeSet<&str> = BTreeSet::new();
    let mut queue: VecDeque<&str> = VecDeque::new();
    visited.insert(root_pkg_id);
    queue.push_back(root_pkg_id);

    while let Some(cur) = queue.pop_front() {
        if let Some(pkg) = resolved.packages.get(cur)
            && crate_in_allowed_list(&pkg.name, pkg.rel_dir.as_deref(), allowed_in)
        {
            return true;
        }
        if let Some(node) = resolved.nodes.get(cur) {
            for dep in &node.deps {
                let is_non_dev = dep
                    .dep_kinds
                    .iter()
                    .any(|k| matches!(k, DepKind::Normal | DepKind::Build));
                if is_non_dev && visited.insert(dep.pkg.as_str()) {
                    queue.push_back(dep.pkg.as_str());
                }
            }
        }
    }
    false
}

fn collect_workspace_unified(
    resolved: &ResolvedWorkspace,
    lib_pkg: &str,
) -> WorkspaceUnifiedJsonFact {
    let mut versions: BTreeSet<String> = BTreeSet::new();
    let mut features: BTreeSet<String> = BTreeSet::new();
    for (id, pkg) in &resolved.packages {
        if pkg.name != lib_pkg {
            continue;
        }
        versions.insert(pkg.version.clone());
        if let Some(node) = resolved.nodes.get(id) {
            for f in &node.features {
                if f != "default" {
                    features.insert(f.clone());
                }
            }
        }
    }
    WorkspaceUnifiedJsonFact {
        versions: versions.into_iter().collect(),
        features: features.into_iter().collect(),
    }
}

fn fallback_resolved_instances(
    resolved: &ResolvedWorkspace,
    root_pkg_id: &str,
    lib_pkg: &str,
) -> Vec<JsonLibInstance> {
    let mut visited: BTreeSet<&str> = BTreeSet::new();
    let mut queue: VecDeque<(&str, Vec<String>)> = VecDeque::new();
    let root_name = resolved
        .packages
        .get(root_pkg_id)
        .map(|p| p.name.clone())
        .unwrap_or_else(|| root_pkg_id.to_owned());
    visited.insert(root_pkg_id);
    queue.push_back((root_pkg_id, vec![root_name]));

    let mut out = Vec::new();
    while let Some((cur, path)) = queue.pop_front() {
        if let Some(pkg) = resolved.packages.get(cur)
            && pkg.name == lib_pkg
        {
            let feats: Vec<String> = resolved
                .nodes
                .get(cur)
                .map(|n| {
                    n.features
                        .iter()
                        .filter(|f| f.as_str() != "default")
                        .cloned()
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect()
                })
                .unwrap_or_default();
            let src = pkg
                .source
                .clone()
                .unwrap_or_else(|| format!("path:{}", normalize_rel_path(&pkg.manifest_path)));
            out.push(JsonLibInstance {
                version: pkg.version.clone(),
                source: src,
                features: feats,
                path,
                feature_enablers: BTreeMap::new(),
            });
            continue;
        }
        if let Some(node) = resolved.nodes.get(cur) {
            for dep in &node.deps {
                let is_non_dev = dep
                    .dep_kinds
                    .iter()
                    .any(|k| matches!(k, DepKind::Normal | DepKind::Build));
                if is_non_dev && visited.insert(dep.pkg.as_str()) {
                    let mut next_path = path.clone();
                    if let Some(dp) = resolved.packages.get(&dep.pkg) {
                        next_path.push(dp.name.clone());
                    } else {
                        next_path.push(dep.pkg.clone());
                    }
                    queue.push_back((dep.pkg.as_str(), next_path));
                }
            }
        }
    }
    out.sort_by(|a, b| {
        a.version
            .cmp(&b.version)
            .then_with(|| a.source.cmp(&b.source))
    });
    out
}

fn merge_instance_features(
    instances: &[JsonLibInstance],
) -> (Vec<String>, BTreeMap<String, Vec<String>>) {
    let mut feats: BTreeSet<String> = BTreeSet::new();
    let mut enablers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for inst in instances {
        for f in &inst.features {
            feats.insert(f.clone());
        }
        for (f, p) in &inst.feature_enablers {
            update_shortest_path(&mut enablers, f.clone(), p.clone());
        }
    }
    (feats.into_iter().collect(), enablers)
}

fn lookup_binary_feature_key<'a>(
    ws: &WorkspaceRoot,
    bin_name: &str,
    map: &'a BTreeMap<String, Vec<String>>,
) -> Option<&'a Vec<String>> {
    let scoped = format!("{}/{bin_name}", ws.name);
    map.get(&scoped).or_else(|| map.get(bin_name))
}

fn build_multiple_versions_finding(
    bin_name: &str,
    pkg_name: &str,
    rel_manifest: &str,
    lib_pkg: &str,
    mode: &str,
    instances: &[JsonLibInstance],
) -> Finding {
    let paths: Vec<String> = instances
        .iter()
        .map(|i| format!("{} ({}): {}", i.version, i.source, i.path.join(" -> ")))
        .collect();
    Finding {
        rule: RULE_JSON_MULTIPLE_VERSIONS,
        subject: format!("{bin_name} -> {lib_pkg}"),
        path: rel_manifest.to_owned(),
        line: None,
        message: format!(
            "binary `{bin_name}` (package `{pkg_name}`) links {} `{lib_pkg}` packages under {mode} resolution: {}",
            instances.len(),
            paths.join("; ")
        ),
        repair: format!(
            "unify `{lib_pkg}` to a single version matching `franken-stack.lock` `[json_library].version`"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_resolved() -> ResolvedWorkspace {
        ResolvedWorkspace {
            workspace_root: PathBuf::from("."),
            workspace_members: BTreeSet::new(),
            packages: BTreeMap::new(),
            nodes: BTreeMap::new(),
        }
    }

    #[test]
    fn parses_deduped_inverted_cargo_tree_with_enabler_paths() {
        let stdout = "\
0serde_json v1.0.154
1serde_json feature \"alloc\"
2serde_json feature \"preserve_order\"
3dummy-both v0.0.1 (/tmp/dummy-both)
4app-bin v0.0.1 (/tmp/app-bin)
1serde_json feature \"arbitrary_precision\"
2dummy-both v0.0.1 (/tmp/dummy-both) (*)
1serde_json feature \"default\"
2app-bin v0.0.1 (/tmp/app-bin)
1serde_json feature \"preserve_order\" (*)
1serde_json feature \"std\"
2serde_json feature \"default\" (*)
";
        let inst =
            parse_cargo_tree_invert_features(stdout, "serde_json", "app-bin", &empty_resolved())
                .expect("parses inverted tree");
        assert_eq!(inst.version, "1.0.154");
        assert_eq!(
            inst.features,
            vec!["alloc", "arbitrary_precision", "preserve_order", "std"]
        );
        assert_eq!(
            inst.feature_enablers.get("preserve_order"),
            Some(&vec!["app-bin".to_owned(), "dummy-both".to_owned()])
        );
        assert_eq!(
            inst.feature_enablers.get("arbitrary_precision"),
            Some(&vec!["app-bin".to_owned(), "dummy-both".to_owned()])
        );
    }

    #[test]
    fn json_library_hook_validates_semver_and_duplicates() {
        let hook = JsonLibraryHook;
        let base = crate::stack::lock::parse_bytes(
            b"toolchain = \"nightly-2026-08-31\"\n\n\
              [json_library]\n\
              package = \"serde_json\"\n\
              version = \"1.0.154\"\n\
              allowed_in = [\"frob-io\"]\n\n\
              [json_library.features]\n\
              frob = [\"std\"]\n\n\
              [[foundation]]\n\
              id = \"FD-FSIM\"\n\
              name = \"frankensim\"\n\
              posture = \"consume-path\"\n\
              path = \"../frankensim\"\n\
              git_rev = \"0123456789abcdef0123456789abcdef01234567\"\n\
              toolchain = \"nightly-2026-08-31\"\n\
              features = [\"referee\", \"geometry\", \"ledger\"]\n\
              confined_to = [\"frob-fsim\", \"bedrock-direct\"]\n\
              admission_gate = \"INT-FSIM-01\"\n\
              receipt = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n\
              fallback = \"fallback\"\n",
        )
        .expect("valid lock");
        hook.validate(&base)
            .expect("valid json_library passes hook");

        let mut bad_ver = base.clone();
        bad_ver.json_library.as_mut().unwrap().version = "^1.0".to_owned();
        assert!(hook.validate(&bad_ver).is_err());

        let mut dup_feat = base;
        dup_feat
            .json_library
            .as_mut()
            .unwrap()
            .features
            .insert("frob".to_owned(), vec!["std".to_owned(), "std".to_owned()]);
        assert!(hook.validate(&dup_feat).is_err());
    }

    #[test]
    fn exact_pin_comparators_normalizes_whitespace_and_detects_compound_pins() {
        assert_eq!(exact_pin_comparators("=1.0.154"), vec!["=1.0.154"]);
        assert_eq!(exact_pin_comparators("= 1.0.154"), vec!["=1.0.154"]);
        assert_eq!(exact_pin_comparators("=1.0.140, <2.0"), vec!["=1.0.140"]);
        assert_eq!(
            exact_pin_comparators("=1.0.140, = 1.0.154"),
            vec!["=1.0.140", "=1.0.154"]
        );
        assert!(exact_pin_comparators("^1.0.154").is_empty());
        assert!(exact_pin_comparators(">=1.0.154, <2.0").is_empty());
    }
}

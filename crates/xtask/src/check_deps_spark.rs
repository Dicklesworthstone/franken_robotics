#![deny(unsafe_code)]

//! Spark backend dependency policy (`N21c-24`, §21.19, `ADR-SPARK-01`, `INV-SPARK-01`, `OPEN-SPARK-5`).
//!
//! Enforces:
//! - `spark.gpu-links`: catch-all heuristic flagging any resolved dependency in core or Spark
//!   annexes whose `links` key names a GPU driver library (catches renamed/forked GPU crates
//!   that evade the package-name list).
//! - `spark.cuda-pin-not-exact`: inside `spark/frob-spark-cuda`, `cudarc` must be pinned to
//!   exact `=0.19.9` (`N21c-24` step 3).
//! - `spark.metal-direct-binding`: inside `spark/frob-spark-metal`, direct `metal` or
//!   `objc2-metal` bindings outside the `ft-kernel-metal` gateway are denied until `OPEN-SPARK-5`
//!   decides otherwise.
//! - `spark.annex-forbidden-package`: inside `spark-cuda` and `spark-metal`, reads the single
//!   authoritative `workspaces::FORBIDDEN_CORE_PACKAGES` table (keeping zero second deny list)
//!   and denies all route-excluded crates (such as `wgpu`, `ash`, `vulkano`, `opencl3`, `burn*`,
//!   `cubecl*`, `spirv-std`, `slang-*`) and cross-annex crates (such as `pyo3`, or `cudarc` in
//!   the Metal annex, or `ft-kernel-metal` in the CUDA annex).
//!
//! Core workspace package-name denies are enforced by `core.forbidden-package` (`N34p4-02`,
//! `check_deps::evaluate_core_forbidden_packages`) reading `workspaces::FORBIDDEN_CORE_PACKAGES`.
//!
//! Determinism class D0; zero `unsafe`; prints nothing (rule L-7).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use frob_core::registry::routes_not_taken::RoutesNotTakenRegistry;

use crate::crate_map::Finding;
use crate::metadata::{
    PackageMeta, ResolvedPackage, ResolvedWorkspace, WorkspaceKind, WorkspaceRoot,
};
use crate::workspaces::{self, ForbiddenPackage, ForbiddenReason};

/// Rule identifier for the catch-all GPU driver `links` heuristic (`N21c-24` step 2).
pub const RULE_SPARK_GPU_LINKS: &str = "spark.gpu-links";
/// Rule identifier for a non-exact or mismatched `cudarc` requirement in `spark-cuda` (`N21c-24` step 3).
pub const RULE_SPARK_CUDA_PIN_NOT_EXACT: &str = "spark.cuda-pin-not-exact";
/// Rule identifier for direct `metal` / `objc2-metal` dependency in `spark-metal` (`N21c-24` step 3, `OPEN-SPARK-5`).
pub const RULE_SPARK_METAL_DIRECT_BINDING: &str = "spark.metal-direct-binding";
/// Rule identifier for a route-excluded or wrong-annex crate in a Spark annex workspace (`N21c-24` step 3).
pub const RULE_SPARK_ANNEX_FORBIDDEN_PACKAGE: &str = "spark.annex-forbidden-package";

/// Exact `cudarc` version requirement mandated for `spark/frob-spark-cuda` (`N21c-24` step 3).
pub const SPARK_CUDA_REQUIRED_CUDARC_PIN: &str = "=0.19.9";

/// All Spark dependency-policy rule identifiers added by `N21c-24` (included in `check_deps::OWNED_RULES`).
pub const SPARK_POLICY_RULES: &[&str] = &[
    RULE_SPARK_GPU_LINKS,
    RULE_SPARK_CUDA_PIN_NOT_EXACT,
    RULE_SPARK_METAL_DIRECT_BINDING,
    RULE_SPARK_ANNEX_FORBIDDEN_PACKAGE,
];

/// Route identifier for direct Metal bindings (`registries/routes_not_taken.toml`).
pub const ROUTE_DIRECT_METAL: &str = "ROUTE-SPARK-DIRECT-METAL";

/// Catch-all heuristic matching Cargo `links` keys that name a GPU driver or graphics/compute API library.
///
/// Matches exact driver names or normalized `lib`-stripped prefixes/tokens without false-positiving
/// on unrelated system libraries (`glib`, `clang`, `zlib`, etc.).
#[must_use]
pub fn is_gpu_driver_links(links: &str) -> bool {
    let lower = links.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    let stripped = lower.strip_prefix("lib").unwrap_or(&lower);

    const EXACT_OR_TOKEN: &[&str] = &[
        "cuda", "cudart", "nvrtc", "cublas", "cublaslt", "cudnn", "cufft", "cusparse", "cusolver",
        "curand", "nvml", "nvtx", "optix", "metal", "moltenvk", "vulkan", "opencl", "rocm", "hip",
        "amdhip", "amdhip64", "hsa", "dxgi", "d3d12", "d3d11", "dxil", "wgpu", "webgpu", "spirv",
        "slang", "opengl", "opengl32", "gl", "egl", "gles", "glesv2", "cl",
    ];

    const PREFIXES: &[&str] = &[
        "cuda", "nvrtc", "cublas", "cudnn", "vulkan", "opencl", "rocm", "amdhip", "metal", "wgpu",
        "webgpu", "spirv", "slang", "d3d1",
    ];

    if EXACT_OR_TOKEN.contains(&stripped) {
        return true;
    }
    if PREFIXES.iter().any(|p| stripped.starts_with(p)) {
        return true;
    }
    stripped
        .split(['-', '_', '.'])
        .any(|tok| EXACT_OR_TOKEN.contains(&tok))
}

#[must_use]
fn is_cuda_annex(ws: &WorkspaceRoot) -> bool {
    ws.kind == WorkspaceKind::Annex
        && (ws.name == "spark-cuda" || ws.rel_dir == "spark/frob-spark-cuda")
}

#[must_use]
fn is_metal_annex(ws: &WorkspaceRoot) -> bool {
    ws.kind == WorkspaceKind::Annex
        && (ws.name == "spark-metal" || ws.rel_dir == "spark/frob-spark-metal")
}

/// Evaluate Spark policy rules (`N21c-24`, `INV-SPARK-01`) on one workspace (`core`, `spark-cuda`, or `spark-metal`).
pub fn evaluate_spark_workspace(
    ws: &WorkspaceRoot,
    declared_members: &[PackageMeta],
    resolved: &ResolvedWorkspace,
    resolved_all: Option<&ResolvedWorkspace>,
    findings: &mut Vec<Finding>,
) {
    let members_by_id: BTreeMap<&str, &PackageMeta> = declared_members
        .iter()
        .map(|m| (m.id.as_str(), m))
        .collect();
    let default_manifest = if ws.rel_dir.is_empty() {
        "Cargo.toml".to_owned()
    } else {
        format!("{}/Cargo.toml", ws.rel_dir)
    };

    let graphs: Vec<&ResolvedWorkspace> = match resolved_all {
        Some(ra) => vec![resolved, ra],
        None => vec![resolved],
    };

    if ws.kind == WorkspaceKind::Core {
        check_gpu_links_heuristic(
            ws,
            &members_by_id,
            &default_manifest,
            &graphs,
            None,
            findings,
        );
        return;
    }

    if is_cuda_annex(ws) {
        check_cuda_annex_pin(declared_members, findings);
        check_annex_forbidden_packages(
            ws,
            "spark-cuda",
            &members_by_id,
            &default_manifest,
            &graphs,
            findings,
        );
        check_gpu_links_heuristic(
            ws,
            &members_by_id,
            &default_manifest,
            &graphs,
            Some("cudarc"),
            findings,
        );
        return;
    }

    if is_metal_annex(ws) {
        check_metal_direct_binding(
            ws,
            declared_members,
            &members_by_id,
            &default_manifest,
            &graphs,
            findings,
        );
        check_annex_forbidden_packages(
            ws,
            "spark-metal",
            &members_by_id,
            &default_manifest,
            &graphs,
            findings,
        );
        check_gpu_links_heuristic(
            ws,
            &members_by_id,
            &default_manifest,
            &graphs,
            Some("ft-kernel-metal"),
            findings,
        );
    }
}

fn check_cuda_annex_pin(declared_members: &[PackageMeta], findings: &mut Vec<Finding>) {
    for member in declared_members {
        for dep in &member.dependencies {
            if dep.name != "cudarc" {
                continue;
            }
            let req = dep.req.trim();
            if req != SPARK_CUDA_REQUIRED_CUDARC_PIN {
                findings.push(Finding {
                    rule: RULE_SPARK_CUDA_PIN_NOT_EXACT,
                    subject: format!("{} -> cudarc", member.name),
                    path: member.rel_manifest.clone(),
                    line: None,
                    message: format!(
                        "CUDA annex crate `{}` requires `cudarc` with `{req}`, expected exact pin `{SPARK_CUDA_REQUIRED_CUDARC_PIN}` (ADR-SPARK-01, N21c-24)",
                        member.name
                    ),
                    repair: format!(
                        "pin `cudarc = \"{SPARK_CUDA_REQUIRED_CUDARC_PIN}\"` (with driver, nvrtc, dynamic-loading features) in `{}`",
                        member.rel_manifest
                    ),
                });
            }
        }
    }
}

fn check_metal_direct_binding(
    _ws: &WorkspaceRoot,
    declared_members: &[PackageMeta],
    members_by_id: &BTreeMap<&str, &PackageMeta>,
    default_manifest: &str,
    graphs: &[&ResolvedWorkspace],
    findings: &mut Vec<Finding>,
) {
    let mut reported: BTreeSet<String> = BTreeSet::new();

    // 1. Direct declared dependencies on `metal` or `objc2-metal`.
    for member in declared_members {
        for dep in &member.dependencies {
            if dep.name == "metal" || dep.name == "objc2-metal" {
                let key = format!("{}->{}", member.name, dep.name);
                if reported.insert(key) {
                    findings.push(Finding {
                        rule: RULE_SPARK_METAL_DIRECT_BINDING,
                        subject: format!("{} -> {}", member.name, dep.name),
                        path: member.rel_manifest.clone(),
                        line: None,
                        message: format!(
                            "Metal annex crate `{}` depends directly on `{}` (route = \"{ROUTE_DIRECT_METAL}\", OPEN-SPARK-5); use the `ft-kernel-metal` gateway instead",
                            member.name, dep.name
                        ),
                        repair: format!(
                            "remove direct `{}` dependency from `{}` and route Metal calls through `ft-kernel-metal` unless OPEN-SPARK-5 decides otherwise",
                            dep.name, member.rel_manifest
                        ),
                    });
                }
            }
        }
    }

    // 2. Transitive paths reaching `metal` or `objc2-metal` WITHOUT passing through `ft-kernel-metal`.
    for res in graphs {
        let parent = build_bfs_parents_excluding(res, Some("ft-kernel-metal"));
        for (pkg_id, pkg) in sorted_packages(res) {
            if pkg.name != "metal" && pkg.name != "objc2-metal" {
                continue;
            }
            if !parent.contains_key(pkg_id) {
                continue;
            }
            let (chain, root_member) = reconstruct_chain(pkg_id, &parent, res, members_by_id);
            let root_name = root_member
                .map(|m| m.name.as_str())
                .unwrap_or("spark-metal");
            let key = format!("{root_name}->{}", pkg.name);
            if !reported.insert(key) {
                continue;
            }
            let chain_display = if chain.is_empty() {
                pkg.name.clone()
            } else {
                chain.join(" -> ")
            };
            let manifest_rel = root_member
                .map(|m| m.rel_manifest.clone())
                .unwrap_or_else(|| default_manifest.to_owned());
            findings.push(Finding {
                rule: RULE_SPARK_METAL_DIRECT_BINDING,
                subject: chain_display.clone(),
                path: manifest_rel,
                line: None,
                message: format!(
                    "Metal annex reaches `{}` outside `ft-kernel-metal` via `{chain_display}` (route = \"{ROUTE_DIRECT_METAL}\", OPEN-SPARK-5)",
                    pkg.name
                ),
                repair: format!(
                    "remove `{}` from the direct/non-gateway dependency graph of `spark-metal` and use `ft-kernel-metal`",
                    pkg.name
                ),
            });
        }
    }
}

fn check_annex_forbidden_packages(
    ws: &WorkspaceRoot,
    allowed_annex: &str,
    members_by_id: &BTreeMap<&str, &PackageMeta>,
    default_manifest: &str,
    graphs: &[&ResolvedWorkspace],
    findings: &mut Vec<Finding>,
) {
    let mut reported_pkgs: BTreeSet<String> = BTreeSet::new();
    for res in graphs {
        let parent = build_bfs_parents_excluding(res, None);
        for (pkg_id, pkg) in sorted_packages(res) {
            if reported_pkgs.contains(&pkg.name) {
                continue;
            }
            if !parent.contains_key(pkg_id) {
                continue;
            }
            let Some(entry) = workspaces::match_forbidden_core_package(&pkg.name) else {
                continue;
            };
            // Packages explicitly assigned to THIS annex workspace are permitted here
            // (with `metal`/`objc2-metal` governed separately by `check_metal_direct_binding`).
            if matches!(entry.why, Some(ForbiddenReason::Annex(a)) if a == allowed_annex) {
                continue;
            }
            let reason_tag = entry.why.map_or_else(
                || "reason = \"missing\"".to_owned(),
                ForbiddenReason::format_tag,
            );
            let (chain, root_member) = reconstruct_chain(pkg_id, &parent, res, members_by_id);
            let chain_display = if chain.is_empty() {
                pkg.name.clone()
            } else {
                chain.join(" -> ")
            };
            let manifest_rel = root_member
                .map(|m| m.rel_manifest.clone())
                .unwrap_or_else(|| default_manifest.to_owned());
            reported_pkgs.insert(pkg.name.clone());
            findings.push(Finding {
                rule: RULE_SPARK_ANNEX_FORBIDDEN_PACKAGE,
                subject: chain_display.clone(),
                path: manifest_rel,
                line: None,
                message: format!(
                    "Spark annex `{}` contains forbidden package `{}` ({reason_tag}) via dependency path `{chain_display}` (N21c-24)",
                    ws.name, pkg.name
                ),
                repair: format!(
                    "remove `{}` from `{}` ({reason_tag}); route-excluded and foreign-annex crates are forbidden in Spark annexes",
                    pkg.name, ws.name
                ),
            });
        }
    }
}

fn check_gpu_links_heuristic(
    ws: &WorkspaceRoot,
    members_by_id: &BTreeMap<&str, &PackageMeta>,
    default_manifest: &str,
    graphs: &[&ResolvedWorkspace],
    allowed_gateway: Option<&str>,
    findings: &mut Vec<Finding>,
) {
    let mut reported_pkgs: BTreeSet<String> = BTreeSet::new();
    for res in graphs {
        let parent = build_bfs_parents_excluding(res, allowed_gateway);
        for (pkg_id, pkg) in sorted_packages(res) {
            if reported_pkgs.contains(&pkg.name) {
                continue;
            }
            if !parent.contains_key(pkg_id) {
                continue;
            }
            if allowed_gateway == Some(pkg.name.as_str()) {
                continue;
            }
            let Some(links) = pkg.links.as_deref() else {
                continue;
            };
            if !is_gpu_driver_links(links) {
                continue;
            }
            // Avoid double-reporting packages already named in `FORBIDDEN_CORE_PACKAGES` in annexes
            // unless in core where `links` heuristic must independently flag unknown/renamed GPU crates.
            let (chain, root_member) = reconstruct_chain(pkg_id, &parent, res, members_by_id);
            let chain_display = if chain.is_empty() {
                pkg.name.clone()
            } else {
                chain.join(" -> ")
            };
            let manifest_rel = root_member
                .map(|m| m.rel_manifest.clone())
                .unwrap_or_else(|| default_manifest.to_owned());
            reported_pkgs.insert(pkg.name.clone());
            findings.push(Finding {
                rule: RULE_SPARK_GPU_LINKS,
                subject: chain_display.clone(),
                path: manifest_rel,
                line: None,
                message: format!(
                    "workspace `{}` resolves package `{}` declaring GPU driver `links = \"{links}\"` via `{chain_display}` (INV-SPARK-01, N21c-24)",
                    ws.name, pkg.name
                ),
                repair: format!(
                    "remove `{}` (links = \"{links}\") from `{}` or register and isolate it in the owning Spark annex after owner admission",
                    pkg.name, ws.name
                ),
            });
        }
    }
}

fn sorted_packages(res: &ResolvedWorkspace) -> Vec<(&str, &ResolvedPackage)> {
    let mut pkgs: Vec<(&str, &ResolvedPackage)> = res
        .packages
        .iter()
        .map(|(id, pkg)| (id.as_str(), pkg))
        .collect();
    pkgs.sort_by(|a, b| {
        a.1.name
            .cmp(&b.1.name)
            .then_with(|| a.1.version.cmp(&b.1.version))
            .then_with(|| a.0.cmp(b.0))
    });
    pkgs
}

/// Deterministic BFS from all workspace members, optionally blocking traversal into/through
/// `exclude_pkg_name` (used to check whether a package is reachable *outside* a permitted gateway).
fn build_bfs_parents_excluding<'a>(
    res: &'a ResolvedWorkspace,
    exclude_pkg_name: Option<&str>,
) -> BTreeMap<&'a str, Option<&'a str>> {
    let mut member_ids: Vec<&str> = res.workspace_members.iter().map(String::as_str).collect();
    member_ids.sort_by(|a, b| {
        let na = res.packages.get(*a).map_or(*a, |p| p.name.as_str());
        let nb = res.packages.get(*b).map_or(*b, |p| p.name.as_str());
        na.cmp(nb).then_with(|| a.cmp(b))
    });

    let mut parent: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    let mut queue: VecDeque<&str> = VecDeque::new();
    for &mid in &member_ids {
        parent.insert(mid, None);
        queue.push_back(mid);
    }

    while let Some(cur) = queue.pop_front() {
        let Some(node) = res.nodes.get(cur) else {
            continue;
        };
        let mut children: Vec<&str> = node.dependencies.iter().map(String::as_str).collect();
        children.sort_by(|a, b| {
            let na = res.packages.get(*a).map_or(*a, |p| p.name.as_str());
            let nb = res.packages.get(*b).map_or(*b, |p| p.name.as_str());
            na.cmp(nb).then_with(|| a.cmp(b))
        });
        for child in children {
            if let Some(ex) = exclude_pkg_name
                && res.packages.get(child).is_some_and(|p| p.name == ex)
            {
                continue;
            }
            if !parent.contains_key(child) {
                parent.insert(child, Some(cur));
                queue.push_back(child);
            }
        }
    }
    parent
}

fn reconstruct_chain<'a>(
    target_id: &'a str,
    parent: &BTreeMap<&'a str, Option<&'a str>>,
    res: &'a ResolvedWorkspace,
    members_by_id: &BTreeMap<&'a str, &'a PackageMeta>,
) -> (Vec<String>, Option<&'a PackageMeta>) {
    let mut chain = Vec::new();
    let mut cursor = Some(target_id);
    let mut root_id = target_id;
    while let Some(id) = cursor {
        root_id = id;
        let label = res
            .packages
            .get(id)
            .map_or_else(|| id.to_owned(), |p| p.name.clone());
        chain.push(label);
        cursor = parent.get(id).copied().flatten();
    }
    chain.reverse();
    let root_member = members_by_id.get(root_id).copied();
    (chain, root_member)
}

/// Cross-validate `registries/routes_not_taken.toml` against `workspaces::FORBIDDEN_CORE_PACKAGES`
/// and `check_deps::OWNED_RULES` (`N21c-24` AC4 & `routes_registry_complete`).
///
/// Verifies:
/// 1. Every `ForbiddenReason::Route(id)` in `forbidden` resolves to a route row in `routes`
///    whose `enforced_by` is `"core.forbidden-package"`.
/// 2. Every route row with `enforced_by == "core.forbidden-package"` has at least one
///    `ForbiddenReason::Route(row.id)` entry in `forbidden`.
/// 3. Every route row whose `enforced_by != "none"` names a rule present in `owned_rules`.
pub fn validate_routes_against_policy(
    routes: &RoutesNotTakenRegistry,
    forbidden: &[ForbiddenPackage],
    owned_rules: &[&str],
) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    let owned: BTreeSet<&str> = owned_rules.iter().copied().collect();

    let mut route_entries_count: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in forbidden {
        if let Some(ForbiddenReason::Route(route_id)) = entry.why {
            *route_entries_count.entry(route_id).or_insert(0) += 1;
            match routes.by_id(route_id) {
                None => errors.push(format!(
                    "FORBIDDEN_CORE_PACKAGES entry `{}` cites route `{route_id}` absent from registries/routes_not_taken.toml",
                    entry.package
                )),
                Some(row) if row.enforced_by != "core.forbidden-package" => errors.push(format!(
                    "FORBIDDEN_CORE_PACKAGES entry `{}` cites route `{route_id}`, whose `enforced_by` is `{}` instead of `core.forbidden-package`",
                    entry.package, row.enforced_by
                )),
                Some(_) => {}
            }
        }
    }

    for row in &routes.routes {
        if row.enforced_by == "none" {
            continue;
        }
        if !owned.contains(row.enforced_by.as_str()) {
            errors.push(format!(
                "route `{}` names unknown check-deps rule `{}` in `enforced_by`",
                row.id, row.enforced_by
            ));
        }
        if row.enforced_by == "core.forbidden-package"
            && route_entries_count
                .get(row.id.as_str())
                .copied()
                .unwrap_or(0)
                == 0
        {
            errors.push(format!(
                "route `{}` is marked `enforced_by = \"core.forbidden-package\"` but has no `Route(\"{}\")` entry in FORBIDDEN_CORE_PACKAGES",
                row.id, row.id
            ));
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

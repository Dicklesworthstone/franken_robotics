//! Standalone workspaces inside this repository and the edges into them
//! (`fsim.standalone-edge`, INV-SUITE-01; bead N33c-29).
//!
//! `check-deps` covers the workspaces of [`WORKSPACES`]. Admission probes, pilots, oracle
//! workers and browser demos are workspaces of their own: they build no shipped binary, and
//! some of them must name FrankenSim packages. The report lists every workspace it skips, and
//! a covered package that depends on one of them is a finding, so nothing in a shipped graph
//! can reach FrankenSim through a probe.
//!
//! Determinism class D0. Reads manifests only, prints nothing (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use frob_core::registry::toml::{self, Table, Value};

use crate::check_deps_airlock::{parse_manifest_dep_section, parse_manifest_deps};
use crate::crate_map::Finding;
use crate::metadata::{
    DeclaredDep, DepKind, PackageMeta, WorkspaceKind, WorkspaceRoot, canonical_or_clean,
    normalize_rel_path, relative_dir_inside,
};
use crate::report::FactValue;
use crate::workspaces::{WORKSPACES, is_uncovered_dir};

/// Rule identifier for a covered package that depends on a package of a standalone workspace.
pub const RULE_FSIM_STANDALONE_EDGE: &str = "fsim.standalone-edge";

/// Edges into a standalone package that stay allowed while that package has no dependency of
/// its own. `docking_exact` is exact arithmetic on `std` alone, shared by its pilot and the
/// conformance tests (BD-041, N41-24).
pub const DEPENDENCY_FREE_EDGES: &[(&str, &str)] =
    &[("frob-conformance", "tools/pilots/docking_exact")];

/// The workspaces `check-deps` covers, and the ones it skips.
#[derive(Debug, Clone)]
pub struct StandaloneWorkspaces {
    repo_root: PathBuf,
    /// Repository-relative roots of the covered workspaces (`""` is the core).
    covered: BTreeSet<String>,
    /// `[workspace].exclude` of the root manifest.
    core_exclude: Vec<String>,
    /// Every other workspace root, with the reason it is skipped.
    skipped: BTreeMap<String, &'static str>,
}

impl StandaloneWorkspaces {
    /// Walk the repository for manifests. `roots` are the workspaces this run checks.
    #[must_use]
    pub fn scan(repo_root: &Path, roots: &[WorkspaceRoot]) -> Self {
        let mut covered: BTreeSet<String> =
            WORKSPACES.iter().map(|w| w.root_dir.to_owned()).collect();
        covered.extend(roots.iter().map(|r| r.rel_dir.clone()));
        let core_exclude = read_manifest(repo_root, "")
            .and_then(|root| {
                let ws = root.get("workspace")?.as_table()?;
                let items = ws.get("exclude")?.as_array()?;
                Some(
                    items
                        .iter()
                        .filter_map(|i| i.value.as_str().map(str::to_owned))
                        .collect(),
                )
            })
            .unwrap_or_default();
        let mut this = Self {
            repo_root: canonical_or_clean(repo_root),
            covered,
            core_exclude,
            skipped: BTreeMap::new(),
        };
        for dir in this.manifest_dirs("") {
            if this.owner(&dir) == dir && !this.covered.contains(&dir) {
                let reason = if is_test_input(&dir) {
                    "test input"
                } else {
                    "standalone"
                };
                this.skipped.insert(dir, reason);
            }
        }
        this
    }

    /// Roots of the skipped workspaces, each with its reason.
    #[must_use]
    pub const fn skipped(&self) -> &BTreeMap<String, &'static str> {
        &self.skipped
    }

    /// `facts.workspaces_skipped` of the report.
    #[must_use]
    pub fn to_fact_value(&self) -> FactValue {
        FactValue::Object(
            self.skipped
                .iter()
                .map(|(dir, reason)| (dir.clone(), FactValue::str(*reason)))
                .collect(),
        )
    }

    /// True when the package at `rel_dir` belongs to none of the covered workspaces.
    #[must_use]
    pub fn is_standalone(&self, rel_dir: &str) -> bool {
        !self.covered.contains(&self.owner(rel_dir))
    }

    /// Findings for the edges that Cargo reports for `members`.
    #[must_use]
    pub fn edges(&self, members: &[PackageMeta]) -> Vec<Finding> {
        members
            .iter()
            .flat_map(|pkg| {
                pkg.dependencies.iter().filter_map(|dep| {
                    let target = dep.rel_path.as_deref()?;
                    self.finding(&pkg.name, &pkg.rel_manifest, dep, target)
                })
            })
            .collect()
    }

    /// The same findings read from the manifests of `ws`, for the case that Cargo refuses the
    /// workspace. It does so when the target lies inside the workspace directory and is not
    /// excluded there ("multiple workspace roots found in the same workspace").
    #[must_use]
    pub fn edges_from_manifests(&self, ws: &WorkspaceRoot) -> Vec<Finding> {
        let mut out = Vec::new();
        for dir in self.manifest_dirs(&ws.rel_dir) {
            if is_test_input(&dir) || self.owner(&dir) != ws.rel_dir {
                continue;
            }
            let Some(root) = read_manifest(&self.repo_root, &dir) else {
                continue; // Cargo's own error names an unreadable manifest.
            };
            let mut deps = parse_manifest_deps(&root);
            if let Some(shared) = root
                .get("workspace")
                .and_then(Value::as_table)
                .and_then(|w| w.get("dependencies"))
                .and_then(Value::as_table)
            {
                parse_manifest_dep_section(shared, DepKind::Normal, &mut deps);
            }
            let name = root
                .get("package")
                .and_then(Value::as_table)
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("[workspace.dependencies]");
            let crate_dir = self.repo_root.join(&dir);
            for dep in &deps {
                let target = dep
                    .path
                    .as_ref()
                    .and_then(|p| relative_dir_inside(&self.repo_root, &crate_dir.join(p)));
                if let Some(target) = target {
                    out.extend(self.finding(name, &manifest_rel(&dir), dep, &target));
                }
            }
        }
        out
    }

    fn finding(
        &self,
        from: &str,
        rel_manifest: &str,
        dep: &DeclaredDep,
        target: &str,
    ) -> Option<Finding> {
        if !self.is_standalone(target) {
            return None;
        }
        let listed = DEPENDENCY_FREE_EDGES.contains(&(from, target));
        if listed
            && read_manifest(&self.repo_root, target)
                .is_some_and(|root| parse_manifest_deps(&root).is_empty())
        {
            return None;
        }
        let why = if listed {
            "; the edge is allowed only while that package has no dependencies of its own"
        } else {
            ""
        };
        Some(Finding {
            rule: RULE_FSIM_STANDALONE_EDGE,
            subject: format!("{from} -> {}", dep.name),
            path: rel_manifest.to_owned(),
            line: None,
            message: format!(
                "crate `{from}` has a direct {} dependency on `{}` (`{target}`), a package of a standalone workspace that `check-deps` does not cover{why} (rule L-2, INV-SUITE-01)",
                dep.kind, dep.name
            ),
            repair: format!(
                "remove `{}` from `{from}`; move the code it needs into a crate of the workspace and route FrankenSim calls through `frob-fsim`",
                dep.name
            ),
        })
    }

    /// Root of the workspace that a package at `rel_dir` belongs to; the directory itself when
    /// it belongs to none.
    fn owner(&self, rel_dir: &str) -> String {
        let mut dir = rel_dir;
        loop {
            if !dir.is_empty() && (self.covered.contains(dir) || self.has_workspace_table(dir)) {
                return dir.to_owned();
            }
            if dir.is_empty() {
                let excluded = self.core_exclude.iter().any(|e| {
                    rel_dir
                        .strip_prefix(e.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                });
                return if excluded { rel_dir } else { "" }.to_owned();
            }
            dir = dir.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
    }

    fn has_workspace_table(&self, rel_dir: &str) -> bool {
        let Ok(bytes) = fs::read(self.repo_root.join(manifest_rel(rel_dir))) else {
            return false;
        };
        match toml::parse(&bytes) {
            Ok(root) => root.contains_key("workspace"),
            // A standalone manifest may use TOML that the strict reader refuses.
            Err(_) => String::from_utf8_lossy(&bytes).lines().any(|line| {
                let line = line.trim_start();
                line.starts_with("[workspace]") || line.starts_with("[workspace.")
            }),
        }
    }

    /// Repository-relative directories below `from` that hold a `Cargo.toml`, sorted.
    fn manifest_dirs(&self, from: &str) -> Vec<String> {
        fn walk(repo_root: &Path, dir: &Path, depth: usize, out: &mut Vec<String>) {
            let Ok(entries) = fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                // `file_type` does not follow links, so a linked tree is not walked.
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    if depth < 8 && !name.to_str().is_none_or(is_uncovered_dir) {
                        walk(repo_root, &entry.path(), depth + 1, out);
                    }
                } else if name == "Cargo.toml"
                    && let Ok(rel) = dir.strip_prefix(repo_root)
                {
                    out.push(normalize_rel_path(rel));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.repo_root, &self.repo_root.join(from), 0, &mut out);
        out.sort();
        out
    }
}

/// True for the package of the `worker/` workspace while it re-targets `frob-fsim` and holds
/// no source of its own (N33c-12 allows a one-line `src/main.rs` that calls the worker's
/// entry point). Only then does it share the airlock's right to name volatile crates.
#[must_use]
pub fn is_worker_retarget_package(ws: &WorkspaceRoot, pkg: &PackageMeta) -> bool {
    ws.kind == WorkspaceKind::Retarget
        && pkg.rel_dir == ws.rel_dir
        && only_calls_the_worker(pkg.crate_dir())
}

fn only_calls_the_worker(crate_dir: &Path) -> bool {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                if entry.file_name() != "target" {
                    walk(&path, out);
                }
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    let mut sources = Vec::new();
    walk(crate_dir, &mut sources);
    match sources.as_slice() {
        [] => true,
        [main] if *main == crate_dir.join("src/main.rs") => {
            let text = fs::read_to_string(main).unwrap_or_default();
            let mut code = text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with("//"));
            code.next()
                .is_some_and(|line| line.contains("frob_fsim::worker::main()"))
                && code.next().is_none()
        }
        _ => false,
    }
}

/// Manifests below a `fixtures` directory are input of tests, not packages of this repository.
fn is_test_input(rel_dir: &str) -> bool {
    rel_dir.split('/').any(|part| part == "fixtures")
}

fn manifest_rel(rel_dir: &str) -> String {
    if rel_dir.is_empty() {
        "Cargo.toml".to_owned()
    } else {
        format!("{rel_dir}/Cargo.toml")
    }
}

fn read_manifest(repo_root: &Path, rel_dir: &str) -> Option<Table> {
    toml::parse(&fs::read(repo_root.join(manifest_rel(rel_dir))).ok()?).ok()
}

#![deny(unsafe_code)]

//! Generated workspace crate status table for `README.md` (`RC2-09`, rule L-8).
//!
//! Computes reachability of every workspace member directly from `cargo metadata`
//! (`frob-cli` default / `--features referee` and `frob-mcp`) and discovers linked
//! verbs from `crates/frob-verbs/src/` + `registries/verbs.toml`. Prints between
//! `<!-- crates:begin -->` and `<!-- crates:end -->` in `README.md` with zero
//! auxiliary registry files. Determinism class D0, zero `unsafe`, prints nothing
//! (rule L-7), never deletes files.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use frob_core::registry::toml::{self, Value as TomlValue};

use crate::generate::{
    ExpectedMarker, GeneratedFile, GeneratorError, GeneratorOutput, OutputKind, RULE_DIFFERS,
    RULE_MISSING,
};
use crate::metadata::{DeclaredWorkspace, DepKind, PackageMeta, parse_declared_metadata_json};

/// Start marker for the generated crate status table in `README.md`.
pub const README_CRATES_BEGIN: &str = "<!-- crates:begin -->";
/// End marker for the generated crate status table in `README.md`.
pub const README_CRATES_END: &str = "<!-- crates:end -->";
/// Generator name in `BUILTIN_GENERATORS`.
pub const CRATE_STATUS_GENERATOR: &str = "crate-status-table";

/// Level 1: crate is reachable from `frob-cli` (default or `--features referee`) or `frob-mcp`.
pub const LEVEL_RUNS_FROM_FROB: &str = "runs from frob";
/// Level 2: workspace library with tests, not reachable from `frob` or `frob-mcp` yet.
pub const LEVEL_LIBRARY_ONLY: &str = "library with tests, not reachable yet";
/// Level 3: workspace tooling or conformance harness outside the agent surface.
pub const LEVEL_REGISTRY_TOOLING: &str = "registry and tooling";

/// Ordered crate status bucket matching the three levels in `README.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CrateLevel {
    RunsFromFrob,
    LibraryOnly,
    RegistryAndTooling,
}

impl CrateLevel {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RunsFromFrob => LEVEL_RUNS_FROM_FROB,
            Self::LibraryOnly => LEVEL_LIBRARY_ONLY,
            Self::RegistryAndTooling => LEVEL_REGISTRY_TOOLING,
        }
    }
}

/// One linked verb discovered from `crates/frob-verbs/src/`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct LinkedVerb {
    pub name: String,
    pub referee_only: bool,
}

/// Computed status row for one workspace crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateStatusRow {
    pub name: String,
    pub level: CrateLevel,
    pub reached_by: Vec<String>,
    pub linked_verbs: Vec<LinkedVerb>,
}

/// Locate `<!-- crates:begin -->` and `<!-- crates:end -->` in `readme`.
/// Each marker must occupy its own line.
///
/// Returns `(before_including_begin_newline, inner_block, end_marker_and_after, first_inner_line_1based)`.
pub fn split_readme_crates_block(readme: &str) -> Result<(&str, &str, &str, usize), String> {
    let begin_matches: Vec<usize> = readme
        .match_indices(README_CRATES_BEGIN)
        .map(|(i, _)| i)
        .collect();
    if begin_matches.len() != 1 {
        return Err(format!(
            "expected exactly one `{README_CRATES_BEGIN}` marker, found {}",
            begin_matches.len()
        ));
    }
    let end_matches: Vec<usize> = readme
        .match_indices(README_CRATES_END)
        .map(|(i, _)| i)
        .collect();
    if end_matches.len() != 1 {
        return Err(format!(
            "expected exactly one `{README_CRATES_END}` marker, found {}",
            end_matches.len()
        ));
    }

    let b_pos = begin_matches[0];
    let e_pos = end_matches[0];
    if e_pos <= b_pos {
        return Err(format!(
            "`{README_CRATES_END}` appears before `{README_CRATES_BEGIN}`"
        ));
    }

    let after_begin_marker = b_pos + README_CRATES_BEGIN.len();
    let inner_start = if readme[after_begin_marker..].starts_with('\n') {
        after_begin_marker + 1
    } else if readme[after_begin_marker..].starts_with("\r\n") {
        after_begin_marker + 2
    } else {
        return Err(format!(
            "`{README_CRATES_BEGIN}` must be followed by a newline"
        ));
    };

    if e_pos < inner_start {
        return Err(format!(
            "`{README_CRATES_END}` must be on a line after `{README_CRATES_BEGIN}`"
        ));
    }

    let after_end_marker = &readme[e_pos + README_CRATES_END.len()..];
    if (b_pos != 0 && !readme[..b_pos].ends_with('\n'))
        || !readme[..e_pos].ends_with('\n')
        || !(after_end_marker.is_empty()
            || after_end_marker.starts_with('\n')
            || after_end_marker.starts_with("\r\n"))
    {
        return Err("each crates marker must be on its own line".to_owned());
    }

    let first_inner_line = readme[..inner_start]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1;

    Ok((
        &readme[..inner_start],
        &readme[inner_start..e_pos],
        &readme[e_pos..],
        first_inner_line,
    ))
}

/// Extract the sorted list of crate names whose rendered row differs between `actual` and `expected`.
#[must_use]
pub fn differing_crate_names(actual: &str, expected: &str) -> Vec<String> {
    let parse_rows = |block: &str| -> BTreeMap<String, Vec<&str>> {
        let mut map: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for line in block.lines() {
            if let Some(name) = extract_row_crate_name(line) {
                map.entry(name).or_default().push(line);
            }
        }
        map
    };
    let actual_rows = parse_rows(actual);
    let expected_rows = parse_rows(expected);
    let mut names = BTreeSet::new();
    for (k, v) in &actual_rows {
        if expected_rows.get(k) != Some(v) {
            names.insert(k.clone());
        }
    }
    for (k, v) in &expected_rows {
        if actual_rows.get(k) != Some(v) {
            names.insert(k.clone());
        }
    }
    names.into_iter().collect()
}

fn extract_row_crate_name(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if !trimmed.starts_with('|') {
        return None;
    }
    let first_cell = trimmed.split('|').nth(1)?.trim();
    let inner = first_cell.strip_prefix('`')?.strip_suffix('`')?;
    if inner.is_empty() {
        return None;
    }
    Some(inner.to_owned())
}

/// Generator entry point registered in `BUILTIN_GENERATORS`.
pub fn run_crate_status_table(
    repo_root: &Path,
    _inputs: &[PathBuf],
) -> Result<GeneratorOutput, GeneratorError> {
    let manifest_path = repo_root.join("Cargo.toml");
    let readme_path = repo_root.join("README.md");
    let readme_expects_crates = fs::read_to_string(&readme_path).ok().is_some_and(|text| {
        text.contains(README_CRATES_BEGIN)
            || text.contains(README_CRATES_END)
            || text.contains("## Honest status")
    });
    if !manifest_path.is_file() || !readme_expects_crates {
        return Ok(GeneratorOutput::Regenerated(Vec::new()));
    }

    let ws = load_workspace_no_deps(repo_root)?;
    let linked_by_owner = discover_linked_verbs_by_owner(repo_root)?;
    let rows = classify_workspace(&ws, &linked_by_owner)?;
    let block = render_crate_status_block(&rows);

    Ok(GeneratorOutput::Regenerated(vec![GeneratedFile {
        rel_path: "README.md".to_owned(),
        kind: OutputKind::ReadmeCratesBlock,
        marker: ExpectedMarker::ReadmeCratesMarkers,
        bytes: block.into_bytes(),
    }]))
}

fn load_workspace_no_deps(repo_root: &Path) -> Result<DeclaredWorkspace, GeneratorError> {
    let manifest_path = repo_root.join("Cargo.toml");
    let output = Command::new("cargo")
        .current_dir(repo_root)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
            "--manifest-path",
        ])
        .arg(&manifest_path)
        .output()
        .map_err(|e| GeneratorError {
            rule: RULE_MISSING,
            subject: CRATE_STATUS_GENERATOR.to_owned(),
            path: "Cargo.toml".to_owned(),
            message: format!("failed to invoke `cargo metadata --no-deps --offline`: {e}"),
            repair: "ensure `cargo` is on PATH and `Cargo.toml` is a valid workspace".to_owned(),
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(GeneratorError {
            rule: RULE_DIFFERS,
            subject: CRATE_STATUS_GENERATOR.to_owned(),
            path: "Cargo.toml".to_owned(),
            message: format!("`cargo metadata --no-deps --offline` failed: {stderr}"),
            repair: "fix the workspace manifest so `cargo metadata --no-deps --offline` succeeds"
                .to_owned(),
        });
    }
    parse_declared_metadata_json(repo_root, &output.stdout).map_err(|e| GeneratorError {
        rule: RULE_DIFFERS,
        subject: CRATE_STATUS_GENERATOR.to_owned(),
        path: "Cargo.toml".to_owned(),
        message: format!("failed to parse cargo metadata JSON: {e}"),
        repair: "inspect workspace Cargo.toml manifests".to_owned(),
    })
}

/// Compute transitive normal-dependency reachability over workspace members starting from
/// `root_name` with `root_features` enabled (D0 fixpoint).
#[must_use]
pub fn workspace_reachability_closure(
    by_name: &BTreeMap<&str, &PackageMeta>,
    root_name: &str,
    root_features: &[&str],
) -> BTreeSet<String> {
    let Some(root_pkg) = by_name.get(root_name) else {
        return BTreeSet::new();
    };
    let mut enabled: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut init_feats = BTreeSet::new();
    for &feat in root_features {
        if feat != "default" || root_pkg.features.contains_key("default") {
            init_feats.insert(feat.to_owned());
        }
    }
    enabled.insert(root_name.to_owned(), init_feats);

    let mut changed = true;
    while changed {
        changed = false;
        let current_names: Vec<String> = enabled.keys().cloned().collect();
        for pkg_name in current_names {
            let Some(&pkg) = by_name.get(pkg_name.as_str()) else {
                continue;
            };
            let mut active_feats = enabled.get(&pkg_name).cloned().unwrap_or_default();
            let mut work: Vec<String> = active_feats.iter().cloned().collect();
            let mut dep_activations: BTreeMap<String, (bool, BTreeSet<String>)> = BTreeMap::new();

            while let Some(feat) = work.pop() {
                let Some(items) = pkg.features.get(&feat) else {
                    continue;
                };
                for item in items {
                    if let Some(dep_key) = item.strip_prefix("dep:") {
                        dep_activations.entry(dep_key.to_owned()).or_default().0 = true;
                    } else if let Some((lhs, rhs)) = item.split_once('/') {
                        let (weak, dep_key) = match lhs.strip_suffix('?') {
                            Some(k) => (true, k),
                            None => (false, lhs),
                        };
                        let entry = dep_activations.entry(dep_key.to_owned()).or_default();
                        if !weak {
                            entry.0 = true;
                        }
                        entry.1.insert(rhs.to_owned());
                    } else if pkg.features.contains_key(item) {
                        if active_feats.insert(item.clone()) {
                            work.push(item.clone());
                        }
                    } else {
                        // Implicit Cargo feature activating an optional dependency of the same name.
                        dep_activations.entry(item.clone()).or_default().0 = true;
                    }
                }
            }

            if enabled.get(&pkg_name) != Some(&active_feats) {
                enabled.insert(pkg_name.clone(), active_feats);
                changed = true;
            }

            for dep in &pkg.dependencies {
                if dep.kind != DepKind::Normal {
                    continue;
                }
                let Some(&child_pkg) = by_name.get(dep.name.as_str()) else {
                    continue;
                };
                let dep_key = dep.rename.as_deref().unwrap_or(dep.name.as_str());
                let (opt_active, extra_feats) = dep_activations
                    .get(dep_key)
                    .map_or((false, None), |(a, s)| (*a, Some(s)));
                if dep.optional && !opt_active {
                    continue;
                }

                let newly_inserted = !enabled.contains_key(&dep.name);
                let child_feats = enabled.entry(dep.name.clone()).or_default();
                let before_len = child_feats.len();
                if dep.uses_default_features && child_pkg.features.contains_key("default") {
                    child_feats.insert("default".to_owned());
                }
                for f in &dep.features {
                    child_feats.insert(f.clone());
                }
                if let Some(extras) = extra_feats {
                    for f in extras {
                        child_feats.insert(f.clone());
                    }
                }
                if newly_inserted || child_feats.len() != before_len {
                    changed = true;
                }
            }
        }
    }

    enabled.into_keys().collect()
}

fn is_tooling_crate(pkg: &PackageMeta) -> bool {
    pkg.name == "xtask" || pkg.name == "frob-conformance" || !pkg.bin_targets.is_empty()
}

/// Classify every workspace member into one of the three README status levels.
pub fn classify_workspace(
    ws: &DeclaredWorkspace,
    linked_by_owner: &BTreeMap<String, Vec<LinkedVerb>>,
) -> Result<Vec<CrateStatusRow>, GeneratorError> {
    let by_name: BTreeMap<&str, &PackageMeta> =
        ws.members.iter().map(|m| (m.name.as_str(), m)).collect();

    let default_cli = workspace_reachability_closure(&by_name, "frob-cli", &["default"]);
    let referee_cli = if by_name
        .get("frob-cli")
        .is_some_and(|p| p.features.contains_key("referee"))
    {
        workspace_reachability_closure(&by_name, "frob-cli", &["default", "referee"])
    } else {
        BTreeSet::new()
    };
    let default_mcp = workspace_reachability_closure(&by_name, "frob-mcp", &["default"]);
    let referee_mcp = if by_name
        .get("frob-mcp")
        .is_some_and(|p| p.features.contains_key("referee"))
    {
        workspace_reachability_closure(&by_name, "frob-mcp", &["default", "referee"])
    } else {
        BTreeSet::new()
    };

    let mut rows = Vec::with_capacity(ws.members.len());
    for pkg in &ws.members {
        let in_def_cli = default_cli.contains(&pkg.name);
        let in_ref_cli = referee_cli.contains(&pkg.name);
        let in_def_mcp = default_mcp.contains(&pkg.name);
        let in_ref_mcp = referee_mcp.contains(&pkg.name);
        let reachable = in_def_cli || in_ref_cli || in_def_mcp || in_ref_mcp;

        let owned_verbs = linked_by_owner.get(&pkg.name).cloned().unwrap_or_default();
        if !reachable && !owned_verbs.is_empty() {
            let verb_list = owned_verbs
                .iter()
                .map(|v| v.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(GeneratorError {
                rule: RULE_DIFFERS,
                subject: pkg.name.clone(),
                path: pkg.rel_manifest.clone(),
                message: format!(
                    "crate `{}` owns linked verbs ({verb_list}) in frob-verbs but is unreachable from `frob-cli` and `frob-mcp`",
                    pkg.name
                ),
                repair: "wire the crate into `frob-cli`/`frob-mcp` or fix the verb `owner` in `registries/verbs.toml`".to_owned(),
            });
        }

        let (level, reached_by) = if reachable {
            let mut via = Vec::new();
            if in_def_cli {
                via.push("frob".to_owned());
            }
            if in_def_mcp {
                via.push("frob-mcp".to_owned());
            }
            if !in_def_cli && in_ref_cli {
                via.push("frob --features referee".to_owned());
            }
            if !in_def_mcp && in_ref_mcp {
                via.push("frob-mcp --features referee".to_owned());
            }
            (CrateLevel::RunsFromFrob, via)
        } else if is_tooling_crate(pkg) {
            (CrateLevel::RegistryAndTooling, pkg.bin_targets.clone())
        } else {
            (CrateLevel::LibraryOnly, Vec::new())
        };

        rows.push(CrateStatusRow {
            name: pkg.name.clone(),
            level,
            reached_by,
            linked_verbs: owned_verbs,
        });
    }

    rows.sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.name.cmp(&b.name)));
    Ok(rows)
}

/// Render the deterministic Markdown block placed between `<!-- crates:begin -->` and `<!-- crates:end -->`.
#[must_use]
pub fn render_crate_status_block(rows: &[CrateStatusRow]) -> String {
    let mut out = String::new();
    out.push_str("| Crate | Level | Reached by | Linked verbs |\n");
    out.push_str("|---|---|---|---|\n");

    let mut runs_count = 0usize;
    let mut lib_count = 0usize;
    let mut tool_count = 0usize;
    let mut default_verbs = 0usize;
    let mut referee_total_verbs = 0usize;

    for row in rows {
        match row.level {
            CrateLevel::RunsFromFrob => runs_count += 1,
            CrateLevel::LibraryOnly => lib_count += 1,
            CrateLevel::RegistryAndTooling => tool_count += 1,
        }
        for v in &row.linked_verbs {
            referee_total_verbs += 1;
            if !v.referee_only {
                default_verbs += 1;
            }
        }
        let reached_cell = if row.reached_by.is_empty() {
            "—".to_owned()
        } else {
            row.reached_by
                .iter()
                .map(|s| format!("`{s}`"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let verbs_cell = if row.linked_verbs.is_empty() {
            "—".to_owned()
        } else {
            row.linked_verbs
                .iter()
                .map(|v| {
                    if v.referee_only {
                        format!("`{}` (referee)", v.name)
                    } else {
                        format!("`{}`", v.name)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} |",
            row.name,
            row.level.as_str(),
            reached_cell,
            verbs_cell
        );
    }

    let _ = writeln!(
        out,
        "\nCrates summary: {} workspace members ({}: {runs_count}, {}: {lib_count}, {}: {tool_count}; linked verbs: {default_verbs} default, {referee_total_verbs} with `--features referee`)",
        rows.len(),
        LEVEL_RUNS_FROM_FROB,
        LEVEL_LIBRARY_ONLY,
        LEVEL_REGISTRY_TOOLING,
    );
    out
}

// ============================================================================
// Linked verb discovery from `crates/frob-verbs/src/` + `registries/verbs.toml`
// ============================================================================

fn discover_linked_verbs_by_owner(
    repo_root: &Path,
) -> Result<BTreeMap<String, Vec<LinkedVerb>>, GeneratorError> {
    let handlers_rel = "crates/frob-verbs/src/handlers.rs";
    let verbs_toml_rel = "registries/verbs.toml";
    let handlers_path = repo_root.join(handlers_rel);
    let verbs_toml_path = repo_root.join(verbs_toml_rel);
    if !handlers_path.is_file() || !verbs_toml_path.is_file() {
        return Ok(BTreeMap::new());
    }

    let verb_owners = parse_verb_owners(&verbs_toml_path, verbs_toml_rel)?;
    let handlers_src = fs::read_to_string(&handlers_path).map_err(|e| GeneratorError {
        rule: RULE_MISSING,
        subject: CRATE_STATUS_GENERATOR.to_owned(),
        path: handlers_rel.to_owned(),
        message: format!("failed to read `{handlers_rel}`: {e}"),
        repair: "restore crates/frob-verbs/src/handlers.rs".to_owned(),
    })?;

    let modules = parse_handler_modules(&handlers_src);
    let verbs_src_dir = repo_root.join("crates/frob-verbs/src");

    let mut seen_verbs: BTreeMap<String, bool> = BTreeMap::new();
    for (rel_file, referee_only) in modules {
        let abs = verbs_src_dir.join(&rel_file);
        let src = fs::read_to_string(&abs).map_err(|e| GeneratorError {
            rule: RULE_MISSING,
            subject: CRATE_STATUS_GENERATOR.to_owned(),
            path: format!("crates/frob-verbs/src/{rel_file}"),
            message: format!("failed to read verb handler module `{rel_file}`: {e}"),
            repair: "restore the handler module referenced by crates/frob-verbs/src/handlers.rs"
                .to_owned(),
        })?;
        for verb_name in extract_registered_verbs(&src, rel_file == "operator.rs") {
            seen_verbs
                .entry(verb_name)
                .and_modify(|ro| *ro = *ro && referee_only)
                .or_insert(referee_only);
        }
    }

    let mut by_owner: BTreeMap<String, Vec<LinkedVerb>> = BTreeMap::new();
    for (verb_name, referee_only) in seen_verbs {
        let owner = verb_owners
            .get(&verb_name)
            .ok_or_else(|| GeneratorError {
                rule: RULE_DIFFERS,
                subject: verb_name.clone(),
                path: verbs_toml_rel.to_owned(),
                message: format!(
                    "linked handler `{verb_name}` in `crates/frob-verbs/src/` has no `owner` in `{verbs_toml_rel}`"
                ),
                repair: "register the verb with an `owner` crate in `registries/verbs.toml`".to_owned(),
            })?;
        by_owner.entry(owner.clone()).or_default().push(LinkedVerb {
            name: verb_name,
            referee_only,
        });
    }
    for list in by_owner.values_mut() {
        list.sort();
    }
    Ok(by_owner)
}

fn parse_verb_owners(
    verbs_toml_path: &Path,
    verbs_toml_rel: &str,
) -> Result<BTreeMap<String, String>, GeneratorError> {
    let bytes = fs::read(verbs_toml_path).map_err(|e| GeneratorError {
        rule: RULE_MISSING,
        subject: CRATE_STATUS_GENERATOR.to_owned(),
        path: verbs_toml_rel.to_owned(),
        message: format!("failed to read `{verbs_toml_rel}`: {e}"),
        repair: "restore registries/verbs.toml".to_owned(),
    })?;
    let root = toml::parse(&bytes).map_err(|e| GeneratorError {
        rule: RULE_DIFFERS,
        subject: CRATE_STATUS_GENERATOR.to_owned(),
        path: verbs_toml_rel.to_owned(),
        message: format!("failed to parse `{verbs_toml_rel}`: {e}"),
        repair: "fix registries/verbs.toml syntax".to_owned(),
    })?;
    let mut owners = BTreeMap::new();
    if let Some(arr) = root.get("verb").and_then(TomlValue::as_array) {
        for item in arr {
            if let Some(tbl) = item.value.as_table()
                && let Some(name) = tbl.get("name").and_then(TomlValue::as_str)
                && let Some(owner) = tbl.get("owner").and_then(TomlValue::as_str)
            {
                owners.insert(name.to_owned(), owner.to_owned());
            }
        }
    }
    Ok(owners)
}

/// Parse `crates/frob-verbs/src/handlers.rs` for `(rel_file, referee_only)` pairs invoked in
/// `pub fn handler_table()`.
fn parse_handler_modules(handlers_src: &str) -> Vec<(String, bool)> {
    let mut mod_paths: BTreeMap<String, String> = BTreeMap::new();
    mod_paths.insert("operator".to_owned(), "operator.rs".to_owned());

    let mut pending_path: Option<String> = None;
    for raw in handlers_src.lines() {
        let line = strip_line_comment(raw).trim();
        if let Some(rest) = line.strip_prefix("#[path")
            && let Some(lit) = first_string_literal(rest)
        {
            pending_path = Some(lit);
            continue;
        }
        if let Some(rest) = line.strip_prefix("mod ") {
            let ident = rest.trim_end_matches(';').trim();
            if !ident.is_empty() {
                let rel = pending_path.take().unwrap_or_else(|| format!("{ident}.rs"));
                mod_paths.insert(ident.to_owned(), rel);
            }
            continue;
        }
        if !line.starts_with("#[") && !line.is_empty() {
            pending_path = None;
        }
    }

    let mut result = Vec::new();
    let Some(fn_idx) = handlers_src.find("fn handler_table") else {
        return result;
    };
    let body = extract_brace_block(&handlers_src[fn_idx..]).unwrap_or("");
    let mut pending_referee = false;
    for raw in body.lines() {
        let line = strip_line_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line.contains("cfg(feature = \"referee\")") {
            pending_referee = true;
            continue;
        }
        if line.starts_with("#[") {
            continue;
        }
        if let Some((mod_ident, rest)) = line.split_once("::register(")
            && rest.contains("table")
        {
            let ident = mod_ident.trim();
            if let Some(rel) = mod_paths.get(ident) {
                result.push((rel.clone(), pending_referee));
            }
        }
        pending_referee = false;
    }
    result
}

/// Extract unconditionally registered verb names from a handler module source file.
///
/// Tracks brace depth inside every `fn register(...)` body so conditional registrations
/// nested inside `if ... { ... }` (such as interim gauntlet harnesses) are excluded, matching
/// the default `frob capabilities --json` output. For `operator.rs`, also reads `const BINDINGS`.
fn extract_registered_verbs(src: &str, include_operator_bindings: bool) -> Vec<String> {
    let mut verbs = Vec::new();

    if include_operator_bindings
        && let Some(idx) = src.find("const BINDINGS")
        && let Some(after_eq) = src[idx..].find("= &[")
    {
        let tail = &src[idx + after_eq + 4..];
        if let Some(end) = tail.find("];") {
            for raw in tail[..end].lines() {
                let line = strip_line_comment(raw).trim();
                if line.starts_with('(')
                    && let Some(lit) = first_string_literal(line)
                {
                    verbs.push(lit);
                }
            }
        }
    }

    let mut cursor = 0usize;
    while let Some(rel) = src[cursor..].find("fn register(") {
        let fn_start = cursor + rel;
        let Some(body) = extract_brace_block(&src[fn_start..]) else {
            break;
        };
        collect_top_level_register_calls(body, &mut verbs);
        cursor = fn_start + "fn register(".len();
    }

    verbs
}

fn collect_top_level_register_calls(body: &str, out: &mut Vec<String>) {
    // Strip `//` comments line-by-line before scanning so comments cannot contain braces or calls.
    let cleaned: String = body
        .lines()
        .map(strip_line_comment)
        .collect::<Vec<_>>()
        .join("\n");

    let bytes = cleaned.as_bytes();
    let mut i = 0usize;
    let mut depth: usize = 0;
    let mut in_str = false;
    let mut escaped = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => {
                in_str = true;
                i += 1;
            }
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            _ => {
                const NEEDLE: &[u8] = b"table.register(";
                if depth == 0 && bytes[i..].starts_with(NEEDLE) {
                    let arg_slice = cleaned[i + NEEDLE.len()..].trim_start();
                    if arg_slice.starts_with('"')
                        && let Some(lit) = first_string_literal(arg_slice)
                    {
                        out.push(lit);
                    }
                    i += NEEDLE.len();
                } else {
                    i += 1;
                }
            }
        }
    }
}

fn strip_line_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_str = false;
    let mut escaped = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            return &line[..i];
        }
        i += 1;
    }
    line
}

fn first_string_literal(s: &str) -> Option<String> {
    let start = s.find('"')? + 1;
    let mut out = String::new();
    let mut escaped = false;
    for ch in s[start..].chars() {
        if escaped {
            out.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    None
}

fn extract_brace_block(s: &str) -> Option<&str> {
    let open = s.find('{')?;
    let bytes = s.as_bytes();
    let mut i = open + 1;
    let mut depth = 1usize;
    let mut in_str = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&s[open + 1..i]);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::check_generated::run_check;
    use crate::generate::{BUILTIN_GENERATORS, GeneratorRow};

    fn fresh_fixture_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "frob_xtask_crate_status_{tag}_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("mkdir fixture workspace");
        dir
    }

    fn write_file(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("mkdir parent");
        }
        fs::write(path, content).expect("write fixture file");
    }

    fn crate_status_row() -> GeneratorRow {
        BUILTIN_GENERATORS
            .iter()
            .copied()
            .find(|r| r.name == CRATE_STATUS_GENERATOR)
            .expect("crate-status-table must be registered in BUILTIN_GENERATORS")
    }

    /// Build a minimal self-contained Cargo workspace with:
    /// - `frob-cli` (binary `frob`, depends on `lib-reach`)
    /// - `lib-reach` (reachable library)
    /// - `lib-unreach` (unreachable library)
    /// - `tool-check` (tooling binary outside `frob-cli`)
    fn build_small_fixture_workspace(tag: &str) -> PathBuf {
        let dir = fresh_fixture_dir(tag);
        write_file(
            &dir.join("Cargo.toml"),
            "[workspace]\nresolver = \"2\"\nmembers = [\n  \"crates/frob-cli\",\n  \"crates/lib-reach\",\n  \"crates/lib-unreach\",\n  \"crates/tool-check\",\n]\n",
        );
        write_file(
            &dir.join("crates/frob-cli/Cargo.toml"),
            "[package]\nname = \"frob-cli\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[[bin]]\nname = \"frob\"\npath = \"src/main.rs\"\n\n[dependencies]\nlib-reach = { path = \"../lib-reach\" }\n",
        );
        write_file(&dir.join("crates/frob-cli/src/main.rs"), "fn main() {}\n");

        write_file(
            &dir.join("crates/lib-reach/Cargo.toml"),
            "[package]\nname = \"lib-reach\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        );
        write_file(
            &dir.join("crates/lib-reach/src/lib.rs"),
            "pub const OK: bool = true;\n",
        );

        write_file(
            &dir.join("crates/lib-unreach/Cargo.toml"),
            "[package]\nname = \"lib-unreach\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        );
        write_file(
            &dir.join("crates/lib-unreach/src/lib.rs"),
            "pub const WAIT: bool = true;\n",
        );

        write_file(
            &dir.join("crates/tool-check/Cargo.toml"),
            "[package]\nname = \"tool-check\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[[bin]]\nname = \"tool-check\"\npath = \"src/main.rs\"\n",
        );
        write_file(&dir.join("crates/tool-check/src/main.rs"), "fn main() {}\n");

        write_file(
            &dir.join("README.md"),
            "# Fixture\n\n## Honest status\n\n<!-- crates:begin -->\n<!-- crates:end -->\n",
        );
        dir
    }

    #[test]
    fn fixture_workspace_classifies_reachable_unreachable_and_tooling() {
        let dir = build_small_fixture_workspace("classify");
        let row = crate_status_row();

        let written = run_check(&dir, &[row], true).expect("write crate status block");
        assert!(
            written.findings.is_empty(),
            "unexpected findings on --write: {:?}",
            written.findings
        );
        let verified = run_check(&dir, &[row], false).expect("verify crate status block");
        assert!(
            verified.findings.is_empty(),
            "freshly written fixture must pass check-generated: {:?}",
            verified.findings
        );

        let readme = fs::read_to_string(dir.join("README.md")).expect("read fixture README");
        let (_, block, _, _) = split_readme_crates_block(&readme).expect("split crates block");

        for expected_row in [
            "| `frob-cli` | runs from frob | `frob` | — |",
            "| `lib-reach` | runs from frob | `frob` | — |",
            "| `lib-unreach` | library with tests, not reachable yet | — | — |",
            "| `tool-check` | registry and tooling | `tool-check` | — |",
        ] {
            assert!(
                block.contains(expected_row),
                "expected row `{expected_row}` in block:\n{block}"
            );
        }

        // Each workspace crate appears exactly once in the table.
        let mut seen = Vec::new();
        for line in block.lines() {
            if let Some(name) = extract_row_crate_name(line) {
                seen.push(name);
            }
        }
        assert_eq!(
            seen,
            vec!["frob-cli", "lib-reach", "lib-unreach", "tool-check"]
        );
    }

    #[test]
    fn making_unreachable_crate_reachable_fails_until_regenerated() {
        let dir = build_small_fixture_workspace("reach_change");
        let row = crate_status_row();

        let w = run_check(&dir, &[row], true).expect("initial write");
        assert!(w.findings.is_empty(), "{:?}", w.findings);

        // Wire `lib-unreach` into `frob-cli`.
        write_file(
            &dir.join("crates/frob-cli/Cargo.toml"),
            "[package]\nname = \"frob-cli\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[[bin]]\nname = \"frob\"\npath = \"src/main.rs\"\n\n[dependencies]\nlib-reach = { path = \"../lib-reach\" }\nlib-unreach = { path = \"../lib-unreach\" }\n",
        );

        // `check-generated` must fail and name `lib-unreach` until regenerated.
        let stale = run_check(&dir, &[row], false).expect("check stale README");
        assert!(
            stale.findings.iter().any(|f| {
                f.rule == RULE_DIFFERS && f.path == "README.md" && f.message.contains("lib-unreach")
            }),
            "making lib-unreach reachable must fail check-generated and name it, got: {:?}",
            stale.findings
        );

        // Regenerate with `--write`: table moves `lib-unreach` into `runs from frob` and passes.
        let regen = run_check(&dir, &[row], true).expect("regenerate README");
        assert!(regen.findings.is_empty(), "{:?}", regen.findings);
        let clean = run_check(&dir, &[row], false).expect("re-check regenerated README");
        assert!(clean.findings.is_empty(), "{:?}", clean.findings);

        let readme = fs::read_to_string(dir.join("README.md")).expect("read regenerated README");
        assert!(
            readme.contains("| `lib-unreach` | runs from frob | `frob` | — |"),
            "regenerated README must move lib-unreach to `runs from frob`:\n{readme}"
        );
    }

    #[test]
    fn negative_control_hand_edited_unreachable_crate_fails_and_names_it() {
        let dir = build_small_fixture_workspace("neg_ctrl");
        let row = crate_status_row();

        let w = run_check(&dir, &[row], true).expect("initial write");
        assert!(w.findings.is_empty(), "{:?}", w.findings);

        // Hand-edit `lib-unreach` in README.md to falsely claim `runs from frob`.
        let readme_path = dir.join("README.md");
        let orig = fs::read_to_string(&readme_path).expect("read README");
        let planted = orig.replacen(
            "| `lib-unreach` | library with tests, not reachable yet | — | — |",
            "| `lib-unreach` | runs from frob | `frob` | — |",
            1,
        );
        assert_ne!(planted, orig, "must plant hand-edit on lib-unreach");
        fs::write(&readme_path, planted).expect("write hand-edited README");

        let nc = run_check(&dir, &[row], false).expect("check negative control");
        assert!(
            nc.findings.iter().any(|f| {
                f.rule == RULE_DIFFERS
                    && f.path == "README.md"
                    && f.line.is_some()
                    && f.message.contains("lib-unreach")
            }),
            "hand-editing lib-unreach to `runs from frob` must trigger RULE_DIFFERS naming `lib-unreach`, got: {:?}",
            nc.findings
        );
    }

    #[test]
    fn real_repo_crate_status_block_is_current() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("xtask lives under crates/xtask");
        let row = crate_status_row();
        let outcome = run_check(root, &[row], false).expect("check real repo crate status");
        assert!(
            outcome.findings.is_empty(),
            "README.md crate status table drifted from workspace metadata: {:?}",
            outcome.findings
        );
    }
}

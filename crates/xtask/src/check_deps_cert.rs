//! `xtask check-deps` independent-auditor rules (`N34-25`, L-9, ADR-WS-02, INV-WS-02,
//! RISK-36, GATE-WS-03 clause (a)).
//!
//! Enforces the structural independence of `crates/frob-cert` beyond the two manifest
//! rules (`L-9.cert-has-deps`, `L-9.cert-dependent`) owned by `BD-003`:
//! 1. `cert.inherits-workspace`: no `workspace = true` inheritance anywhere in
//!    `crates/frob-cert/Cargo.toml` (dotted key, inline table, or section key).
//! 2. `cert.no-toolchain-file` & `cert.toolchain-moved`: `crates/frob-cert/rust-toolchain.toml`
//!    exists, names a pinned stable channel (`1.N` or `1.N.P`), and matches `[auditor].stable`
//!    in `franken-stack.lock` when recorded.
//! 3. (Not repeated here) `#![forbid(unsafe_code)]` is owned exclusively by `check-unsafe`
//!    (`unsafe.cert-forbid`, `N34-07`) per GATE-WS-01's one-owner rule.
//! 4. `cert.ambient-access`: textual source scan of `crates/frob-cert/src` forbidding
//!    `std::env` (except CLI argv `std::env::args`/`std::env::args_os` in `src/bin/*.rs`),
//!    `std::net`, `std::process::Command`, `std::os::unix::net`, and `extern "C"` blocks.
//! 5. `cert.source-escape`: forbids `#[path = "..."]`, `include!`/`include_str!`/`include_bytes!`
//!    resolving outside `crates/frob-cert/`, symbolic links anywhere inside `crates/frob-cert/`,
//!    and build scripts (`build.rs` or `[package].build`).
//! 6. `cert.shared-source`: linear-time rolling-hash scan over comment- and blank-stripped
//!    normalized lines detecting any whole-file identity or >=40 consecutive identical code
//!    lines shared between `crates/frob-cert/src` and any other crate of this repository or
//!    sibling named in `franken-stack.lock` (`frob-conformance` oracle/test-vector paths exempt).
//! 7. `cert.writer-links-reader`: `frob-lemma` or any layer 0..=5 crate depending on `frob-cert`
//!    directly or transitively through any repository crate other than the three allowed
//!    (`frob-verbs`, `frob-cli`, `frob-conformance`).
//! 8. `facts.frob_cert`: dependency count (GATE-WS-03 clause (a)), line count against the
//!    12,000-line cap, stable channel, dependents, and shared-source count.
//!
//! Determinism class D0: findings and facts are sorted deterministically; zero `unsafe`;
//! prints nothing (rule L-7); reads all TOML exclusively via `frob_core::registry::toml`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};

use frob_core::registry::toml::{self, Table, Value};

use crate::check_deps::CERT_ALLOWED_DEPENDENTS;
use crate::crate_map::{CrateRow, Finding, Layer, lookup_in};
use crate::metadata::{PackageMeta, ResolvedWorkspace, normalize_rel_path};
use crate::report::FactValue;
use crate::stack::lock::StackLock;

/// Rule identifier for workspace inheritance in `crates/frob-cert/Cargo.toml` (`N34-25`).
pub const RULE_CERT_INHERITS_WORKSPACE: &str = "cert.inherits-workspace";
/// Rule identifier for missing or non-stable `crates/frob-cert/rust-toolchain.toml` (`N34-25`).
pub const RULE_CERT_NO_TOOLCHAIN_FILE: &str = "cert.no-toolchain-file";
/// Rule identifier for `crates/frob-cert/rust-toolchain.toml` diverging from `franken-stack.lock` `[auditor].stable` (`N34-25`).
pub const RULE_CERT_TOOLCHAIN_MOVED: &str = "cert.toolchain-moved";
/// Rule identifier for forbidden ambient-access APIs or `extern "C"` blocks in `crates/frob-cert/src` (`N34-25`).
pub const RULE_CERT_AMBIENT_ACCESS: &str = "cert.ambient-access";
/// Rule identifier for out-of-crate `#[path]`/`include*!`, symlinks, or `build.rs` in `crates/frob-cert` (`N34-25`).
pub const RULE_CERT_SOURCE_ESCAPE: &str = "cert.source-escape";
/// Rule identifier for normalized file identity or >=40-line code sharing with another crate or sibling (`N34-25`, RISK-36).
pub const RULE_CERT_SHARED_SOURCE: &str = "cert.shared-source";
/// Rule identifier for `frob-lemma` or any layer 0..=5 crate depending on `frob-cert` directly or transitively (`N34-25`, L-9).
pub const RULE_CERT_WRITER_LINKS_READER: &str = "cert.writer-links-reader";

/// Line-count budget for `crates/frob-cert/src` (ADR-WS-02).
pub const CERT_LINE_CAP: usize = 12_000;
/// Minimum consecutive normalized code lines triggering `cert.shared-source` (DESIGN, RISK-36).
pub const CERT_SHARED_RUN_THRESHOLD: usize = 40;

const ROLLING_BASE: u64 = 0x9E37_79B9_7F4A_7C15;
const FNV_OFFSET_BASIS: u64 = 0xCBF2_9CE4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;

/// Summary facts for the independent auditor reported under `facts.frob_cert` in `check-deps --json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertAuditFacts {
    pub present: bool,
    pub dependency_count: usize,
    pub cargo_tree_lines: usize,
    pub line_count: usize,
    pub line_cap: usize,
    pub stable_channel: Option<String>,
    pub stack_lock_auditor_stable: Option<String>,
    pub dependents: Vec<String>,
    pub shared_source_findings: usize,
}

impl CertAuditFacts {
    #[must_use]
    pub fn absent(stack_lock: &StackLock) -> Self {
        Self {
            present: false,
            dependency_count: 0,
            cargo_tree_lines: 0,
            line_count: 0,
            line_cap: CERT_LINE_CAP,
            stable_channel: None,
            stack_lock_auditor_stable: stack_lock
                .auditor
                .as_ref()
                .map(|a| a.stable.as_str().to_owned()),
            dependents: Vec::new(),
            shared_source_findings: 0,
        }
    }

    #[must_use]
    pub fn to_fact_value(&self) -> FactValue {
        let mut obj = BTreeMap::new();
        obj.insert("present".to_owned(), FactValue::Bool(self.present));
        obj.insert(
            "dependency_count".to_owned(),
            FactValue::int_usize(self.dependency_count),
        );
        obj.insert(
            "cargo_tree_lines".to_owned(),
            FactValue::int_usize(self.cargo_tree_lines),
        );
        obj.insert(
            "line_count".to_owned(),
            FactValue::int_usize(self.line_count),
        );
        obj.insert("line_cap".to_owned(), FactValue::int_usize(self.line_cap));
        obj.insert(
            "line_count_within_cap".to_owned(),
            FactValue::Bool(self.line_count <= self.line_cap),
        );
        obj.insert(
            "stable_channel".to_owned(),
            match &self.stable_channel {
                Some(ch) => FactValue::str(ch),
                None => FactValue::Null,
            },
        );
        obj.insert(
            "stack_lock_auditor_stable".to_owned(),
            match &self.stack_lock_auditor_stable {
                Some(ch) => FactValue::str(ch),
                None => FactValue::Null,
            },
        );
        obj.insert(
            "dependents".to_owned(),
            FactValue::str_array(self.dependents.clone()),
        );
        obj.insert(
            "shared_source_findings".to_owned(),
            FactValue::int_usize(self.shared_source_findings),
        );

        let mut clause_a = BTreeMap::new();
        clause_a.insert("gate".to_owned(), FactValue::str("GATE-WS-03"));
        clause_a.insert("clause".to_owned(), FactValue::str("a"));
        clause_a.insert(
            "dependency_count".to_owned(),
            FactValue::int_usize(self.dependency_count),
        );
        clause_a.insert(
            "satisfied".to_owned(),
            FactValue::Bool(self.present && self.dependency_count == 0),
        );
        obj.insert(
            "gate_ws_03_clause_a".to_owned(),
            FactValue::Object(clause_a),
        );

        FactValue::Object(obj)
    }
}

/// Evaluate all `N34-25` independent-auditor rules on the core workspace and return
/// structured `facts.frob_cert` metrics (including clause (a) of `GATE-WS-03`).
#[allow(clippy::too_many_arguments)]
pub fn evaluate_cert_auditor(
    repo_root: &Path,
    members: &[PackageMeta],
    resolved: &ResolvedWorkspace,
    resolved_all: Option<&ResolvedWorkspace>,
    stack_lock: &StackLock,
    crate_map: &[CrateRow],
    findings: &mut Vec<Finding>,
) -> CertAuditFacts {
    let Some(cert_pkg) = members.iter().find(|p| p.name == "frob-cert") else {
        return CertAuditFacts::absent(stack_lock);
    };

    let cert_dir = cert_pkg.crate_dir().to_path_buf();
    let cert_rel_dir = if cert_pkg.rel_dir.is_empty() {
        "crates/frob-cert".to_owned()
    } else {
        cert_pkg.rel_dir.clone()
    };

    // Rule 1: `cert.inherits-workspace` (+ `[package].build` check).
    check_manifest_workspace_inheritance(&cert_pkg.manifest_path, &cert_pkg.rel_manifest, findings);

    // Rule 2: `cert.no-toolchain-file` & `cert.toolchain-moved`.
    let stable_channel = check_cert_toolchain(&cert_dir, &cert_rel_dir, stack_lock, findings);

    // Rule 4: `cert.ambient-access` (source scan of `crates/frob-cert/src`).
    let cert_src_dir = cert_dir.join("src");
    let cert_src_files = collect_rs_files_no_symlinks(&cert_src_dir);
    let line_count = count_raw_lines(&cert_src_files);
    scan_ambient_access(repo_root, &cert_dir, &cert_src_files, findings);

    // Rule 5: `cert.source-escape` (build.rs, symlinks, #[path], include*!).
    scan_source_escapes(repo_root, &cert_dir, &cert_rel_dir, findings);

    // Rule 6: `cert.shared-source` (rolling hashes over normalized lines vs repo + siblings).
    let shared_source_findings =
        scan_shared_source(repo_root, &cert_dir, &cert_src_files, stack_lock, findings);

    // Rule 7: `cert.writer-links-reader` (`frob-lemma` or layers 0..=5 directly/transitively).
    check_writer_links_reader(members, resolved, resolved_all, crate_map, findings);

    // Rule 8: facts (`dependency_count`, `cargo_tree_lines`, `line_count`, `stable_channel`, `dependents`).
    let dependency_count = compute_cert_dependency_count(cert_pkg, resolved, resolved_all);
    let cargo_tree_lines = 1 + dependency_count;

    let mut dependents: Vec<String> = members
        .iter()
        .filter(|m| m.name != "frob-cert" && m.dependencies.iter().any(|d| d.name == "frob-cert"))
        .map(|m| m.name.clone())
        .collect();
    dependents.sort();
    dependents.dedup();

    CertAuditFacts {
        present: true,
        dependency_count,
        cargo_tree_lines,
        line_count,
        line_cap: CERT_LINE_CAP,
        stable_channel,
        stack_lock_auditor_stable: stack_lock
            .auditor
            .as_ref()
            .map(|a| a.stable.as_str().to_owned()),
        dependents,
        shared_source_findings,
    }
}

// ============================================================================
// Rule 1: `cert.inherits-workspace` (and custom `[package].build` script)
// ============================================================================

fn check_manifest_workspace_inheritance(
    manifest_path: &Path,
    rel_manifest: &str,
    findings: &mut Vec<Finding>,
) {
    let Ok(bytes) = fs::read(manifest_path) else {
        return;
    };

    let mut seen: BTreeSet<(String, Option<u32>)> = BTreeSet::new();
    let text = String::from_utf8_lossy(&bytes);

    match toml::parse(&bytes) {
        Ok(table) => {
            let mut prefix = Vec::new();
            walk_toml_for_workspace_true(&table, &mut prefix, &mut seen);
            check_toml_build_field(&table, rel_manifest, findings);
        }
        Err(_) => {
            scan_toml_text_for_build_field(&text, rel_manifest, findings);
        }
    }

    scan_toml_text_for_workspace_true(&text, &mut seen);

    for (key_path, line) in seen {
        findings.push(Finding {
            rule: RULE_CERT_INHERITS_WORKSPACE,
            subject: format!("frob-cert:{key_path}"),
            path: rel_manifest.to_owned(),
            line,
            message: format!(
                "`frob-cert` manifest inherits `{key_path}` from the workspace (`workspace = true`, ADR-WS-02: auditor manifest must state edition, version, and lints literally)"
            ),
            repair: format!(
                "replace workspace inheritance on `{key_path}` in `{rel_manifest}` with a literal value"
            ),
        });
    }
}

fn walk_toml_for_workspace_true(
    table: &Table,
    prefix: &mut Vec<String>,
    hits: &mut BTreeSet<(String, Option<u32>)>,
) {
    for (k, sp) in table.iter() {
        prefix.push(k.clone());
        match &sp.value {
            Value::Bool(true) if k == "workspace" => {
                hits.insert((prefix.join("."), Some(sp.line)));
            }
            Value::Table(sub) => {
                walk_toml_for_workspace_true(sub, prefix, hits);
            }
            Value::Array(items) => {
                for item in items {
                    if let Value::Table(sub) = &item.value {
                        walk_toml_for_workspace_true(sub, prefix, hits);
                    }
                }
            }
            _ => {}
        }
        prefix.pop();
    }
}

fn check_toml_build_field(table: &Table, rel_manifest: &str, findings: &mut Vec<Finding>) {
    let Some(pkg) = table.get("package").and_then(Value::as_table) else {
        return;
    };
    let Some(sp) = pkg.get_spanned("build") else {
        return;
    };
    let forbidden = match &sp.value {
        Value::Bool(false) => false,
        Value::Bool(true) => true,
        Value::Str(s) => !s.trim().is_empty(),
        _ => true,
    };
    if forbidden {
        findings.push(Finding {
            rule: RULE_CERT_SOURCE_ESCAPE,
            subject: "frob-cert:build-script".to_owned(),
            path: rel_manifest.to_owned(),
            line: Some(sp.line),
            message: "`frob-cert` declares a `[package].build` script (ADR-WS-02: auditor may not run a build script)".to_owned(),
            repair: format!("remove `[package].build` and any build script from `{rel_manifest}`"),
        });
    }
}

/// Lexical fallback scanner over `Cargo.toml` text handling Cargo dotted keys
/// (`edition.workspace = true`), inline tables (`edition = { workspace = true }`),
/// and table sections (`[lints]\nworkspace = true`) even when syntax lies outside
/// the strict TOML subset.
fn scan_toml_text_for_workspace_true(text: &str, hits: &mut BTreeSet<(String, Option<u32>)>) {
    let mut current_section = String::new();
    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        let code = strip_toml_line_comment(raw_line).trim();
        if code.is_empty() {
            continue;
        }
        if code.starts_with('[') && code.ends_with(']') {
            let inner = code.trim_start_matches('[').trim_end_matches(']').trim();
            current_section = inner.to_owned();
            continue;
        }
        let Some((lhs_raw, rhs_raw)) = split_toml_key_value(code) else {
            continue;
        };
        let lhs = lhs_raw.trim();
        let rhs = rhs_raw.trim();

        // Case A: bare `workspace = true` inside a `[section]` table (e.g. `[lints]\nworkspace = true`).
        if lhs == "workspace" && is_toml_bool_true(rhs) {
            let full = if current_section.is_empty() {
                "workspace".to_owned()
            } else {
                format!("{current_section}.workspace")
            };
            insert_if_line_unrecorded(hits, full, line_no);
            continue;
        }

        // Case B: dotted key `<key>.workspace = true` (e.g. `edition.workspace = true`).
        let dotted_parts: Vec<&str> = lhs.split('.').map(|p| p.trim().trim_matches('"')).collect();
        if dotted_parts.len() >= 2
            && dotted_parts.last().copied() == Some("workspace")
            && is_toml_bool_true(rhs)
        {
            let clean_lhs = dotted_parts.join(".");
            let full = if current_section.is_empty() {
                clean_lhs
            } else {
                format!("{current_section}.{clean_lhs}")
            };
            insert_if_line_unrecorded(hits, full, line_no);
            continue;
        }

        // Case C: inline table `{ ..., workspace = true, ... }`.
        if rhs.starts_with('{') && inline_table_has_workspace_true(rhs) {
            let clean_lhs = lhs.replace('"', "");
            let full = if current_section.is_empty() {
                format!("{clean_lhs}.workspace")
            } else {
                format!("{current_section}.{clean_lhs}.workspace")
            };
            insert_if_line_unrecorded(hits, full, line_no);
        }
    }
}

fn scan_toml_text_for_build_field(text: &str, rel_manifest: &str, findings: &mut Vec<Finding>) {
    let mut in_package = false;
    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        let code = strip_toml_line_comment(raw_line).trim();
        if code.starts_with('[') && code.ends_with(']') {
            let inner = code.trim_start_matches('[').trim_end_matches(']').trim();
            in_package = inner == "package";
            continue;
        }
        if !in_package {
            continue;
        }
        let Some((lhs, rhs)) = split_toml_key_value(code) else {
            continue;
        };
        if lhs.trim() == "build" && rhs.trim() != "false" {
            findings.push(Finding {
                rule: RULE_CERT_SOURCE_ESCAPE,
                subject: "frob-cert:build-script".to_owned(),
                path: rel_manifest.to_owned(),
                line: Some(line_no),
                message: "`frob-cert` declares a `[package].build` script (ADR-WS-02: auditor may not run a build script)".to_owned(),
                repair: format!("remove `[package].build` and any build script from `{rel_manifest}`"),
            });
        }
    }
}

fn insert_if_line_unrecorded(
    hits: &mut BTreeSet<(String, Option<u32>)>,
    key_path: String,
    line_no: u32,
) {
    if !hits.iter().any(|(_, l)| *l == Some(line_no)) {
        hits.insert((key_path, Some(line_no)));
    }
}

fn strip_toml_line_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_basic = false;
    let mut in_literal = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_basic {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_basic = false;
            }
            i += 1;
            continue;
        }
        if in_literal {
            if b == b'\'' {
                in_literal = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_basic = true,
            b'\'' => in_literal = true,
            b'#' => return &line[..i],
            _ => {}
        }
        i += 1;
    }
    line
}

fn split_toml_key_value(code: &str) -> Option<(&str, &str)> {
    let bytes = code.as_bytes();
    let mut in_basic = false;
    let mut in_literal = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_basic {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_basic = false;
            }
            i += 1;
            continue;
        }
        if in_literal {
            if b == b'\'' {
                in_literal = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_basic = true,
            b'\'' => in_literal = true,
            b'=' => return Some((&code[..i], &code[i + 1..])),
            _ => {}
        }
        i += 1;
    }
    None
}

fn is_toml_bool_true(rhs: &str) -> bool {
    rhs.trim() == "true"
}

fn inline_table_has_workspace_true(rhs: &str) -> bool {
    let trimmed = rhs.trim();
    let Some(inner) = trimmed.strip_prefix('{') else {
        return false;
    };
    let inner = inner.strip_suffix('}').unwrap_or(inner);
    for entry in split_top_level_commas(inner) {
        if let Some((k, v)) = split_toml_key_value(entry.trim()) {
            let key_clean = k.trim().trim_matches('"');
            if key_clean == "workspace" && is_toml_bool_true(v) {
                return true;
            }
        }
    }
    false
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut start = 0;
    let mut in_basic = false;
    let mut in_literal = false;
    let mut depth: usize = 0;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_basic {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_basic = false;
            }
            i += 1;
            continue;
        }
        if in_literal {
            if b == b'\'' {
                in_literal = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_basic = true,
            b'\'' => in_literal = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if start <= s.len() {
        out.push(&s[start..]);
    }
    out
}

// ============================================================================
// Rule 2: `cert.no-toolchain-file` & `cert.toolchain-moved`
// ============================================================================

/// Returns true iff `channel` is a pinned stable Rust release of the form `1.N` or `1.N.P`.
#[must_use]
pub fn is_pinned_stable_channel(channel: &str) -> bool {
    let parts: Vec<&str> = channel.split('.').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return false;
    }
    if parts[0] != "1" {
        return false;
    }
    parts[1..].iter().all(|part| {
        !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_digit())
            && (part.len() == 1 || !part.starts_with('0'))
    })
}

fn check_cert_toolchain(
    cert_dir: &Path,
    cert_rel_dir: &str,
    stack_lock: &StackLock,
    findings: &mut Vec<Finding>,
) -> Option<String> {
    let tc_path = cert_dir.join("rust-toolchain.toml");
    let tc_rel = format!("{cert_rel_dir}/rust-toolchain.toml");

    let Ok(bytes) = fs::read(&tc_path) else {
        findings.push(Finding {
            rule: RULE_CERT_NO_TOOLCHAIN_FILE,
            subject: "frob-cert:toolchain".to_owned(),
            path: tc_rel.clone(),
            line: None,
            message: format!(
                "independent auditor toolchain file `{tc_rel}` is missing (ADR-WS-02: must pin a stable 1.N or 1.N.P release)"
            ),
            repair: format!(
                "create `{tc_rel}` with `[toolchain]` and `channel = \"1.N.P\"` matching `[auditor].stable` in franken-stack.lock"
            ),
        });
        return None;
    };

    let root = match toml::parse(&bytes) {
        Ok(t) => t,
        Err(err) => {
            findings.push(Finding {
                rule: RULE_CERT_NO_TOOLCHAIN_FILE,
                subject: "frob-cert:toolchain".to_owned(),
                path: tc_rel.clone(),
                line: None,
                message: format!("failed to parse `{tc_rel}` as strict TOML: {err}"),
                repair: format!(
                    "fix `{tc_rel}` to specify `[toolchain]` with a stable `1.N` or `1.N.P` channel"
                ),
            });
            return None;
        }
    };

    let channel_sp = root
        .get("toolchain")
        .and_then(Value::as_table)
        .and_then(|t| t.get_spanned("channel"));

    let Some(sp) = channel_sp else {
        findings.push(Finding {
            rule: RULE_CERT_NO_TOOLCHAIN_FILE,
            subject: "frob-cert:toolchain".to_owned(),
            path: tc_rel.clone(),
            line: None,
            message: format!("`{tc_rel}` is missing `[toolchain].channel`"),
            repair: format!("set `[toolchain].channel = \"1.N.P\"` in `{tc_rel}`"),
        });
        return None;
    };

    let Some(channel) = sp.value.as_str() else {
        findings.push(Finding {
            rule: RULE_CERT_NO_TOOLCHAIN_FILE,
            subject: "frob-cert:toolchain".to_owned(),
            path: tc_rel.clone(),
            line: Some(sp.line),
            message: format!("`{tc_rel}` `[toolchain].channel` must be a string"),
            repair: format!("set `[toolchain].channel = \"1.N.P\"` in `{tc_rel}`"),
        });
        return None;
    };

    if !is_pinned_stable_channel(channel) {
        findings.push(Finding {
            rule: RULE_CERT_NO_TOOLCHAIN_FILE,
            subject: format!("frob-cert:toolchain:{channel}"),
            path: tc_rel.clone(),
            line: Some(sp.line),
            message: format!(
                "`{tc_rel}` pins channel `{channel}`, which is not a pinned stable release (`1.N` or `1.N.P`; nightly/beta/unpinned channels are forbidden for the auditor)"
            ),
            repair: format!("pin a stable `1.N` or `1.N.P` compiler channel in `{tc_rel}`"),
        });
        return None;
    }

    if let Some(ref auditor) = stack_lock.auditor
        && auditor.stable.as_str() != channel
    {
        findings.push(Finding {
            rule: RULE_CERT_TOOLCHAIN_MOVED,
            subject: format!("frob-cert:toolchain:{channel}"),
            path: tc_rel,
            line: Some(sp.line),
            message: format!(
                "`crates/frob-cert/rust-toolchain.toml` pins `{channel}`, differing from `franken-stack.lock` `[auditor].stable = \"{}\"` (moving the auditor compiler requires an ADR and a lock edit)",
                auditor.stable
            ),
            repair: format!(
                "align `crates/frob-cert/rust-toolchain.toml` with `[auditor].stable = \"{}\"` or record an ADR updating `franken-stack.lock`",
                auditor.stable
            ),
        });
    }

    Some(channel.to_owned())
}

// ============================================================================
// Rule 4: `cert.ambient-access`
// ============================================================================

fn scan_ambient_access(
    repo_root: &Path,
    cert_dir: &Path,
    cert_src_files: &[PathBuf],
    findings: &mut Vec<Finding>,
) {
    let bin_dir = cert_dir.join("src/bin");

    for file in cert_src_files {
        let Ok(raw) = fs::read_to_string(file) else {
            continue;
        };
        let rel_path = path_rel_to(repo_root, file);
        let is_bin_file = file.starts_with(&bin_dir);

        let comment_stripped = strip_rust_comments_keep_lines(&raw);
        let code_only = mask_rust_string_literals_keep_lines(&comment_stripped);

        // Scan 1: `extern "C"` (and other non-Rust ABI extern blocks / fns) on comment-stripped text.
        scan_extern_c_blocks(&comment_stripped, &rel_path, findings);

        // Scan 2: forbidden std paths on string-masked, comment-stripped text.
        scan_forbidden_std_paths(&code_only, &rel_path, is_bin_file, findings);
    }
}

fn scan_extern_c_blocks(comment_stripped: &str, rel_path: &str, findings: &mut Vec<Finding>) {
    let bytes = comment_stripped.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut line: u32 = 1;
    let mut in_str = false;
    let mut raw_hashes: Option<usize> = None;

    while i < len {
        let b = bytes[i];
        if b == b'\n' {
            line = line.saturating_add(1);
        }

        if let Some(hashes) = raw_hashes {
            if b == b'"' && has_n_hashes(bytes, i + 1, hashes) {
                raw_hashes = None;
                i += 1 + hashes;
                continue;
            }
            i += 1;
            continue;
        }
        if in_str {
            if b == b'\\' {
                if i + 1 < len && bytes[i + 1] == b'\n' {
                    line = line.saturating_add(1);
                }
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }

        if let Some((hashes, quote_idx)) = match_raw_string_with_prefix(bytes, i) {
            raw_hashes = Some(hashes);
            i = quote_idx + 1;
            continue;
        }
        if b == b'\''
            && let Some(end_idx) = match_char_literal_end_bytes(bytes, i)
        {
            i = end_idx;
            continue;
        }
        if b == b'"' {
            in_str = true;
            i += 1;
            continue;
        }

        if b == b'e'
            && i + 6 <= len
            && &bytes[i..i + 6] == b"extern"
            && (i == 0 || !is_ident_byte(bytes[i - 1]))
            && (i + 6 == len || !is_ident_byte(bytes[i + 6]))
        {
            let mut j = skip_ascii_ws(bytes, i + 6);
            if j < len && bytes[j] == b'{' {
                findings.push(ambient_finding(
                    rel_path,
                    line,
                    "extern \"C\"",
                    "bare `extern { ... }` FFI block",
                ));
            } else if j < len && bytes[j] == b'"' {
                let start_abi = j + 1;
                j += 1;
                while j < len && bytes[j] != b'"' && bytes[j] != b'\n' {
                    if bytes[j] == b'\\' {
                        j += 2;
                        continue;
                    }
                    j += 1;
                }
                if j < len && bytes[j] == b'"' {
                    let abi = &comment_stripped[start_abi..j];
                    if abi != "Rust" {
                        findings.push(ambient_finding(
                            rel_path,
                            line,
                            "extern \"C\"",
                            &format!("`extern \"{abi}\"` foreign-ABI declaration"),
                        ));
                    }
                }
            }
            i += 6;
            continue;
        }

        i += 1;
    }
}

fn scan_forbidden_std_paths(
    code_only: &str,
    rel_path: &str,
    is_bin_file: bool,
    findings: &mut Vec<Finding>,
) {
    // Detect direct qualified paths, aliased `use std::... as ...`, and arbitrarily nested
    // grouped imports (`use std::{..., process::Command, ...}`, `use std::os::{unix::net::...}`,
    // `use std::process::{..., Command, ...}`, etc.) with optional whitespace around `::`.
    let tokens = tokenize_code_with_lines(code_only);
    let n = tokens.len();

    let mut i = 0;
    while i < n {
        if tokens[i].text == "std" && i + 2 < n && tokens[i + 1].text == "::" {
            let line = tokens[i].line;
            let seg = tokens[i + 2].text.as_str();
            match seg {
                "*" => {
                    findings.push(ambient_finding(
                        rel_path,
                        line,
                        "std::*",
                        "forbidden `std::*` wildcard import",
                    ));
                }
                "env" => {
                    // In `src/bin/*.rs` ONLY, allow direct CLI argv access `std::env::args(` or
                    // `std::env::args_os(` (the sole std-only mechanism to read CLI filenames).
                    let allowed_bin_argv = is_bin_file
                        && i + 5 < n
                        && tokens[i + 3].text == "::"
                        && matches!(tokens[i + 4].text.as_str(), "args" | "args_os")
                        && tokens[i + 5].text == "(";
                    if !allowed_bin_argv {
                        findings.push(ambient_finding(
                            rel_path,
                            line,
                            "std::env",
                            "forbidden `std::env` ambient environment access",
                        ));
                    }
                }
                "net" => {
                    findings.push(ambient_finding(
                        rel_path,
                        line,
                        "std::net",
                        "forbidden `std::net` networking access",
                    ));
                }
                "process" => {
                    if i + 4 < n && tokens[i + 3].text == "::" {
                        let next_tok = tokens[i + 4].text.as_str();
                        if next_tok == "Command" || next_tok == "*" {
                            findings.push(ambient_finding(
                                rel_path,
                                line,
                                "std::process::Command",
                                &format!(
                                    "forbidden `std::process::{next_tok}` process spawning access"
                                ),
                            ));
                        } else if next_tok == "{" {
                            let mut leaves = Vec::new();
                            let next_i = collect_use_brace_leaves(
                                &tokens,
                                i + 4,
                                &["std".to_owned(), "process".to_owned()],
                                &mut leaves,
                            );
                            emit_forbidden_std_leaves(&tokens, &leaves, rel_path, findings);
                            i = next_i;
                            continue;
                        }
                    } else if is_use_prefix(&tokens, i) {
                        let bound = if i + 4 < n && tokens[i + 3].text == "as" {
                            tokens[i + 4].text.as_str()
                        } else {
                            "process"
                        };
                        if has_ident_colon_ident(&tokens, bound, "Command") {
                            findings.push(ambient_finding(
                                rel_path,
                                line,
                                "std::process::Command",
                                &format!(
                                    "forbidden `std::process` import used for `{bound}::Command`"
                                ),
                            ));
                        }
                    }
                }
                "os" => {
                    if i + 4 < n && tokens[i + 3].text == "::" {
                        let next_tok = tokens[i + 4].text.as_str();
                        if next_tok == "*" {
                            findings.push(ambient_finding(
                                rel_path,
                                line,
                                "std::os::unix::net",
                                "forbidden `std::os::*` wildcard import",
                            ));
                        } else if next_tok == "{" {
                            let mut leaves = Vec::new();
                            let next_i = collect_use_brace_leaves(
                                &tokens,
                                i + 4,
                                &["std".to_owned(), "os".to_owned()],
                                &mut leaves,
                            );
                            emit_forbidden_std_leaves(&tokens, &leaves, rel_path, findings);
                            i = next_i;
                            continue;
                        } else if next_tok == "unix" {
                            if i + 6 < n && tokens[i + 5].text == "::" {
                                let unix_tok = tokens[i + 6].text.as_str();
                                if unix_tok == "net" || unix_tok == "*" {
                                    findings.push(ambient_finding(
                                        rel_path,
                                        line,
                                        "std::os::unix::net",
                                        &format!(
                                            "forbidden `std::os::unix::{unix_tok}` socket access"
                                        ),
                                    ));
                                } else if unix_tok == "{" {
                                    let mut leaves = Vec::new();
                                    let next_i = collect_use_brace_leaves(
                                        &tokens,
                                        i + 6,
                                        &["std".to_owned(), "os".to_owned(), "unix".to_owned()],
                                        &mut leaves,
                                    );
                                    emit_forbidden_std_leaves(&tokens, &leaves, rel_path, findings);
                                    i = next_i;
                                    continue;
                                }
                            } else if is_use_prefix(&tokens, i) {
                                let bound = if i + 6 < n && tokens[i + 5].text == "as" {
                                    tokens[i + 6].text.as_str()
                                } else {
                                    "unix"
                                };
                                if has_ident_colon_ident(&tokens, bound, "net") {
                                    findings.push(ambient_finding(
                                        rel_path,
                                        line,
                                        "std::os::unix::net",
                                        &format!(
                                            "forbidden `std::os::unix` import used for `{bound}::net`"
                                        ),
                                    ));
                                }
                            }
                        }
                    } else if is_use_prefix(&tokens, i) {
                        let bound = if i + 4 < n && tokens[i + 3].text == "as" {
                            tokens[i + 4].text.as_str()
                        } else {
                            "os"
                        };
                        if has_ident_colon_pair(&tokens, bound, "unix", "net") {
                            findings.push(ambient_finding(
                                rel_path,
                                line,
                                "std::os::unix::net",
                                &format!(
                                    "forbidden `std::os` import used for `{bound}::unix::net`"
                                ),
                            ));
                        }
                    }
                }
                "{" => {
                    let mut leaves = Vec::new();
                    let next_i =
                        collect_use_brace_leaves(&tokens, i + 2, &["std".to_owned()], &mut leaves);
                    emit_forbidden_std_leaves(&tokens, &leaves, rel_path, findings);
                    i = next_i;
                    continue;
                }
                _ => {}
            }
        }
        i += 1;
    }
}

struct UseLeaf {
    segments: Vec<String>,
    alias: Option<String>,
    line: u32,
}

fn is_use_prefix(tokens: &[CodeToken], std_idx: usize) -> bool {
    (std_idx > 0 && tokens[std_idx - 1].text == "use")
        || (std_idx > 1 && tokens[std_idx - 1].text == "::" && tokens[std_idx - 2].text == "use")
}

fn collect_use_brace_leaves(
    tokens: &[CodeToken],
    open_idx: usize,
    prefix: &[String],
    out: &mut Vec<UseLeaf>,
) -> usize {
    if open_idx >= tokens.len() || tokens[open_idx].text != "{" {
        return open_idx;
    }
    let mut i = open_idx + 1;
    let n = tokens.len();
    while i < n && !matches!(tokens[i].text.as_str(), "}" | ";") {
        if tokens[i].text == "," {
            i += 1;
            continue;
        }
        let item_line = tokens[i].line;
        let mut segs: Vec<String> = prefix.to_vec();
        let mut alias: Option<String> = None;
        let mut expanded_nested = false;

        while i < n && !matches!(tokens[i].text.as_str(), "," | "}" | ";") {
            let t = tokens[i].text.as_str();
            if t == "::" {
                i += 1;
                continue;
            }
            if t == "{" {
                i = collect_use_brace_leaves(tokens, i, &segs, out);
                expanded_nested = true;
                break;
            }
            if t == "as" {
                if i + 1 < n {
                    alias = Some(tokens[i + 1].text.clone());
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            segs.push(t.to_owned());
            i += 1;
        }

        if !expanded_nested && segs.len() > prefix.len() {
            out.push(UseLeaf {
                segments: segs,
                alias,
                line: item_line,
            });
        }
        if i < n && tokens[i].text == "," {
            i += 1;
        }
    }
    if i < n && tokens[i].text == "}" {
        i + 1
    } else {
        i
    }
}

fn emit_forbidden_std_leaves(
    tokens: &[CodeToken],
    leaves: &[UseLeaf],
    rel_path: &str,
    findings: &mut Vec<Finding>,
) {
    let mut emitted: BTreeSet<&'static str> = BTreeSet::new();
    for leaf in leaves {
        let mut segs: Vec<&str> = leaf.segments.iter().map(String::as_str).collect();
        if segs.last() == Some(&"self") {
            segs.pop();
        }
        let hit: Option<(&'static str, String)> = match segs.as_slice() {
            ["std", "*"] => Some(("std::*", "forbidden `std::*` wildcard import".to_owned())),
            ["std", "env", ..] => Some((
                "std::env",
                "forbidden `std::{..., env, ...}` import".to_owned(),
            )),
            ["std", "net", ..] => Some((
                "std::net",
                "forbidden `std::{..., net, ...}` import".to_owned(),
            )),
            ["std", "process", "Command", ..] | ["std", "process", "*"] => Some((
                "std::process::Command",
                "forbidden `std::process::{..., Command, ...}` import".to_owned(),
            )),
            ["std", "process"] => {
                let bound = leaf.alias.as_deref().unwrap_or("process");
                if has_ident_colon_ident(tokens, bound, "Command") {
                    Some((
                        "std::process::Command",
                        format!(
                            "forbidden `std::{{..., process, ...}}` import used for `{bound}::Command`"
                        ),
                    ))
                } else {
                    None
                }
            }
            ["std", "os", "*"] | ["std", "os", "unix", "net", ..] | ["std", "os", "unix", "*"] => {
                Some((
                    "std::os::unix::net",
                    "forbidden `std::os::{..., unix::net, ...}` socket import".to_owned(),
                ))
            }
            ["std", "os", "unix"] => {
                let bound = leaf.alias.as_deref().unwrap_or("unix");
                if has_ident_colon_ident(tokens, bound, "net") {
                    Some((
                        "std::os::unix::net",
                        format!(
                            "forbidden `std::os::{{..., unix, ...}}` import used for `{bound}::net`"
                        ),
                    ))
                } else {
                    None
                }
            }
            ["std", "os"] => {
                let bound = leaf.alias.as_deref().unwrap_or("os");
                if has_ident_colon_pair(tokens, bound, "unix", "net") {
                    Some((
                        "std::os::unix::net",
                        format!(
                            "forbidden `std::{{..., os, ...}}` import used for `{bound}::unix::net`"
                        ),
                    ))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((token_label, detail)) = hit
            && emitted.insert(token_label)
        {
            findings.push(ambient_finding(rel_path, leaf.line, token_label, &detail));
        }
    }
}

fn ambient_finding(rel_path: &str, line: u32, token: &str, detail: &str) -> Finding {
    Finding {
        rule: RULE_CERT_AMBIENT_ACCESS,
        subject: format!("frob-cert:{token}"),
        path: rel_path.to_owned(),
        line: Some(line),
        message: format!(
            "`frob-cert` source `{rel_path}:{line}` uses {detail} (ADR-WS-02: auditor reads only explicit CLI files, opens no sockets, reads no env vars, spawns no processes, and uses no FFI)"
        ),
        repair: format!("remove `{token}` from `{rel_path}` (no allow-list; rewrite the code)"),
    }
}

struct CodeToken {
    text: String,
    line: u32,
}

fn tokenize_code_with_lines(code: &str) -> Vec<CodeToken> {
    let bytes = code.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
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
        if is_ident_start_byte(b) {
            let start = i;
            i += 1;
            while i < len && is_ident_byte(bytes[i]) {
                i += 1;
            }
            out.push(CodeToken {
                text: code[start..i].to_owned(),
                line,
            });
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
        out.push(CodeToken {
            text: (b as char).to_string(),
            line,
        });
        i += 1;
    }
    out
}

fn has_ident_colon_ident(tokens: &[CodeToken], a: &str, b: &str) -> bool {
    tokens
        .windows(3)
        .any(|w| w[0].text == a && w[1].text == "::" && w[2].text == b)
}

fn has_ident_colon_pair(tokens: &[CodeToken], a: &str, b: &str, c: &str) -> bool {
    tokens.windows(5).any(|w| {
        w[0].text == a && w[1].text == "::" && w[2].text == b && w[3].text == "::" && w[4].text == c
    })
}

// ============================================================================
// Rule 5: `cert.source-escape`
// ============================================================================

fn scan_source_escapes(
    repo_root: &Path,
    cert_dir: &Path,
    cert_rel_dir: &str,
    findings: &mut Vec<Finding>,
) {
    // 5a. `build.rs` presence (even if it is a symlink).
    let build_rs = cert_dir.join("build.rs");
    if fs::symlink_metadata(&build_rs).is_ok() {
        findings.push(Finding {
            rule: RULE_CERT_SOURCE_ESCAPE,
            subject: "frob-cert:build.rs".to_owned(),
            path: format!("{cert_rel_dir}/build.rs"),
            line: None,
            message: "`crates/frob-cert/build.rs` is forbidden (ADR-WS-02: auditor must not execute a build script)".to_owned(),
            repair: format!("remove `{cert_rel_dir}/build.rs`"),
        });
    }

    // 5b. Symbolic links anywhere inside `crates/frob-cert/` (excluding `target/`).
    let mut all_rs_files = Vec::new();
    walk_cert_tree_for_symlinks_and_rs(repo_root, cert_dir, cert_dir, &mut all_rs_files, findings);
    all_rs_files.sort();

    // 5c & 5d. `#[path = "..."]` and `include!` / `include_str!` / `include_bytes!`.
    let canonical_cert_dir = fs::canonicalize(cert_dir).ok();
    for rs_file in &all_rs_files {
        let Ok(raw) = fs::read_to_string(rs_file) else {
            continue;
        };
        let rel_file = path_rel_to(repo_root, rs_file);
        let stripped = strip_rust_comments_keep_lines(&raw);
        let parent_dir = rs_file.parent().unwrap_or(cert_dir);

        scan_path_attributes(
            &stripped,
            &rel_file,
            parent_dir,
            cert_dir,
            canonical_cert_dir.as_deref(),
            findings,
        );
        scan_include_macros(
            &stripped,
            &rel_file,
            parent_dir,
            cert_dir,
            canonical_cert_dir.as_deref(),
            findings,
        );
    }
}

fn walk_cert_tree_for_symlinks_and_rs(
    repo_root: &Path,
    cert_dir: &Path,
    dir: &Path,
    rs_out: &mut Vec<PathBuf>,
    findings: &mut Vec<Finding>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|x| x.path())).collect();
    paths.sort();

    for path in paths {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name == "target" || name == ".git" {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            let rel = path_rel_to(repo_root, &path);
            let target_hint = fs::read_link(&path)
                .map(|t| t.display().to_string())
                .unwrap_or_else(|_| "<unreadable>".to_owned());
            findings.push(Finding {
                rule: RULE_CERT_SOURCE_ESCAPE,
                subject: format!("frob-cert:symlink:{rel}"),
                path: rel.clone(),
                line: None,
                message: format!(
                    "symbolic link `{rel}` -> `{target_hint}` inside `{}` violates `cert.source-escape` (ADR-WS-02: auditor directory must be self-contained with no symlinks)",
                    path_rel_to(repo_root, cert_dir)
                ),
                repair: format!("remove symbolic link `{rel}` and keep all auditor files local inside `crates/frob-cert/`"),
            });
            continue;
        }
        if meta.is_dir() {
            walk_cert_tree_for_symlinks_and_rs(repo_root, cert_dir, &path, rs_out, findings);
        } else if meta.is_file() && path.extension().and_then(|e| e.to_str()) == Some("rs") {
            rs_out.push(path);
        }
    }
}

fn scan_path_attributes(
    stripped: &str,
    rel_file: &str,
    parent_dir: &Path,
    cert_dir: &Path,
    canonical_cert_dir: Option<&Path>,
    findings: &mut Vec<Finding>,
) {
    let bytes = stripped.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut line: u32 = 1;
    let mut in_str = false;
    let mut raw_hashes: Option<usize> = None;

    while i < len {
        let b = bytes[i];
        if b == b'\n' {
            line = line.saturating_add(1);
        }
        if let Some(hashes) = raw_hashes {
            if b == b'"' && has_n_hashes(bytes, i + 1, hashes) {
                raw_hashes = None;
                i += 1 + hashes;
                continue;
            }
            i += 1;
            continue;
        }
        if in_str {
            if b == b'\\' {
                if i + 1 < len && bytes[i + 1] == b'\n' {
                    line = line.saturating_add(1);
                }
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if let Some((hashes, quote_idx)) = match_raw_string_with_prefix(bytes, i) {
            raw_hashes = Some(hashes);
            i = quote_idx + 1;
            continue;
        }
        if b == b'\''
            && let Some(end_idx) = match_char_literal_end_bytes(bytes, i)
        {
            i = end_idx;
            continue;
        }
        if b == b'"' {
            in_str = true;
            i += 1;
            continue;
        }

        if b == b'#' {
            let mut j = i + 1;
            if j < len && bytes[j] == b'!' {
                j += 1;
            }
            j = skip_ascii_ws(bytes, j);
            if j < len
                && bytes[j] == b'['
                && let Some(close_idx) = find_matching_delim(bytes, j, b'[', b']')
            {
                let attr_line = line;
                let attr_inner = &stripped[j + 1..close_idx];
                scan_attr_for_path(
                    attr_inner,
                    attr_line,
                    rel_file,
                    parent_dir,
                    cert_dir,
                    canonical_cert_dir,
                    findings,
                );
            }
        }
        i += 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_attr_for_path(
    attr_src: &str,
    attr_line: u32,
    rel_file: &str,
    parent_dir: &Path,
    cert_dir: &Path,
    canonical_cert_dir: Option<&Path>,
    findings: &mut Vec<Finding>,
) {
    let trimmed = attr_src.trim();
    let bytes = trimmed.as_bytes();
    let len = bytes.len();
    if len == 0 {
        return;
    }

    if len >= 4 && &bytes[..4] == b"path" && (len == 4 || !is_ident_byte(bytes[4])) {
        let mut j = skip_ascii_ws(bytes, 4);
        if j < len && bytes[j] == b'=' {
            j = skip_ascii_ws(bytes, j + 1);
            if let Some((arg_val, end_idx)) = parse_rust_string_literal(trimmed, j)
                && trimmed[end_idx..].trim().is_empty()
            {
                if path_escapes_cert_dir(parent_dir, cert_dir, canonical_cert_dir, &arg_val) {
                    findings.push(Finding {
                        rule: RULE_CERT_SOURCE_ESCAPE,
                        subject: format!("frob-cert:#[path = \"{arg_val}\"]"),
                        path: rel_file.to_owned(),
                        line: Some(attr_line),
                        message: format!(
                            "`#[path = \"{arg_val}\"]` in `{rel_file}:{attr_line}` resolves outside `crates/frob-cert/` (ADR-WS-02)"
                        ),
                        repair: format!(
                            "remove `#[path = \"{arg_val}\"]` from `{rel_file}` so `frob-cert` compiles only files inside `crates/frob-cert/`"
                        ),
                    });
                }
            } else {
                let expr = trimmed[j..].trim();
                findings.push(Finding {
                    rule: RULE_CERT_SOURCE_ESCAPE,
                    subject: "frob-cert:#[path = dynamic]".to_owned(),
                    path: rel_file.to_owned(),
                    line: Some(attr_line),
                    message: format!(
                        "`#[path = {expr}]` in `{rel_file}:{attr_line}` uses a non-literal path expression that cannot be proved confined to `crates/frob-cert/` (ADR-WS-02)"
                    ),
                    repair: format!(
                        "replace `#[path = ...]` in `{rel_file}` with a literal path inside `crates/frob-cert/` or remove it"
                    ),
                });
            }
        }
        return;
    }

    if len >= 8 && &bytes[..8] == b"cfg_attr" && (len == 8 || !is_ident_byte(bytes[8])) {
        let j = skip_ascii_ws(bytes, 8);
        if j < len
            && bytes[j] == b'('
            && let Some(close_idx) = find_matching_delim(bytes, j, b'(', b')')
        {
            let inner = &trimmed[j + 1..close_idx];
            for attr_item in split_rust_attr_items(inner).into_iter().skip(1) {
                scan_attr_for_path(
                    attr_item,
                    attr_line,
                    rel_file,
                    parent_dir,
                    cert_dir,
                    canonical_cert_dir,
                    findings,
                );
            }
        }
    }
}

fn split_rust_attr_items(src: &str) -> Vec<&str> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut depth_paren = 0usize;
    let mut depth_bracket = 0usize;
    let mut depth_brace = 0usize;
    let mut in_str = false;
    let mut raw_hashes: Option<usize> = None;

    while i < len {
        let b = bytes[i];
        if let Some(hashes) = raw_hashes {
            if b == b'"' && has_n_hashes(bytes, i + 1, hashes) {
                raw_hashes = None;
                i += 1 + hashes;
                continue;
            }
            i += 1;
            continue;
        }
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if let Some((hashes, quote_idx)) = match_raw_string_with_prefix(bytes, i) {
            raw_hashes = Some(hashes);
            i = quote_idx + 1;
            continue;
        }
        if b == b'\''
            && let Some(end_idx) = match_char_literal_end_bytes(bytes, i)
        {
            i = end_idx;
            continue;
        }
        if b == b'"' {
            in_str = true;
            i += 1;
            continue;
        }
        match b {
            b'(' => depth_paren += 1,
            b')' => depth_paren = depth_paren.saturating_sub(1),
            b'[' => depth_bracket += 1,
            b']' => depth_bracket = depth_bracket.saturating_sub(1),
            b'{' => depth_brace += 1,
            b'}' => depth_brace = depth_brace.saturating_sub(1),
            b',' if depth_paren == 0 && depth_bracket == 0 && depth_brace == 0 => {
                parts.push(&src[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if start <= len {
        parts.push(&src[start..]);
    }
    parts
}

fn scan_include_macros(
    stripped: &str,
    rel_file: &str,
    parent_dir: &Path,
    cert_dir: &Path,
    canonical_cert_dir: Option<&Path>,
    findings: &mut Vec<Finding>,
) {
    let bytes = stripped.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut line: u32 = 1;
    let mut in_str = false;
    let mut raw_hashes: Option<usize> = None;

    while i < len {
        let b = bytes[i];
        if b == b'\n' {
            line = line.saturating_add(1);
        }
        if let Some(hashes) = raw_hashes {
            if b == b'"' && has_n_hashes(bytes, i + 1, hashes) {
                raw_hashes = None;
                i += 1 + hashes;
                continue;
            }
            i += 1;
            continue;
        }
        if in_str {
            if b == b'\\' {
                if i + 1 < len && bytes[i + 1] == b'\n' {
                    line = line.saturating_add(1);
                }
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if let Some((hashes, quote_idx)) = match_raw_string_with_prefix(bytes, i) {
            raw_hashes = Some(hashes);
            i = quote_idx + 1;
            continue;
        }
        if b == b'\''
            && let Some(end_idx) = match_char_literal_end_bytes(bytes, i)
        {
            i = end_idx;
            continue;
        }
        if b == b'"' {
            in_str = true;
            i += 1;
            continue;
        }

        if b == b'i' && (i == 0 || !is_ident_byte(bytes[i - 1])) {
            let matched = ["include_bytes", "include_str", "include"]
                .iter()
                .copied()
                .find(|name| {
                    let nlen = name.len();
                    i + nlen <= len
                        && &bytes[i..i + nlen] == name.as_bytes()
                        && (i + nlen == len || !is_ident_byte(bytes[i + nlen]))
                });

            if let Some(macro_name) = matched {
                let macro_line = line;
                let mut j = skip_ascii_ws(bytes, i + macro_name.len());
                if j < len && bytes[j] == b'!' {
                    j = skip_ascii_ws(bytes, j + 1);
                    if j < len && matches!(bytes[j], b'(' | b'[' | b'{') {
                        let open = bytes[j];
                        let close = match open {
                            b'(' => b')',
                            b'[' => b']',
                            _ => b'}',
                        };
                        if let Some(close_idx) = find_matching_delim(bytes, j, open, close) {
                            let inner = stripped[j + 1..close_idx].trim();
                            check_include_macro_arg(
                                macro_name,
                                inner,
                                macro_line,
                                rel_file,
                                parent_dir,
                                cert_dir,
                                canonical_cert_dir,
                                findings,
                            );
                        }
                    }
                }
                i += macro_name.len();
                continue;
            }
        }
        i += 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn check_include_macro_arg(
    macro_name: &str,
    inner: &str,
    macro_line: u32,
    rel_file: &str,
    parent_dir: &Path,
    cert_dir: &Path,
    canonical_cert_dir: Option<&Path>,
    findings: &mut Vec<Finding>,
) {
    if let Some((arg_val, end_idx)) = parse_rust_string_literal(inner, 0)
        && matches!(inner[end_idx..].trim(), "" | ",")
    {
        if path_escapes_cert_dir(parent_dir, cert_dir, canonical_cert_dir, &arg_val) {
            findings.push(Finding {
                rule: RULE_CERT_SOURCE_ESCAPE,
                subject: format!("frob-cert:{macro_name}!(\"{arg_val}\")"),
                path: rel_file.to_owned(),
                line: Some(macro_line),
                message: format!(
                    "`{macro_name}!(\"{arg_val}\")` in `{rel_file}:{macro_line}` resolves outside `crates/frob-cert/` (ADR-WS-02)"
                ),
                repair: format!(
                    "remove `{macro_name}!(\"{arg_val}\")` from `{rel_file}` so `frob-cert` includes only files inside `crates/frob-cert/`"
                ),
            });
        }
        return;
    }

    // Fail closed on any non-literal path expression (e.g. `concat!("/etc", "/passwd")`,
    // `concat!(".", ".", "/...")`, `env!(...)`, or helper macros) that cannot be statically
    // proved confined to `crates/frob-cert/`.
    findings.push(Finding {
        rule: RULE_CERT_SOURCE_ESCAPE,
        subject: format!("frob-cert:{macro_name}!(dynamic)"),
        path: rel_file.to_owned(),
        line: Some(macro_line),
        message: format!(
            "`{macro_name}!({inner})` in `{rel_file}:{macro_line}` uses a non-literal or parent-traversing path expression that cannot be proved confined to `crates/frob-cert/`"
        ),
        repair: format!(
            "replace `{macro_name}!` in `{rel_file}` with a literal path inside `crates/frob-cert/` or remove it"
        ),
    });
}

fn path_escapes_cert_dir(
    parent_dir: &Path,
    cert_dir: &Path,
    canonical_cert_dir: Option<&Path>,
    arg: &str,
) -> bool {
    let arg_path = Path::new(arg);
    if arg_path.is_absolute() {
        return true;
    }
    let norm_cert = lexical_normalize(cert_dir);
    let norm_target = lexical_normalize(&parent_dir.join(arg_path));
    if !norm_target.starts_with(&norm_cert) {
        return true;
    }
    if let (Some(canon_cert), Ok(canon_target)) =
        (canonical_cert_dir, fs::canonicalize(&norm_target))
        && !canon_target.starts_with(canon_cert)
    {
        return true;
    }
    false
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut stack: Vec<Component<'_>> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(stack.last(), Some(Component::Normal(_))) {
                    stack.pop();
                } else {
                    stack.push(comp);
                }
            }
            other => stack.push(other),
        }
    }
    let mut out = PathBuf::new();
    for comp in stack {
        out.push(comp.as_os_str());
    }
    out
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_rust_string_literal(src: &str, start: usize) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    if start >= bytes.len() {
        return None;
    }
    if bytes[start] == b'"' {
        let mut out = String::new();
        let mut i = start + 1;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'\\' {
                if i + 1 >= bytes.len() {
                    return None;
                }
                match bytes[i + 1] {
                    b'"' => {
                        out.push('"');
                        i += 2;
                    }
                    b'\'' => {
                        out.push('\'');
                        i += 2;
                    }
                    b'\\' => {
                        out.push('\\');
                        i += 2;
                    }
                    b'n' => {
                        out.push('\n');
                        i += 2;
                    }
                    b'r' => {
                        out.push('\r');
                        i += 2;
                    }
                    b't' => {
                        out.push('\t');
                        i += 2;
                    }
                    b'0' => {
                        out.push('\0');
                        i += 2;
                    }
                    b'\n' | b'\r' => {
                        // Rust string line continuation: skip newline and following ASCII whitespace.
                        i += 1;
                        if i < bytes.len() && bytes[i] == b'\r' {
                            i += 1;
                        }
                        if i < bytes.len() && bytes[i] == b'\n' {
                            i += 1;
                        } else {
                            return None;
                        }
                        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
                            i += 1;
                        }
                    }
                    b'x' => {
                        if i + 3 >= bytes.len() {
                            return None;
                        }
                        let hi = hex_nibble(bytes[i + 2])?;
                        let lo = hex_nibble(bytes[i + 3])?;
                        let val = (hi << 4) | lo;
                        if val > 0x7f {
                            return None;
                        }
                        out.push(val as char);
                        i += 4;
                    }
                    b'u' => {
                        if i + 2 >= bytes.len() || bytes[i + 2] != b'{' {
                            return None;
                        }
                        let mut j = i + 3;
                        let mut val: u32 = 0;
                        let mut digits = 0usize;
                        while j < bytes.len() && bytes[j] != b'}' {
                            if bytes[j] == b'_' {
                                j += 1;
                                continue;
                            }
                            let nib = hex_nibble(bytes[j])?;
                            digits += 1;
                            if digits > 6 {
                                return None;
                            }
                            val = (val << 4) | u32::from(nib);
                            j += 1;
                        }
                        if digits == 0 || j >= bytes.len() || bytes[j] != b'}' {
                            return None;
                        }
                        out.push(char::from_u32(val)?);
                        i = j + 1;
                    }
                    _ => return None,
                }
                continue;
            }
            if b == b'"' {
                return Some((out, i + 1));
            }
            let ch = src[i..].chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
        }
        return None;
    }
    if bytes[start] == b'r'
        && let Some((hashes, quote_idx)) = match_raw_string_start(bytes, start)
    {
        let content_start = quote_idx + 1;
        let mut i = content_start;
        while i < bytes.len() {
            if bytes[i] == b'"' && has_n_hashes(bytes, i + 1, hashes) {
                return Some((src[content_start..i].to_owned(), i + 1 + hashes));
            }
            i += 1;
        }
    }
    None
}

fn find_matching_delim(bytes: &[u8], open_idx: usize, open: u8, close: u8) -> Option<usize> {
    let mut depth: usize = 0;
    let mut i = open_idx;
    let mut in_str = false;
    let mut raw_hashes: Option<usize> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(hashes) = raw_hashes {
            if b == b'"' && has_n_hashes(bytes, i + 1, hashes) {
                raw_hashes = None;
                i += 1 + hashes;
                continue;
            }
            i += 1;
            continue;
        }
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if let Some((hashes, quote_idx)) = match_raw_string_with_prefix(bytes, i) {
            raw_hashes = Some(hashes);
            i = quote_idx + 1;
            continue;
        }
        if b == b'\''
            && let Some(end_idx) = match_char_literal_end_bytes(bytes, i)
        {
            i = end_idx;
            continue;
        }
        if b == b'"' {
            in_str = true;
            i += 1;
            continue;
        }
        if b == open {
            depth += 1;
        } else if b == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

// ============================================================================
// Rule 6: `cert.shared-source` (linear rolling-hash scan, RISK-36)
// ============================================================================

struct CertNormFile {
    rel_path: String,
    lines: Vec<String>,
    orig_lines: Vec<u32>,
}

struct LineBloom {
    bits: Vec<u64>,
}

impl LineBloom {
    const WORDS: usize = 4096; // 262,144 bits (32 KiB — fits in L1 cache)
    const MASK: usize = Self::WORDS * 64 - 1;

    fn new() -> Self {
        Self {
            bits: vec![0u64; Self::WORDS],
        }
    }

    fn insert(&mut self, h: u64) {
        let idx1 = (h as usize) & Self::MASK;
        let idx2 = ((h >> 24) as usize) & Self::MASK;
        self.bits[idx1 >> 6] |= 1u64 << (idx1 & 63);
        self.bits[idx2 >> 6] |= 1u64 << (idx2 & 63);
    }

    #[inline]
    fn might_contain(&self, h: u64) -> bool {
        let idx1 = (h as usize) & Self::MASK;
        let idx2 = ((h >> 24) as usize) & Self::MASK;
        (self.bits[idx1 >> 6] & (1u64 << (idx1 & 63))) != 0
            && (self.bits[idx2 >> 6] & (1u64 << (idx2 & 63))) != 0
    }
}

struct SharedSourceIndex {
    cert_files: Vec<CertNormFile>,
    cert_line_bloom: LineBloom,
    cert_line_hashes: HashSet<u64>,
    cert_first_line_hashes: HashSet<u64>,
    cert_file_lengths: HashSet<usize>,
    cert_prefix_len: usize,
    cert_prefix_tuples: HashSet<Vec<u64>>,
    min_candidate_bytes: usize,
    min_run39_bytes: Option<usize>,
    cert_has_slash_slash_line: bool,
    whole_index: HashMap<u64, Vec<usize>>,
    window_index: HashMap<u64, Vec<(usize, usize)>>,
    base_pow: u64,
}

impl SharedSourceIndex {
    #[inline]
    fn has_cert_line(&self, h: u64) -> bool {
        self.cert_line_bloom.might_contain(h) && self.cert_line_hashes.contains(&h)
    }
}

fn build_shared_source_index(
    repo_root: &Path,
    cert_src_files: &[PathBuf],
) -> Option<SharedSourceIndex> {
    let mut cert_files: Vec<CertNormFile> = Vec::with_capacity(cert_src_files.len());
    let mut cert_line_bloom = LineBloom::new();
    let mut cert_line_hashes: HashSet<u64> = HashSet::new();
    let mut cert_first_line_hashes: HashSet<u64> = HashSet::new();
    let mut cert_file_lengths: HashSet<usize> = HashSet::new();
    let mut all_file_hashes: Vec<Vec<u64>> = Vec::with_capacity(cert_src_files.len());
    let mut min_candidate_bytes: usize = usize::MAX;
    let mut min_run39_bytes: Option<usize> = None;
    let mut cert_has_slash_slash_line = false;
    let mut whole_index: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut window_index: HashMap<u64, Vec<(usize, usize)>> = HashMap::new();

    let base_pow = rolling_base_pow(CERT_SHARED_RUN_THRESHOLD);

    for path in cert_src_files {
        let Ok(raw) = fs::read_to_string(path) else {
            continue;
        };
        let (lines, orig_lines, hashes) = normalize_rust_source_lines(&raw);
        if lines.is_empty() {
            continue;
        }
        let stripped_bytes: usize =
            lines.iter().map(String::len).sum::<usize>() + lines.len().saturating_sub(1);
        min_candidate_bytes = min_candidate_bytes.min(stripped_bytes);
        if lines.iter().any(|l| l.starts_with("//")) {
            cert_has_slash_slash_line = true;
        }

        let whole_hash = hash_line_sequence(&hashes);
        let file_idx = cert_files.len();
        cert_first_line_hashes.insert(hashes[0]);
        cert_file_lengths.insert(hashes.len());
        for &h in &hashes {
            cert_line_bloom.insert(h);
            cert_line_hashes.insert(h);
        }
        whole_index.entry(whole_hash).or_default().push(file_idx);

        if hashes.len() >= CERT_SHARED_RUN_THRESHOLD {
            // Compute exact minimum byte span of the first (W - 1) lines + their (W - 1) newlines
            // (pigeonhole byte stride S), and the minimum full W-line run byte span so a candidate
            // shorter than the whole cert file can still trigger a W-line match.
            let span_lines = CERT_SHARED_RUN_THRESHOLD - 1;
            let mut win_bytes: usize = lines[..span_lines].iter().map(|l| l.len() + 1).sum();
            min_run39_bytes = Some(min_run39_bytes.map_or(win_bytes, |cur| cur.min(win_bytes)));
            min_candidate_bytes = min_candidate_bytes.min(win_bytes + lines[span_lines].len());
            for start in 1..=(lines.len() - CERT_SHARED_RUN_THRESHOLD) {
                win_bytes = win_bytes + (lines[start + span_lines - 1].len() + 1)
                    - (lines[start - 1].len() + 1);
                min_run39_bytes = Some(min_run39_bytes.map_or(win_bytes, |cur| cur.min(win_bytes)));
                min_candidate_bytes =
                    min_candidate_bytes.min(win_bytes + lines[start + span_lines].len());
            }

            let mut rh = initial_rolling_hash(&hashes[..CERT_SHARED_RUN_THRESHOLD]);
            window_index.entry(rh).or_default().push((file_idx, 0));
            for start in 1..=(hashes.len() - CERT_SHARED_RUN_THRESHOLD) {
                rh = advance_rolling_hash(
                    rh,
                    hashes[start - 1],
                    hashes[start + CERT_SHARED_RUN_THRESHOLD - 1],
                    base_pow,
                );
                window_index.entry(rh).or_default().push((file_idx, start));
            }
        }

        all_file_hashes.push(hashes);
        cert_files.push(CertNormFile {
            rel_path: path_rel_to(repo_root, path),
            lines,
            orig_lines,
        });
    }

    if cert_files.is_empty() {
        return None;
    }

    let cert_prefix_len = cert_files
        .iter()
        .map(|cf| cf.lines.len())
        .min()
        .unwrap_or(1)
        .min(4);
    let mut cert_prefix_tuples: HashSet<Vec<u64>> = HashSet::with_capacity(all_file_hashes.len());
    for fh in &all_file_hashes {
        cert_prefix_tuples.insert(fh[..cert_prefix_len].to_vec());
    }

    Some(SharedSourceIndex {
        cert_files,
        cert_line_bloom,
        cert_line_hashes,
        cert_first_line_hashes,
        cert_file_lengths,
        cert_prefix_len,
        cert_prefix_tuples,
        min_candidate_bytes,
        min_run39_bytes,
        cert_has_slash_slash_line,
        whole_index,
        window_index,
        base_pow,
    })
}

fn scan_shared_source(
    repo_root: &Path,
    cert_dir: &Path,
    cert_src_files: &[PathBuf],
    stack_lock: &StackLock,
    findings: &mut Vec<Finding>,
) -> usize {
    let Some(index) = build_shared_source_index(repo_root, cert_src_files) else {
        return 0;
    };

    let (roots, candidates) = collect_shared_source_candidates(repo_root, cert_dir, stack_lock);

    let worker_count = std::thread::available_parallelism()
        .map_or(1, |n| n.get().min(8))
        .min(candidates.len().max(1));

    let mut local_findings = if worker_count <= 1 || candidates.len() < 64 {
        scan_candidate_batch(&candidates, &roots, &index)
    } else {
        // Dynamic work-stealing over small batches so giant files (e.g. 15 MB) never strand a
        // single worker behind an unbalanced static partition.
        let cursor = std::sync::atomic::AtomicUsize::new(0);
        let mut collected = Vec::new();
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(worker_count);
            for _ in 0..worker_count {
                let idx_ref = &index;
                let roots_ref = &roots;
                let cands_ref = &candidates;
                let cursor_ref = &cursor;
                handles.push(scope.spawn(move || {
                    scan_candidates_work_stealing(cands_ref, roots_ref, idx_ref, cursor_ref)
                }));
            }
            for h in handles {
                if let Ok(mut part) = h.join() {
                    collected.append(&mut part);
                }
            }
        });
        collected
    };

    local_findings.sort();
    local_findings.dedup();
    let shared_count = local_findings.len();
    findings.extend(local_findings);
    shared_count
}

struct CandidateRoot {
    base_dir: PathBuf,
    label_prefix: Option<String>,
}

impl CandidateRoot {
    fn format_label(&self, path: &Path) -> String {
        let rel = path
            .strip_prefix(&self.base_dir)
            .map(normalize_rel_path)
            .unwrap_or_else(|_| path.display().to_string());
        match &self.label_prefix {
            Some(pref) => format!("{pref}/{rel}"),
            None => rel,
        }
    }
}

struct CandidateEntry {
    root_idx: usize,
    path: PathBuf,
}

fn scan_candidates_work_stealing(
    candidates: &[CandidateEntry],
    roots: &[CandidateRoot],
    index: &SharedSourceIndex,
    cursor: &std::sync::atomic::AtomicUsize,
) -> Vec<Finding> {
    const BATCH: usize = 16;
    let mut out = Vec::new();
    let mut line_buf: Vec<u8> = Vec::with_capacity(256);
    let mut cand_hashes: Vec<(u64, u32)> = Vec::with_capacity(512);

    loop {
        let start = cursor.fetch_add(BATCH, std::sync::atomic::Ordering::Relaxed);
        if start >= candidates.len() {
            break;
        }
        let end = (start + BATCH).min(candidates.len());
        for cand in &candidates[start..end] {
            scan_one_candidate(
                cand,
                roots,
                index,
                &mut line_buf,
                &mut cand_hashes,
                &mut out,
            );
        }
    }

    out
}

fn scan_candidate_batch(
    candidates: &[CandidateEntry],
    roots: &[CandidateRoot],
    index: &SharedSourceIndex,
) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut line_buf: Vec<u8> = Vec::with_capacity(256);
    let mut cand_hashes: Vec<(u64, u32)> = Vec::with_capacity(512);

    for cand in candidates {
        scan_one_candidate(
            cand,
            roots,
            index,
            &mut line_buf,
            &mut cand_hashes,
            &mut out,
        );
    }

    out
}

fn scan_one_candidate(
    cand: &CandidateEntry,
    roots: &[CandidateRoot],
    index: &SharedSourceIndex,
    line_buf: &mut Vec<u8>,
    cand_hashes: &mut Vec<(u64, u32)>,
    out: &mut Vec<Finding>,
) {
    let Ok(raw_bytes) = fs::read(&cand.path) else {
        return;
    };
    let label_for = || roots[cand.root_idx].format_label(&cand.path);

    // Fast path: UTF-8 file using SIMD byte-stride pigeonhole prefilter + line-level
    // block-comment & multiline-string extraction + exact Stride-40 verification.
    if let Ok(raw_str) = std::str::from_utf8(&raw_bytes) {
        if raw_str.len() < index.min_candidate_bytes {
            return;
        }
        if !index.cert_has_slash_slash_line
            && !raw_str.contains("/*")
            && !byte_stride_might_match(raw_str, index)
        {
            return;
        }
        let mut simple_lines: Vec<(&str, u32)> =
            Vec::with_capacity((raw_bytes.len() / 32).min(4096));
        if extract_simple_code_lines(raw_str, &mut simple_lines) {
            scan_simple_candidate_lines(&simple_lines, label_for, index, out);
            return;
        }
    }

    // Exact fallback only for files with inline `/* ... */` mixed with code or edge-case escapes.
    cand_hashes.clear();
    stream_normalized_line_hashes(&raw_bytes, line_buf, cand_hashes);
    if cand_hashes.is_empty() {
        return;
    }
    scan_hashed_candidate(&raw_bytes, cand_hashes, label_for, index, out);
}

/// Exact zero-false-negative prefilter for UTF-8 files without `/*` block comments.
///
/// 1. Checks whether the first `cert_prefix_len` (<= 4) non-empty, non-`//` lines can match any
///    cert file's normalized prefix (guarding whole-file identity).
/// 2. Jumps across the file in byte strides of `S = min_run39_bytes` (the minimum raw byte span
///    of the first 39 lines + 39 newlines of any 40-line window in `crates/frob-cert/src`) using
///    `str::find('\n')` / `str::rfind('\n')` (SIMD `memchr` in precompiled `libcore`). Any
///    40-line copy starting at or after `barrier` must cover `barrier + S`, so the first code line
///    ending at or after `barrier + S` is guaranteed to lie inside the copy when one exists.
fn byte_stride_might_match(raw: &str, index: &SharedSourceIndex) -> bool {
    let n = raw.len();

    // Part 1: whole-file prefix check (first K <= 4 code lines).
    let k = index.cert_prefix_len;
    let mut prefix_opts: Vec<[Option<u64>; 2]> = Vec::with_capacity(k);
    let mut cur = 0usize;
    let mut all_prefix_lines_known = true;
    while cur < n && prefix_opts.len() < k {
        let le = raw[cur..].find('\n').map_or(n, |off| cur + off);
        let trimmed = raw[cur..le].trim();
        cur = if le < n { le + 1 } else { n };
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        match line_candidate_hashes(trimmed) {
            LineHashOpts::ConservativeHit => return true,
            LineHashOpts::Hashes(opts) => {
                let any_known = opts.into_iter().flatten().any(|h| index.has_cert_line(h));
                if !any_known {
                    all_prefix_lines_known = false;
                    break;
                }
                prefix_opts.push(opts);
            }
        }
    }

    if prefix_opts.len() < k && all_prefix_lines_known {
        // Fewer than K (<= 4) code lines in the entire file: neither whole-file nor 40-line run
        // can match.
        return false;
    }

    if all_prefix_lines_known && prefix_opts.len() == k {
        let mut cur_tuple = Vec::with_capacity(k);
        if prefix_matches_any(&prefix_opts, 0, &mut cur_tuple, &index.cert_prefix_tuples) {
            return true;
        }
    }

    // Part 2: 40-line run byte-stride pigeonhole scan.
    let Some(stride) = index.min_run39_bytes else {
        return false;
    };
    if n < stride {
        return false;
    }

    let mut barrier: usize = 0;
    while barrier + stride < n {
        let mut pos = barrier + stride;
        // Back up at most 3 bytes to a UTF-8 char boundary on the same physical line (`\n` is 1 byte).
        while pos > 0 && !raw.is_char_boundary(pos) {
            pos -= 1;
        }
        let mut ls = raw[..pos].rfind('\n').map_or(0, |idx| idx + 1);
        let mut le = raw[pos..].find('\n').map_or(n, |off| pos + off);

        // Advance to the first non-empty, non-`//` line ending at or after `pos`.
        loop {
            let trimmed = raw[ls..le].trim();
            if !trimmed.is_empty() && !trimmed.starts_with("//") {
                break;
            }
            if le >= n {
                return false;
            }
            ls = le + 1;
            le = raw[ls..].find('\n').map_or(n, |off| ls + off);
        }

        if !line_might_be_in_cert(&raw[ls..le], index) {
            barrier = if le < n { le + 1 } else { n };
            continue;
        }

        // Local expansion around the hit line `[ls, le)` up to 40 contiguous cert-known lines.
        let mut cnt: usize = 1;

        let mut bcur = ls;
        while bcur > barrier && cnt < CERT_SHARED_RUN_THRESHOLD {
            let pe = bcur - 1; // index of the `\n` ending the previous line
            let ps = raw[..pe].rfind('\n').map_or(0, |idx| idx + 1);
            bcur = ps;
            let trimmed = raw[ps..pe].trim();
            if trimmed.is_empty() || trimmed.starts_with("//") {
                continue;
            }
            if line_might_be_in_cert(trimmed, index) {
                cnt += 1;
            } else {
                break;
            }
        }

        let mut fcur = if le < n { le + 1 } else { n };
        let mut hit_forward_miss = false;
        while fcur < n && cnt < CERT_SHARED_RUN_THRESHOLD {
            let ne = raw[fcur..].find('\n').map_or(n, |off| fcur + off);
            let next_fcur = if ne < n { ne + 1 } else { n };
            let trimmed = raw[fcur..ne].trim();
            fcur = next_fcur;
            if trimmed.is_empty() || trimmed.starts_with("//") {
                continue;
            }
            if line_might_be_in_cert(trimmed, index) {
                cnt += 1;
            } else {
                barrier = next_fcur;
                hit_forward_miss = true;
                break;
            }
        }

        if cnt >= CERT_SHARED_RUN_THRESHOLD {
            return true;
        }
        if !hit_forward_miss {
            return false;
        }
    }

    false
}

enum LineHashOpts {
    Hashes([Option<u64>; 2]),
    ConservativeHit,
}

fn line_candidate_hashes(trimmed: &str) -> LineHashOpts {
    let h_raw = fnv1a_64(trimmed.as_bytes());
    if !trimmed.contains("//") {
        return LineHashOpts::Hashes([Some(h_raw), None]);
    }
    if !trimmed.contains('"') {
        let stripped_h = trimmed.split_once("//").and_then(|(head, _)| {
            let s = head.trim_end();
            (!s.is_empty()).then(|| fnv1a_64(s.as_bytes()))
        });
        return LineHashOpts::Hashes([Some(h_raw), stripped_h]);
    }
    match scan_code_line_with_strings(trimmed) {
        LineScanOutcome::Closed(head) => {
            let s = head.trim_end();
            let stripped_h = (!s.is_empty()).then(|| fnv1a_64(s.as_bytes()));
            LineHashOpts::Hashes([Some(h_raw), stripped_h])
        }
        LineScanOutcome::OpenedRaw(_)
        | LineScanOutcome::OpenedNormal
        | LineScanOutcome::Fallback => LineHashOpts::ConservativeHit,
    }
}

fn line_might_be_in_cert(line: &str, index: &SharedSourceIndex) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    if index.has_cert_line(fnv1a_64(trimmed.as_bytes())) {
        return true;
    }
    if !trimmed.contains("//") {
        return false;
    }
    if !trimmed.contains('"') {
        if let Some((head, _)) = trimmed.split_once("//") {
            let s = head.trim_end();
            return !s.is_empty() && index.has_cert_line(fnv1a_64(s.as_bytes()));
        }
        return false;
    }
    match scan_code_line_with_strings(trimmed) {
        LineScanOutcome::Closed(head) => {
            let s = head.trim_end();
            !s.is_empty() && index.has_cert_line(fnv1a_64(s.as_bytes()))
        }
        LineScanOutcome::OpenedRaw(_)
        | LineScanOutcome::OpenedNormal
        | LineScanOutcome::Fallback => true,
    }
}

fn prefix_matches_any(
    opts: &[[Option<u64>; 2]],
    idx: usize,
    cur: &mut Vec<u64>,
    table: &HashSet<Vec<u64>>,
) -> bool {
    if idx == opts.len() {
        return table.contains(cur);
    }
    for h in opts[idx].into_iter().flatten() {
        cur.push(h);
        if prefix_matches_any(opts, idx + 1, cur, table) {
            return true;
        }
        cur.pop();
    }
    false
}

#[derive(Clone, Copy)]
enum LineLexState {
    Code,
    BlockComment(usize),
    RawStr(usize),
    NormalStr,
}

enum LineScanOutcome<'a> {
    Closed(&'a str),
    OpenedRaw(usize),
    OpenedNormal,
    Fallback,
}

/// Extract trimmed non-empty code lines using precompiled stdlib scans. Handles pure
/// single-line and multi-line `/* ... */` block-comment lines (including nested `/* /* */ */`)
/// and multiline normal/raw string literals (`"..."`, `r#"..."#`), falling back (`false`) only
/// when an inline `/* ... */` shares a line with code or a complex escape/re-open occurs.
fn extract_simple_code_lines<'a>(raw: &'a str, out: &mut Vec<(&'a str, u32)>) -> bool {
    out.clear();
    let has_block_comments = raw.contains("/*");
    let mut state = LineLexState::Code;

    for (idx, line) in raw.lines().enumerate() {
        let line_no = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        match state {
            LineLexState::BlockComment(depth) => {
                if !line.contains("*/") && !line.contains("/*") {
                    continue;
                }
                match advance_pure_block_comment_line(line, depth) {
                    Some(0) => state = LineLexState::Code,
                    Some(new_depth) => state = LineLexState::BlockComment(new_depth),
                    None => return false,
                }
            }
            LineLexState::RawStr(hashes) => {
                if !line.contains('"') {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        out.push((trimmed, line_no));
                    }
                    continue;
                }
                let bytes = line.as_bytes();
                let mut i = 0;
                let mut closed_at = None;
                while i < bytes.len() {
                    if bytes[i] == b'"' && has_n_hashes(bytes, i + 1, hashes) {
                        closed_at = Some(i + 1 + hashes);
                        break;
                    }
                    i += 1;
                }
                let Some(after_close) = closed_at else {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        out.push((trimmed, line_no));
                    }
                    continue;
                };
                let rest = &line[after_close..];
                if rest.contains('"') || rest.contains('\'') || rest.contains("/*") {
                    return false;
                }
                let end = after_close + rest.find("//").unwrap_or(rest.len());
                let code = line[..end].trim();
                if !code.is_empty() {
                    out.push((code, line_no));
                }
                state = LineLexState::Code;
            }
            LineLexState::NormalStr => {
                if line.ends_with('\\') {
                    return false;
                }
                if !line.contains('"') {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        out.push((trimmed, line_no));
                    }
                    continue;
                }
                let bytes = line.as_bytes();
                let mut i = 0;
                let mut closed_at = None;
                while i < bytes.len() {
                    let b = bytes[i];
                    if b == b'\\' {
                        i += 2;
                        continue;
                    }
                    if b == b'"' {
                        closed_at = Some(i + 1);
                        break;
                    }
                    i += 1;
                }
                let Some(after_close) = closed_at else {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        out.push((trimmed, line_no));
                    }
                    continue;
                };
                let rest = &line[after_close..];
                if rest.contains('"') || rest.contains('\'') || rest.contains("/*") {
                    return false;
                }
                let end = after_close + rest.find("//").unwrap_or(rest.len());
                let code = line[..end].trim();
                if !code.is_empty() {
                    out.push((code, line_no));
                }
                state = LineLexState::Code;
            }
            LineLexState::Code => {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with("//") {
                    continue;
                }

                if has_block_comments && trimmed.contains("/*") {
                    if trimmed.starts_with("/*")
                        && let Some(new_depth) = advance_pure_block_comment_line(trimmed, 0)
                    {
                        state = if new_depth == 0 {
                            LineLexState::Code
                        } else {
                            LineLexState::BlockComment(new_depth)
                        };
                        continue;
                    }
                    return false;
                }

                let has_slash = trimmed.contains('/');
                let has_quote = trimmed.contains('"');

                let code = if !has_slash && !has_quote {
                    trimmed
                } else if !has_quote {
                    match trimmed.split_once("//") {
                        Some((head, _)) => head.trim_end(),
                        None => trimmed,
                    }
                } else if !has_slash
                    && !trimmed.contains('\\')
                    && !trimmed.contains('\'')
                    && !trimmed.contains("r#")
                    && (trimmed.bytes().filter(|&b| b == b'"').count() & 1 == 0)
                {
                    trimmed
                } else {
                    match scan_code_line_with_strings(trimmed) {
                        LineScanOutcome::Closed(stripped) => stripped.trim_end(),
                        LineScanOutcome::OpenedRaw(hashes) => {
                            state = LineLexState::RawStr(hashes);
                            trimmed
                        }
                        LineScanOutcome::OpenedNormal => {
                            state = LineLexState::NormalStr;
                            trimmed
                        }
                        LineScanOutcome::Fallback => return false,
                    }
                };

                if !code.is_empty() {
                    out.push((code, line_no));
                }
            }
        }
    }

    matches!(state, LineLexState::Code)
}

/// Walk a line starting inside (or at the start of) a `/* ... */` block comment.
/// Returns `Some(new_depth)` if the entire line consists exclusively of block comments,
/// whitespace, and/or a trailing `//` comment; returns `None` if any non-comment code appears.
fn advance_pure_block_comment_line(line: &str, mut depth: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        if depth > 0 {
            if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                depth += 1;
                i += 2;
                continue;
            }
            if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                depth -= 1;
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            depth = 1;
            i += 2;
            continue;
        }
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            return Some(0);
        }
        return None;
    }
    Some(depth)
}

/// Strip a trailing `//` comment outside string/raw-string/char literals on a single line,
/// or report that a normal or raw string stays open past the end of the line.
fn scan_code_line_with_strings(line: &str) -> LineScanOutcome<'_> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut in_str = false;

    while i < len {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                if i + 1 >= len {
                    return LineScanOutcome::Fallback;
                }
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if let Some((hashes, quote_idx)) = match_raw_string_with_prefix(bytes, i) {
            let mut j = quote_idx + 1;
            let mut closed = false;
            while j < len {
                if bytes[j] == b'"' && has_n_hashes(bytes, j + 1, hashes) {
                    i = j + 1 + hashes;
                    closed = true;
                    break;
                }
                j += 1;
            }
            if !closed {
                return LineScanOutcome::OpenedRaw(hashes);
            }
            continue;
        }
        if b == b'\''
            && let Some(end_idx) = match_char_literal_end_bytes(bytes, i)
        {
            i = end_idx;
            continue;
        }
        if b == b'"' {
            in_str = true;
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            return LineScanOutcome::Closed(&line[..i]);
        }
        i += 1;
    }

    if in_str {
        LineScanOutcome::OpenedNormal
    } else {
        LineScanOutcome::Closed(line)
    }
}

fn scan_simple_candidate_lines<F: Fn() -> String>(
    lines: &[(&str, u32)],
    cand_label_fn: F,
    index: &SharedSourceIndex,
    findings: &mut Vec<Finding>,
) {
    let m = lines.len();
    if m == 0 {
        return;
    }

    let mut reported_cert_files: BTreeSet<usize> = BTreeSet::new();
    let mut cached_label: Option<String> = None;

    // 1. Exact O(1)-guarded whole-file identity check.
    if index.cert_file_lengths.contains(&m) {
        let h0 = fnv1a_64(lines[0].0.as_bytes());
        if index.cert_first_line_hashes.contains(&h0) {
            let mut wh = FNV_OFFSET_BASIS;
            let mut all_ok = true;
            for &(ln, _) in lines {
                let lh = fnv1a_64(ln.as_bytes());
                if !index.has_cert_line(lh) {
                    all_ok = false;
                    break;
                }
                for b in lh.to_le_bytes() {
                    wh ^= u64::from(b);
                    wh = wh.wrapping_mul(FNV_PRIME);
                }
            }
            if all_ok && let Some(bucket) = index.whole_index.get(&wh) {
                for &cf_idx in bucket {
                    let cf = &index.cert_files[cf_idx];
                    if cf.lines.len() == m
                        && cf
                            .lines
                            .iter()
                            .zip(lines.iter())
                            .all(|(a, (b, _))| a.as_str() == *b)
                        && reported_cert_files.insert(cf_idx)
                    {
                        let label = cached_label.get_or_insert_with(&cand_label_fn);
                        findings.push(whole_file_shared_finding(cf, label));
                    }
                }
            }
        }
    }

    // 2. Exact Pigeonhole Stride-40 check for >= 40-line runs.
    // Every 40-line window [s .. s+40] contains at least one probe index p = 39, 79, ...;
    // when lines[p] misses cert_line_hashes, no window containing p can match.
    let w = CERT_SHARED_RUN_THRESHOLD;
    if m < w {
        return;
    }

    let mut p = w - 1;
    let mut left_barrier: usize = 0; // first index not known to miss
    while p < m {
        let hp = fnv1a_64(lines[p].0.as_bytes());
        if !index.has_cert_line(hp) {
            left_barrier = p + 1;
            p += w;
            continue;
        }

        // Expand left and right to find the maximal contiguous segment of cert-known lines.
        let mut lo = p;
        let min_lo = left_barrier.max(p.saturating_sub(w - 1));
        while lo > min_lo {
            let h_prev = fnv1a_64(lines[lo - 1].0.as_bytes());
            if index.has_cert_line(h_prev) {
                lo -= 1;
            } else {
                break;
            }
        }

        let mut hi = p;
        while hi + 1 < m {
            let h_next = fnv1a_64(lines[hi + 1].0.as_bytes());
            if index.has_cert_line(h_next) {
                hi += 1;
            } else {
                break;
            }
        }

        let seg_len = hi + 1 - lo;
        if seg_len >= w {
            let seg_hashes: Vec<u64> = lines[lo..=hi]
                .iter()
                .map(|(ln, _)| fnv1a_64(ln.as_bytes()))
                .collect();
            let mut rh = initial_rolling_hash(&seg_hashes[..w]);
            for rel_start in 0..=(seg_len - w) {
                if rel_start > 0 {
                    rh = advance_rolling_hash(
                        rh,
                        seg_hashes[rel_start - 1],
                        seg_hashes[rel_start + w - 1],
                        index.base_pow,
                    );
                }
                if let Some(bucket) = index.window_index.get(&rh) {
                    let abs_start = lo + rel_start;
                    let cand_line = lines[abs_start].1;
                    for &(cf_idx, cf_start) in bucket {
                        if reported_cert_files.contains(&cf_idx) {
                            continue;
                        }
                        let cf = &index.cert_files[cf_idx];
                        if cf.lines[cf_start..cf_start + w]
                            .iter()
                            .zip(lines[abs_start..abs_start + w].iter())
                            .all(|(a, (b, _))| a.as_str() == *b)
                        {
                            reported_cert_files.insert(cf_idx);
                            let label = cached_label.get_or_insert_with(&cand_label_fn);
                            findings.push(run_shared_finding(cf, cf_start, label, cand_line));
                        }
                    }
                }
            }
        }

        // Index `hi + 1` is guaranteed a miss (or EOF), so the earliest next matching window
        // starts at `hi + 2` and ends at `hi + 1 + w`.
        left_barrier = hi + 2;
        p = hi + 1 + w;
    }
}

fn scan_hashed_candidate<F: Fn() -> String>(
    raw_bytes: &[u8],
    cand_hashes: &[(u64, u32)],
    cand_label_fn: F,
    index: &SharedSourceIndex,
    findings: &mut Vec<Finding>,
) {
    let whole_hit_bucket = if index.cert_file_lengths.contains(&cand_hashes.len())
        && index.cert_first_line_hashes.contains(&cand_hashes[0].0)
        && cand_hashes.iter().all(|(h, _)| index.has_cert_line(*h))
    {
        let mut wh = FNV_OFFSET_BASIS;
        for &(lh, _) in cand_hashes {
            for b in lh.to_le_bytes() {
                wh ^= u64::from(b);
                wh = wh.wrapping_mul(FNV_PRIME);
            }
        }
        index.whole_index.get(&wh)
    } else {
        None
    };

    let mut window_hits: Vec<(usize, u32, u64)> = Vec::new();
    let w = CERT_SHARED_RUN_THRESHOLD;
    let m = cand_hashes.len();
    if m >= w {
        let mut p = w - 1;
        let mut left_barrier: usize = 0;
        while p < m {
            if !index.has_cert_line(cand_hashes[p].0) {
                left_barrier = p + 1;
                p += w;
                continue;
            }
            let mut lo = p;
            let min_lo = left_barrier.max(p.saturating_sub(w - 1));
            while lo > min_lo && index.has_cert_line(cand_hashes[lo - 1].0) {
                lo -= 1;
            }
            let mut hi = p;
            while hi + 1 < m && index.has_cert_line(cand_hashes[hi + 1].0) {
                hi += 1;
            }
            let seg_len = hi + 1 - lo;
            if seg_len >= w {
                let mut rh: u64 = 0;
                for &(h, _) in &cand_hashes[lo..lo + w] {
                    rh = rh.wrapping_mul(ROLLING_BASE).wrapping_add(h);
                }
                for rel_start in 0..=(seg_len - w) {
                    if rel_start > 0 {
                        let abs = lo + rel_start;
                        rh = advance_rolling_hash(
                            rh,
                            cand_hashes[abs - 1].0,
                            cand_hashes[abs + w - 1].0,
                            index.base_pow,
                        );
                    }
                    if index.window_index.contains_key(&rh) {
                        let abs_start = lo + rel_start;
                        window_hits.push((abs_start, cand_hashes[abs_start].1, rh));
                    }
                }
            }
            left_barrier = hi + 2;
            p = hi + 1 + w;
        }
    }

    if whole_hit_bucket.is_none() && window_hits.is_empty() {
        return;
    }

    let Ok(raw_str) = std::str::from_utf8(raw_bytes) else {
        return;
    };
    let (cand_lines, _, _) = normalize_rust_source_lines(raw_str);
    let mut reported_cert_files: BTreeSet<usize> = BTreeSet::new();
    let mut cached_label: Option<String> = None;

    if let Some(bucket) = whole_hit_bucket {
        for &cf_idx in bucket {
            if index.cert_files[cf_idx].lines == cand_lines && reported_cert_files.insert(cf_idx) {
                let label = cached_label.get_or_insert_with(&cand_label_fn);
                findings.push(whole_file_shared_finding(&index.cert_files[cf_idx], label));
            }
        }
    }

    for (start, cand_line, rh) in window_hits {
        if let Some(bucket) = index.window_index.get(&rh) {
            for &(cf_idx, cf_start) in bucket {
                if reported_cert_files.contains(&cf_idx) {
                    continue;
                }
                let cf = &index.cert_files[cf_idx];
                if start + w <= cand_lines.len()
                    && cf.lines[cf_start..cf_start + w] == cand_lines[start..start + w]
                {
                    reported_cert_files.insert(cf_idx);
                    let label = cached_label.get_or_insert_with(&cand_label_fn);
                    findings.push(run_shared_finding(cf, cf_start, label, cand_line));
                }
            }
        }
    }
}

fn whole_file_shared_finding(cf: &CertNormFile, cand_label: &str) -> Finding {
    Finding {
        rule: RULE_CERT_SHARED_SOURCE,
        subject: format!("{} == {cand_label}", cf.rel_path),
        path: cf.rel_path.clone(),
        line: cf.orig_lines.first().copied(),
        message: format!(
            "`{}` is identical (after stripping blank lines and comments) to `{cand_label}` ({} normalized code lines; RISK-36)",
            cf.rel_path,
            cf.lines.len()
        ),
        repair: format!(
            "re-implement `{}` independently inside `crates/frob-cert/src` without copying `{cand_label}`",
            cf.rel_path
        ),
    }
}

fn run_shared_finding(
    cf: &CertNormFile,
    cf_start: usize,
    cand_label: &str,
    cand_line: u32,
) -> Finding {
    let cert_line = cf.orig_lines[cf_start];
    Finding {
        rule: RULE_CERT_SHARED_SOURCE,
        subject: format!("{} ~ {cand_label}", cf.rel_path),
        path: cf.rel_path.clone(),
        line: Some(cert_line),
        message: format!(
            "`{}:{cert_line}` shares a run of >= {CERT_SHARED_RUN_THRESHOLD} identical normalized code lines with `{cand_label}:{cand_line}` (RISK-36)",
            cf.rel_path
        ),
        repair: format!(
            "re-implement the duplicated logic in `{}` independently from `{cand_label}`",
            cf.rel_path
        ),
    }
}

fn collect_shared_source_candidates(
    repo_root: &Path,
    cert_dir: &Path,
    stack_lock: &StackLock,
) -> (Vec<CandidateRoot>, Vec<CandidateEntry>) {
    let canon_cert = fs::canonicalize(cert_dir).ok();
    let mut roots: Vec<CandidateRoot> = Vec::new();
    let mut walk_jobs: Vec<(usize, PathBuf, Option<PathBuf>)> = Vec::new();

    // Root 0: this repository.
    roots.push(CandidateRoot {
        base_dir: repo_root.to_path_buf(),
        label_prefix: None,
    });
    for top in [
        "crates", "surface", "spark", "apps", "derive", "bindings", "worker",
    ] {
        let dir = repo_root.join(top);
        if dir.is_dir() {
            walk_jobs.push((0, dir, Some(cert_dir.to_path_buf())));
        }
    }

    // Sibling repositories named in `franken-stack.lock` (deduplicated & non-nested).
    let mut sibling_roots: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    for f in &stack_lock.foundations {
        let Some(ref rel) = f.path else {
            continue;
        };
        let joined = repo_root.join(rel.as_str());
        if !joined.is_dir() {
            continue;
        }
        let Ok(canon) = fs::canonicalize(&joined) else {
            continue;
        };
        if sibling_roots.iter().any(|(_, _, c)| *c == canon) {
            continue;
        }
        sibling_roots.push((rel.as_str().to_owned(), joined, canon));
    }
    sibling_roots.sort_by(|a, b| {
        a.2.as_os_str()
            .len()
            .cmp(&b.2.as_os_str().len())
            .then_with(|| a.0.cmp(&b.0))
    });

    let mut pruned_siblings: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    for (label, raw_path, canon) in sibling_roots {
        if pruned_siblings
            .iter()
            .any(|(_, _, parent)| canon.starts_with(parent))
        {
            continue;
        }
        pruned_siblings.push((label, raw_path, canon));
    }

    for (label, sib_dir, _) in pruned_siblings {
        let ridx = roots.len();
        roots.push(CandidateRoot {
            base_dir: sib_dir.clone(),
            label_prefix: Some(label),
        });
        walk_jobs.push((ridx, sib_dir, None));
    }

    // Parallel walk across top-level roots (bounded to 8 threads per Rule 4).
    let worker_count = std::thread::available_parallelism()
        .map_or(1, |n| n.get().min(8))
        .min(walk_jobs.len().max(1));

    let mut out: Vec<CandidateEntry> = Vec::new();

    if worker_count <= 1 {
        for (ridx, dir, skip_cert) in &walk_jobs {
            walk_candidate_rs_dir(
                dir,
                *ridx,
                &roots[*ridx],
                skip_cert.as_deref(),
                canon_cert.as_deref(),
                &mut out,
            );
        }
    } else {
        let cursor = std::sync::atomic::AtomicUsize::new(0);
        let jobs_ref = &walk_jobs;
        let roots_ref = &roots;
        let canon_ref = canon_cert.as_deref();
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(worker_count);
            for _ in 0..worker_count {
                let c_ref = &cursor;
                handles.push(scope.spawn(move || {
                    let mut local_out: Vec<CandidateEntry> = Vec::new();
                    loop {
                        let j = c_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if j >= jobs_ref.len() {
                            break;
                        }
                        let (ridx, ref dir, ref skip_cert) = jobs_ref[j];
                        walk_candidate_rs_dir(
                            dir,
                            ridx,
                            &roots_ref[ridx],
                            skip_cert.as_deref(),
                            canon_ref,
                            &mut local_out,
                        );
                    }
                    local_out
                }));
            }
            for h in handles {
                if let Ok(mut part) = h.join() {
                    out.append(&mut part);
                }
            }
        });
    }

    (roots, out)
}

fn walk_candidate_rs_dir(
    dir: &Path,
    root_idx: usize,
    root: &CandidateRoot,
    cert_dir: Option<&Path>,
    canon_cert: Option<&Path>,
    out: &mut Vec<CandidateEntry>,
) {
    if let Some(cd) = cert_dir {
        if dir == cd {
            return;
        }
        if let (Some(cc), Ok(cdir)) = (canon_cert, fs::canonicalize(dir))
            && cdir == cc
        {
            return;
        }
    }

    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if ft.is_dir() {
            if name.starts_with('.')
                || name.starts_with("target-")
                || matches!(
                    name,
                    "target"
                        | "vendor"
                        | "fuzz"
                        | "node_modules"
                        | "tests"
                        | "benches"
                        | "examples"
                        | "fixtures"
                        | "planning"
                        | "lean"
                        | "viewer"
                        | "artifacts"
                        | "scratch"
                        | "docs"
                )
            {
                continue;
            }
            walk_candidate_rs_dir(&entry.path(), root_idx, root, cert_dir, canon_cert, out);
        } else if ft.is_file() && name.ends_with(".rs") {
            let path = entry.path();
            if root.label_prefix.is_none() {
                let rel = root.format_label(&path);
                if is_exempt_conformance_path(&rel) {
                    continue;
                }
            }
            out.push(CandidateEntry { root_idx, path });
        }
    }
}

/// Exempts `frob-conformance` oracle files and test vectors by path (`N34-25` item 6).
#[must_use]
pub fn is_exempt_conformance_path(rel_path: &str) -> bool {
    if !rel_path.starts_with("crates/frob-conformance/") {
        return false;
    }
    let lower = rel_path.to_ascii_lowercase();
    lower.contains("/oracle")
        || lower.ends_with("/oracles.rs")
        || lower.contains("/vector")
        || lower.contains("test_vector")
        || lower.contains("/fixtures/")
}

fn normalize_rust_source_lines(raw: &str) -> (Vec<String>, Vec<u32>, Vec<u64>) {
    let stripped = strip_rust_comments_keep_lines(raw);
    let mut lines = Vec::new();
    let mut orig_lines = Vec::new();
    let mut hashes = Vec::new();

    for (idx, line) in stripped.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        lines.push(trimmed.to_owned());
        orig_lines.push(u32::try_from(idx + 1).unwrap_or(u32::MAX));
        hashes.push(fnv1a_64(trimmed.as_bytes()));
    }
    (lines, orig_lines, hashes)
}

/// Zero-allocation streaming byte equivalent of [`normalize_rust_source_lines`] that produces
/// the exact `(fnv1a_64(trimmed_line), orig_1based_line)` pairs using a single reusable buffer.
fn stream_normalized_line_hashes(bytes: &[u8], line_buf: &mut Vec<u8>, out: &mut Vec<(u64, u32)>) {
    line_buf.clear();
    let len = bytes.len();
    let mut i = 0;
    let mut line_no: u32 = 1;
    let mut block_depth: usize = 0;

    let flush_line = |buf: &mut Vec<u8>, ln: u32, dst: &mut Vec<(u64, u32)>| {
        if let Ok(s) = std::str::from_utf8(buf) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                dst.push((fnv1a_64(trimmed.as_bytes()), ln));
            }
        } else {
            let trimmed = trim_ascii_bytes(buf);
            if !trimmed.is_empty() {
                dst.push((fnv1a_64(trimmed), ln));
            }
        }
        buf.clear();
    };

    while i < len {
        let b = bytes[i];

        if block_depth > 0 {
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                block_depth += 1;
                i += 2;
                continue;
            }
            if b == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                block_depth -= 1;
                i += 2;
                line_buf.push(b' ');
                continue;
            }
            if b == b'\n' {
                flush_line(line_buf, line_no, out);
                line_no = line_no.saturating_add(1);
            }
            i += 1;
            continue;
        }

        if b == b'\n' {
            flush_line(line_buf, line_no, out);
            line_no = line_no.saturating_add(1);
            i += 1;
            continue;
        }

        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            block_depth = 1;
            i += 2;
            continue;
        }

        if let Some((hashes, quote_idx)) = match_raw_string_with_prefix(bytes, i) {
            line_buf.extend_from_slice(&bytes[i..=quote_idx]);
            i = quote_idx + 1;
            while i < len {
                let c = bytes[i];
                if c == b'"' && has_n_hashes(bytes, i + 1, hashes) {
                    line_buf.extend_from_slice(&bytes[i..i + 1 + hashes]);
                    i += 1 + hashes;
                    break;
                }
                if c == b'\n' {
                    flush_line(line_buf, line_no, out);
                    line_no = line_no.saturating_add(1);
                } else {
                    line_buf.push(c);
                }
                i += 1;
            }
            continue;
        }

        if b == b'"' {
            line_buf.push(b'"');
            i += 1;
            while i < len {
                let c = bytes[i];
                if c == b'\\' && i + 1 < len {
                    line_buf.push(b'\\');
                    let next = bytes[i + 1];
                    if next == b'\n' {
                        flush_line(line_buf, line_no, out);
                        line_no = line_no.saturating_add(1);
                    } else {
                        line_buf.push(next);
                    }
                    i += 2;
                    continue;
                }
                if c == b'\n' {
                    flush_line(line_buf, line_no, out);
                    line_no = line_no.saturating_add(1);
                    i += 1;
                    continue;
                }
                line_buf.push(c);
                i += 1;
                if c == b'"' {
                    break;
                }
            }
            continue;
        }

        if b == b'\''
            && let Some(end_idx) = match_char_literal_end_bytes(bytes, i)
        {
            line_buf.extend_from_slice(&bytes[i..end_idx]);
            i = end_idx;
            continue;
        }

        line_buf.push(b);
        i += 1;
    }

    if !line_buf.is_empty() {
        flush_line(line_buf, line_no, out);
    }
}

fn trim_ascii_bytes(bytes: &[u8]) -> &[u8] {
    let mut start = 0;
    let mut end = bytes.len();
    while start < end && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    &bytes[start..end]
}

fn match_char_literal_end_bytes(bytes: &[u8], quote_idx: usize) -> Option<usize> {
    let len = bytes.len();
    if quote_idx + 2 >= len || bytes[quote_idx] != b'\'' {
        return None;
    }
    let next = bytes[quote_idx + 1];
    if next == b'\\' {
        let mut j = quote_idx + 2;
        if j >= len {
            return None;
        }
        let esc = bytes[j];
        j += 1;
        if esc == b'x' {
            j = (j + 2).min(len);
        } else if esc == b'u' && j < len && bytes[j] == b'{' {
            while j < len && bytes[j] != b'}' && bytes[j] != b'\n' {
                j += 1;
            }
            if j < len && bytes[j] == b'}' {
                j += 1;
            }
        }
        if j < len && bytes[j] == b'\'' {
            return Some(j + 1);
        }
        return None;
    }
    if next == b'\'' || next == b'\n' {
        return None;
    }
    let ch_len = if next < 0x80 {
        1
    } else if next & 0xE0 == 0xC0 {
        2
    } else if next & 0xF0 == 0xE0 {
        3
    } else if next & 0xF8 == 0xF0 {
        4
    } else {
        return None;
    };
    let after = quote_idx + 1 + ch_len;
    if after < len && bytes[after] == b'\'' {
        Some(after + 1)
    } else {
        None
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h = FNV_OFFSET_BASIS;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

fn hash_line_sequence(line_hashes: &[u64]) -> u64 {
    let mut h = FNV_OFFSET_BASIS;
    for &lh in line_hashes {
        for b in lh.to_le_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(FNV_PRIME);
        }
    }
    h
}

fn rolling_base_pow(window: usize) -> u64 {
    let mut acc: u64 = 1;
    for _ in 0..window {
        acc = acc.wrapping_mul(ROLLING_BASE);
    }
    acc
}

fn initial_rolling_hash(window: &[u64]) -> u64 {
    let mut h: u64 = 0;
    for &x in window {
        h = h.wrapping_mul(ROLLING_BASE).wrapping_add(x);
    }
    h
}

fn advance_rolling_hash(prev: u64, leaving: u64, entering: u64, base_pow: u64) -> u64 {
    prev.wrapping_mul(ROLLING_BASE)
        .wrapping_add(entering)
        .wrapping_sub(leaving.wrapping_mul(base_pow))
}

// ============================================================================
// Rule 7: `cert.writer-links-reader`
// ============================================================================

fn check_writer_links_reader(
    members: &[PackageMeta],
    resolved: &ResolvedWorkspace,
    resolved_all: Option<&ResolvedWorkspace>,
    crate_map: &[CrateRow],
    findings: &mut Vec<Finding>,
) {
    // Build a merged adjacency map over repository workspace crates (name -> sorted neighbor names),
    // combining default resolved edges, `--all-features` resolved edges, and declared edges so
    // direct, transitive, dev, build, and feature-gated paths are all checked.
    let member_names: BTreeSet<&str> = members.iter().map(|m| m.name.as_str()).collect();
    let mut adj: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for m in members {
        let entry = adj.entry(m.name.clone()).or_default();
        for dep in &m.dependencies {
            if member_names.contains(dep.name.as_str()) {
                entry.insert(dep.name.clone());
            }
        }
    }
    for rw in std::iter::once(resolved).chain(resolved_all) {
        for (node_id, node) in &rw.nodes {
            let Some(from_pkg) = rw.packages.get(node_id) else {
                continue;
            };
            if !member_names.contains(from_pkg.name.as_str()) {
                continue;
            }
            let entry = adj.entry(from_pkg.name.clone()).or_default();
            for dep_id in &node.dependencies {
                if let Some(to_pkg) = rw.packages.get(dep_id)
                    && member_names.contains(to_pkg.name.as_str())
                {
                    entry.insert(to_pkg.name.clone());
                }
            }
        }
    }

    for pkg in members {
        if !is_writer_or_layer_0_to_5(pkg, crate_map) {
            continue;
        }
        if let Some(path) = shortest_disallowed_path_to_cert(&pkg.name, &adj) {
            let chain = path.join(" -> ");
            let kind_desc = if path.len() == 2 {
                "directly"
            } else {
                "transitively"
            };
            findings.push(Finding {
                rule: RULE_CERT_WRITER_LINKS_READER,
                subject: format!("{} -> frob-cert", pkg.name),
                path: pkg.rel_manifest.clone(),
                line: None,
                message: format!(
                    "crate `{}` (bundle writer or layer 0..=5) depends {kind_desc} on `frob-cert` via `{chain}` outside allowed dependents {:?} (rule L-9, INV-WS-02)",
                    pkg.name, CERT_ALLOWED_DEPENDENTS
                ),
                repair: format!(
                    "break the dependency chain `{chain}` so neither `frob-lemma` nor any layer 0..=5 crate links `frob-cert`"
                ),
            });
        }
    }
}

fn is_writer_or_layer_0_to_5(pkg: &PackageMeta, crate_map: &[CrateRow]) -> bool {
    if pkg.name == "frob-lemma" {
        return true;
    }
    let layer = lookup_in(crate_map, &pkg.name)
        .map(|row| row.layer)
        .or_else(|| {
            pkg.frob_metadata
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .map(|m| m.layer)
        });
    matches!(layer, Some(Layer::Core(0..=5)))
}

fn shortest_disallowed_path_to_cert(
    start: &str,
    adj: &BTreeMap<String, BTreeSet<String>>,
) -> Option<Vec<String>> {
    if start == "frob-cert" {
        return None;
    }
    let mut visited: BTreeSet<String> = BTreeSet::new();
    let mut parent: BTreeMap<String, String> = BTreeMap::new();
    let mut queue: VecDeque<String> = VecDeque::new();

    visited.insert(start.to_owned());
    queue.push_back(start.to_owned());

    while let Some(cur) = queue.pop_front() {
        let Some(neighbors) = adj.get(&cur) else {
            continue;
        };
        for next in neighbors {
            if next == "frob-cert" {
                let mut chain = vec!["frob-cert".to_owned(), cur.clone()];
                let mut walk = cur.as_str();
                while let Some(prev) = parent.get(walk) {
                    chain.push(prev.clone());
                    walk = prev.as_str();
                }
                chain.reverse();
                return Some(chain);
            }
            // Do not traverse through any of the three allowed dependents.
            if CERT_ALLOWED_DEPENDENTS.contains(&next.as_str()) {
                continue;
            }
            if visited.insert(next.clone()) {
                parent.insert(next.clone(), cur.clone());
                queue.push_back(next.clone());
            }
        }
    }
    None
}

// ============================================================================
// Rule 8: Dependency count and line count helpers
// ============================================================================

fn compute_cert_dependency_count(
    cert_pkg: &PackageMeta,
    resolved: &ResolvedWorkspace,
    resolved_all: Option<&ResolvedWorkspace>,
) -> usize {
    let mut reachable: BTreeSet<String> = BTreeSet::new();
    for rw in std::iter::once(resolved).chain(resolved_all) {
        let Some(cert_id) = rw
            .packages
            .values()
            .find(|p| p.name == "frob-cert")
            .map(|p| p.id.clone())
        else {
            continue;
        };
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut queue: VecDeque<String> = VecDeque::new();
        seen.insert(cert_id.clone());
        queue.push_back(cert_id.clone());
        while let Some(cur) = queue.pop_front() {
            if let Some(node) = rw.nodes.get(&cur) {
                for dep_id in &node.dependencies {
                    if seen.insert(dep_id.clone()) {
                        reachable.insert(dep_id.clone());
                        queue.push_back(dep_id.clone());
                    }
                }
            }
        }
    }
    reachable.len().max(cert_pkg.dependencies.len())
}

fn collect_rs_files_no_symlinks(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk_rs_no_symlinks(dir, &mut out);
    out.sort();
    out
}

fn walk_rs_no_symlinks(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|x| x.path())).collect();
    paths.sort();
    for path in paths {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            walk_rs_no_symlinks(&path, out);
        } else if meta.is_file() && path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn count_raw_lines(files: &[PathBuf]) -> usize {
    let mut total = 0;
    for path in files {
        if let Ok(raw) = fs::read_to_string(path) {
            total += raw.lines().count();
        }
    }
    total
}

fn path_rel_to(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(normalize_rel_path)
        .unwrap_or_else(|_| normalize_rel_path(path))
}

// ============================================================================
// Rust comment & string-literal lexical helpers (line-preserving, zero regex)
// ============================================================================

/// Strip `//` line comments and nested `/* ... */` block comments from Rust source while
/// preserving every newline (`\n`) so 1-based line numbers remain exact and string/char
/// literals are never corrupted.
fn strip_rust_comments_keep_lines(src: &str) -> String {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    let mut block_depth: usize = 0;

    while i < len {
        let b = bytes[i];

        if block_depth > 0 {
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                block_depth += 1;
                i += 2;
                continue;
            }
            if b == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                block_depth -= 1;
                i += 2;
                out.push(' ');
                continue;
            }
            if b == b'\n' {
                out.push('\n');
            }
            i += 1;
            continue;
        }

        // Line comment.
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Block comment.
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            block_depth = 1;
            i += 2;
            continue;
        }

        // Raw string literal (`r"..."`, `r#"..."#`, `br"..."`, `br#"..."#`, `cr"..."`).
        if let Some((hashes, quote_idx)) = match_raw_string_with_prefix(bytes, i) {
            out.push_str(&src[i..=quote_idx]);
            i = quote_idx + 1;
            while i < len {
                if bytes[i] == b'"' && has_n_hashes(bytes, i + 1, hashes) {
                    out.push_str(&src[i..i + 1 + hashes]);
                    i += 1 + hashes;
                    break;
                }
                let ch = src[i..].chars().next().unwrap_or('\0');
                out.push(ch);
                i += ch.len_utf8();
            }
            continue;
        }

        // Char or byte-char literal (`'x'`, `'"'`, `'\''`, `'\n'`, `b'x'`), avoiding lifetime `'a`.
        if b == b'\''
            && let Some(end_idx) = match_char_literal_end_bytes(bytes, i)
        {
            out.push_str(&src[i..end_idx]);
            i = end_idx;
            continue;
        }

        // Normal or byte/c string literal.
        if b == b'"' {
            out.push('"');
            i += 1;
            while i < len {
                let c = bytes[i];
                if c == b'\\' && i + 1 < len {
                    let next_ch = src[i + 1..].chars().next().unwrap_or('\0');
                    out.push('\\');
                    out.push(next_ch);
                    i += 1 + next_ch.len_utf8();
                    continue;
                }
                let ch = src[i..].chars().next().unwrap_or('\0');
                out.push(ch);
                i += ch.len_utf8();
                if c == b'"' {
                    break;
                }
            }
            continue;
        }

        let ch = src[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Replace contents of string literals in comment-stripped Rust source with spaces (preserving
/// quotes and newlines) so path-token scanners never fire on documentation or error messages.
fn mask_rust_string_literals_keep_lines(src: &str) -> String {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;

    while i < len {
        let b = bytes[i];

        if let Some((hashes, quote_idx)) = match_raw_string_with_prefix(bytes, i) {
            out.push_str(&src[i..=quote_idx]);
            i = quote_idx + 1;
            while i < len {
                if bytes[i] == b'"' && has_n_hashes(bytes, i + 1, hashes) {
                    out.push_str(&src[i..i + 1 + hashes]);
                    i += 1 + hashes;
                    break;
                }
                if bytes[i] == b'\n' {
                    out.push('\n');
                    i += 1;
                } else {
                    let ch = src[i..].chars().next().unwrap_or('\0');
                    out.push(' ');
                    i += ch.len_utf8();
                }
            }
            continue;
        }

        if b == b'\''
            && let Some(end_idx) = match_char_literal_end_bytes(bytes, i)
        {
            out.push_str(&src[i..end_idx]);
            i = end_idx;
            continue;
        }

        if b == b'"' {
            out.push('"');
            i += 1;
            while i < len {
                let c = bytes[i];
                if c == b'\\' && i + 1 < len {
                    if bytes[i + 1] == b'\n' {
                        out.push('\n');
                        i += 2;
                    } else {
                        let next_ch = src[i + 1..].chars().next().unwrap_or('\0');
                        out.push(' ');
                        i += 1 + next_ch.len_utf8();
                    }
                    continue;
                }
                if c == b'"' {
                    out.push('"');
                    i += 1;
                    break;
                }
                if c == b'\n' {
                    out.push('\n');
                    i += 1;
                } else {
                    let ch = src[i..].chars().next().unwrap_or('\0');
                    out.push(' ');
                    i += ch.len_utf8();
                }
            }
            continue;
        }

        let ch = src[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn match_raw_string_start(bytes: &[u8], idx: usize) -> Option<(usize, usize)> {
    if idx >= bytes.len() || bytes[idx] != b'r' {
        return None;
    }
    if idx > 0 && is_ident_byte(bytes[idx - 1]) {
        return None;
    }
    let mut j = idx + 1;
    while j < bytes.len() && bytes[j] == b'#' {
        j += 1;
    }
    if j < bytes.len() && bytes[j] == b'"' {
        Some((j - (idx + 1), j))
    } else {
        None
    }
}

fn match_raw_string_with_prefix(bytes: &[u8], idx: usize) -> Option<(usize, usize)> {
    if idx >= bytes.len() {
        return None;
    }
    if bytes[idx] == b'r' {
        return match_raw_string_start(bytes, idx);
    }
    if matches!(bytes[idx], b'b' | b'c')
        && idx + 1 < bytes.len()
        && bytes[idx + 1] == b'r'
        && (idx == 0 || !is_ident_byte(bytes[idx - 1]))
    {
        let mut j = idx + 2;
        while j < bytes.len() && bytes[j] == b'#' {
            j += 1;
        }
        if j < bytes.len() && bytes[j] == b'"' {
            return Some((j - (idx + 2), j));
        }
    }
    None
}

fn has_n_hashes(bytes: &[u8], start: usize, n: usize) -> bool {
    start + n <= bytes.len() && bytes[start..start + n].iter().all(|&b| b == b'#')
}

fn skip_ascii_ws(bytes: &[u8], mut idx: usize) -> usize {
    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    idx
}

const fn is_ident_start_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

const fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_line_extractor_matches_reference_normalizer_on_multiline_strings_and_comments() {
        let sample = concat!(
            "// leading comment\n",
            "/* block /* nested */ header\n",
            "   continued */\n",
            "pub const ERR: &str = \"error\"; // trailing\n",
            "pub const SQL: &str = r#\"\n",
            "  -- not a rust comment\n",
            "  // inside raw string stays!\n",
            "  /* block token inside raw string */\n",
            "\"#; // after raw string\n",
            "pub const MULTI: &str = \"line one\n",
            "  // inside normal string\n",
            "  escaped \\\"quote\\\" line\n",
            "  closing\"; // after normal string\n",
            "pub fn quote_byte(b: u8) -> bool { b == b'\"' }\n",
        );

        let mut fast = Vec::new();
        assert!(
            extract_simple_code_lines(sample, &mut fast),
            "sample should stay on fast path"
        );
        let (ref_lines, ref_orig, _) = normalize_rust_source_lines(sample);
        let fast_lines: Vec<String> = fast.iter().map(|(s, _)| (*s).to_owned()).collect();
        let fast_orig: Vec<u32> = fast.iter().map(|(_, ln)| *ln).collect();
        assert_eq!(fast_lines, ref_lines);
        assert_eq!(fast_orig, ref_orig);
    }

    #[test]
    fn byte_stride_prefilter_catches_disguised_runs_utf8_boundaries_and_eof_without_newline() {
        let cert_body: String = (0..45)
            .map(|i| format!("pub const CERT_ITEM_{i:02}: u64 = {};\n", 1000 + i * 17))
            .collect();
        let tmp = std::env::temp_dir().join(format!("frob-stride-unit-{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp);
        let cert_path = tmp.join("cert_sample.rs");
        fs::write(&cert_path, &cert_body).expect("write cert sample");

        let index =
            build_shared_source_index(&tmp, std::slice::from_ref(&cert_path)).expect("build index");
        assert!(index.min_run39_bytes.is_some());

        // 1. Clean unrelated code -> prefilter rejects quickly.
        let clean: String = (0..200)
            .map(|i| format!("pub const OTHER_VAL_{i:03}: u64 = {};\n", 9000 + i))
            .collect();
        assert!(!byte_stride_might_match(&clean, &index));

        // 2. Disguised 40-line copy with 2 KiB of `//` comments inserted mid-run + trailing `//`
        //    comments + UTF-8 multi-byte chars near stride boundary + NO trailing newline at EOF.
        let mut disguised = String::from("// αβγδ — prefix UTF-8 padding\npub fn head() {}\n");
        let lines: Vec<&str> = cert_body.lines().collect();
        for (idx, ln) in lines[..40].iter().enumerate() {
            if idx == 20 {
                for c in 0..40 {
                    disguised.push_str(&format!(
                        "// long inserted comment #{c:02} with unicode αβγ→δ padding text\n"
                    ));
                }
            }
            if idx == 39 {
                // No trailing newline at EOF!
                disguised.push_str(&format!("    {ln} // eof comment"));
            } else {
                disguised.push_str(&format!("    {ln} // disguised #{idx}\n"));
            }
        }
        assert!(
            byte_stride_might_match(&disguised, &index),
            "byte-stride prefilter must never miss a disguised 40-line copy"
        );

        // 3. Whole-file copy with trailing comments on first lines -> prefilter accepts.
        let mut whole = String::from("// header comment\n\n");
        for (idx, ln) in lines.iter().enumerate() {
            whole.push_str(&format!("{ln} // copy {idx}\n"));
        }
        assert!(
            byte_stride_might_match(&whole, &index),
            "byte-stride prefilter must accept whole-file copy with trailing comments"
        );
    }
}

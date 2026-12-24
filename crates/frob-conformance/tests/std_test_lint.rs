#![deny(unsafe_code)]

//! Enforcing lint for FrankenRobotics unit-test conventions (`STD-TEST` §9).
//!
//! Run as `cargo test -p frob-conformance --test std_test_lint`.
//! Supports `FROB_STD_TEST_LINT_ROOT=<dir>` (for scratch workspaces in
//! `scripts/e2e/std_test_lint.sh`) and `FROB_STD_TEST_LINT_MILESTONE=M<n>` (default `M0`).
//! Never deletes files or directories (COMMON.md 9b).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::e2e::json::{self, JsonValue};
use frob_conformance::origin::parse_fixture_header;
use frob_core::testkit::registry::{
    self, ControlState, Controls, Counterexamples, KnownAnswers, Relations,
};

/// Due known answers whose test needs code that the named Bead builds. `lint_workspace_clean` accepts
/// exactly these; `due_rows_have_tests` fails until the list is empty and is a known failure in
/// `scripts/test_product.known`. The commit that binds a row removes it here.
const WAITING_ROWS: &[(&str, &str)] = &[
    ("KA-211", "frob-bd-021-3jns"),
    ("KA-220", "frob-bd-021-3jns"),
    ("KA-221", "frob-n12-11-fjl1"),
];

const FORBIDDEN_MOCK_CRATES: &[&str] = &["mockall", "mockito", "wiremock", "faux", "double"];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Finding {
    rule: &'static str,
    path: String,
    line: usize,
    detail: String,
}

impl std::fmt::Display for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "[{}] {}:{}: {}",
            self.rule, self.path, self.line, self.detail
        )
    }
}

fn rel_display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn walk_files(dir: &Path, skip_dirs: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if p.is_dir() {
            if !skip_dirs.contains(&name) && name != ".rch-tmp" && !name.starts_with(".rch-target-")
            {
                walk_files(&p, skip_dirs, out);
            }
        } else if p.is_file() {
            out.push(p);
        }
    }
}

// ============================================================================
// Rust source lexical helpers (comment stripping & optional string blanking)
// ============================================================================

fn strip_rust(src: &str, blank_strings: bool) -> String {
    let b = src.as_bytes();
    let n = b.len();
    let mut out = String::with_capacity(n);
    let mut i = 0usize;
    while i < n {
        // Line comment
        if i + 1 < n && b[i] == b'/' && b[i + 1] == b'/' {
            while i < n && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Nested block comment
        if i + 1 < n && b[i] == b'/' && b[i + 1] == b'*' {
            let mut depth = 1usize;
            i += 2;
            while i < n && depth > 0 {
                if i + 1 < n && b[i] == b'/' && b[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if i + 1 < n && b[i] == b'*' && b[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    if b[i] == b'\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
            }
            out.push(' ');
            continue;
        }
        // Raw string r"..." / r#"..."# / br#"..."#
        let raw_start = if b[i] == b'r' {
            Some(i + 1)
        } else if i + 1 < n && b[i] == b'b' && b[i + 1] == b'r' {
            Some(i + 2)
        } else {
            None
        };
        if let Some(mut j) = raw_start {
            let prev_ident = i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
            if !prev_ident {
                let mut hashes = 0usize;
                while j < n && b[j] == b'#' {
                    hashes += 1;
                    j += 1;
                }
                if j < n && b[j] == b'"' {
                    let content_start = j + 1;
                    j += 1;
                    let mut closed_at = None;
                    while j < n {
                        if b[j] == b'"' {
                            let mut h = 0usize;
                            while j + 1 + h < n && h < hashes && b[j + 1 + h] == b'#' {
                                h += 1;
                            }
                            if h == hashes {
                                closed_at = Some((j, j + 1 + hashes));
                                break;
                            }
                        }
                        j += 1;
                    }
                    if let Some((content_end, after)) = closed_at {
                        if blank_strings {
                            out.push('"');
                            let inner = &src[content_start..content_end];
                            if !inner.is_empty() {
                                out.push('x');
                            }
                            for ch in inner.bytes() {
                                if ch == b'\n' {
                                    out.push('\n');
                                }
                            }
                            out.push('"');
                        } else {
                            out.push_str(&src[i..after]);
                        }
                        i = after;
                        continue;
                    }
                }
            }
        }
        // Normal string "..."
        if b[i] == b'"' {
            let start = i;
            i += 1;
            let mut has_body = false;
            let mut newlines = 0usize;
            while i < n {
                if b[i] == b'\\' && i + 1 < n {
                    has_body = true;
                    if b[i + 1] == b'\n' {
                        newlines += 1;
                    }
                    i += 2;
                    continue;
                }
                if b[i] == b'"' {
                    i += 1;
                    break;
                }
                if b[i] == b'\n' {
                    newlines += 1;
                }
                has_body = true;
                i += 1;
            }
            if blank_strings {
                out.push('"');
                if has_body {
                    out.push('x');
                }
                for _ in 0..newlines {
                    out.push('\n');
                }
                out.push('"');
            } else {
                out.push_str(&src[start..i]);
            }
            continue;
        }
        // Character literal '\'' (avoid confusing lifetimes like `'a`)
        if b[i] == b'\'' {
            if i + 2 < n && b[i + 1] == b'\\' {
                let mut j = i + 2;
                while j < n && j < i + 12 && b[j] != b'\'' && b[j] != b'\n' {
                    j += 1;
                }
                if j < n && b[j] == b'\'' {
                    out.push_str(if blank_strings { "'x'" } else { &src[i..=j] });
                    i = j + 1;
                    continue;
                }
            } else if let Some(ch) = src[i + 1..].chars().next()
                && ch != '\n'
                && ch != '\''
                && i + 1 + ch.len_utf8() < n
                && b[i + 1 + ch.len_utf8()] == b'\''
            {
                let end = i + 1 + ch.len_utf8() + 1;
                out.push_str(if blank_strings { "'x'" } else { &src[i..end] });
                i = end;
                continue;
            }
        }
        let ch = src[i..].chars().next().expect("valid utf8");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn line_of_offset(s: &str, offset: usize) -> usize {
    s.as_bytes()[..offset.min(s.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

// ============================================================================
// Rule 1: No forbidden mocking crates in any Cargo.toml
// ============================================================================

fn check_forbidden_mocks(root: &Path, findings: &mut Vec<Finding>) {
    let mut files = Vec::new();
    walk_files(root, &["target", ".git"], &mut files);
    for path in files {
        if path.file_name().and_then(|s| s.to_str()) != Some("Cargo.toml") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let rel = rel_display(root, &path);
        let mut in_dep_section = false;
        for (idx, raw_line) in text.lines().enumerate() {
            let line_no = idx + 1;
            let line = strip_toml_comment(raw_line).trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') && !line.starts_with("[[") {
                let hdr = line[1..line.len() - 1].trim();
                let segs: Vec<&str> = hdr.split('.').map(str::trim).collect();
                let is_dep_kind = |s: &str| {
                    matches!(
                        s,
                        "dependencies" | "dev-dependencies" | "build-dependencies"
                    )
                };
                in_dep_section = segs.last().is_some_and(|s| is_dep_kind(s))
                    || (segs.len() >= 2 && is_dep_kind(segs[segs.len() - 2]));
                if segs.len() >= 2 && is_dep_kind(segs[segs.len() - 2]) {
                    let dep = segs[segs.len() - 1].trim_matches('"').trim_matches('\'');
                    if FORBIDDEN_MOCK_CRATES.contains(&dep) {
                        findings.push(Finding {
                            rule: "forbidden-mock-crate",
                            path: rel.clone(),
                            line: line_no,
                            detail: format!("forbidden mocking crate `{dep}` declared in [{hdr}]"),
                        });
                    }
                }
                continue;
            }
            if !in_dep_section {
                continue;
            }
            if let Some((lhs, rhs)) = line.split_once('=') {
                let key = lhs.trim().trim_matches('"').trim_matches('\'');
                let first_key = key.split('.').next().unwrap_or(key).trim();
                if FORBIDDEN_MOCK_CRATES.contains(&first_key) {
                    findings.push(Finding {
                        rule: "forbidden-mock-crate",
                        path: rel.clone(),
                        line: line_no,
                        detail: format!("forbidden mocking crate `{first_key}` in manifest"),
                    });
                }
                for &m in FORBIDDEN_MOCK_CRATES {
                    if rhs.contains(&format!("\"{m}\"")) && rhs.contains("package") {
                        findings.push(Finding {
                            rule: "forbidden-mock-crate",
                            path: rel.clone(),
                            line: line_no,
                            detail: format!("forbidden mocking crate `{m}` aliased via package="),
                        });
                    }
                }
            }
        }
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let (mut in_dq, mut in_sq, mut esc) = (false, false, false);
    for (i, b) in line.bytes().enumerate() {
        if esc {
            esc = false;
            continue;
        }
        if in_dq {
            if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_dq = false;
            }
        } else if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
        } else if b == b'"' {
            in_dq = true;
        } else if b == b'\'' {
            in_sq = true;
        } else if b == b'#' {
            return &line[..i];
        }
    }
    line
}

// ============================================================================
// Rule 2: No #[ignore] without a non-empty reason string
// ============================================================================

fn check_bare_ignores(root: &Path, rs_files: &[PathBuf], findings: &mut Vec<Finding>) {
    for path in rs_files {
        let Ok(src) = fs::read_to_string(path) else {
            continue;
        };
        let stripped = strip_rust(&src, true);
        let bytes = stripped.as_bytes();
        let mut i = 0usize;
        while i + 2 < bytes.len() {
            if bytes[i] == b'#' && bytes[i + 1] == b'[' {
                let start = i;
                let mut j = i + 2;
                let mut depth = 1usize;
                while j < bytes.len() && depth > 0 {
                    if bytes[j] == b'[' {
                        depth += 1;
                    } else if bytes[j] == b']' {
                        depth -= 1;
                    }
                    j += 1;
                }
                let end = if depth == 0 {
                    j.saturating_sub(1)
                } else {
                    bytes.len()
                };
                let inner = stripped[start + 2..end].trim();
                if inner == "ignore" {
                    findings.push(Finding {
                        rule: "ignore-without-reason",
                        path: rel_display(root, path),
                        line: line_of_offset(&stripped, start),
                        detail:
                            "`#[ignore]` requires a non-empty reason string (`#[ignore = \"...\"]`)"
                                .to_owned(),
                    });
                } else if let Some(rest) = inner.strip_prefix("ignore") {
                    let r = rest.trim();
                    if let Some(val) = r.strip_prefix('=') {
                        let v = val.trim();
                        if v == "\"\"" || v.is_empty() {
                            findings.push(Finding {
                                rule: "ignore-without-reason",
                                path: rel_display(root, path),
                                line: line_of_offset(&stripped, start),
                                detail: "`#[ignore = \"\"]` has an empty reason string".to_owned(),
                            });
                        }
                    }
                }
                i = j;
                continue;
            }
            i += 1;
        }
    }
}

// ============================================================================
// Rules 3 & 4: Registry-bound test names & rows due <= current milestone
// ============================================================================

fn extract_fn_names(stripped: &str) -> Vec<(String, usize)> {
    let bytes = stripped.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 3 < bytes.len() {
        let prev_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
        if prev_ok && bytes[i] == b'f' && bytes[i + 1] == b'n' && bytes[i + 2].is_ascii_whitespace()
        {
            let fn_pos = i;
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let id_start = j;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            let id_end = j;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if id_end > id_start && j < bytes.len() && (bytes[j] == b'(' || bytes[j] == b'<') {
                out.push((
                    stripped[id_start..id_end].to_owned(),
                    line_of_offset(stripped, fn_pos),
                ));
            }
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

fn bound_id_from_fn(name: &str) -> Option<(&'static str, String)> {
    if let Some(rest) = name.strip_prefix("ka_") {
        let (digits, _) = rest.split_once('_')?;
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return Some(("ka", format!("KA-{digits}")));
        }
    } else if let Some(rest) = name.strip_prefix("cx_") {
        let (digits, _) = rest.split_once('_')?;
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return Some(("cx", format!("CX-{digits}")));
        }
    } else if let Some(rest) = name.strip_prefix("nc_") {
        let (digits, _) = rest.split_once('_')?;
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return Some(("nc", format!("NC-{digits}")));
        }
    } else if let Some(rest) = name.strip_prefix("mr_") {
        let (tok, _) = rest.split_once('_')?;
        if let Some(d) = tok.strip_prefix('c') {
            if !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()) {
                return Some(("mr", format!("MR-C{d}")));
            }
        } else if !tok.is_empty() && tok.bytes().all(|b| b.is_ascii_digit()) {
            return Some(("mr", format!("MR-{tok}")));
        }
    }
    None
}

fn parse_milestone(m: &str) -> Option<u32> {
    m.trim().strip_prefix('M')?.parse::<u32>().ok()
}

/// Files that define tier-runner entries and control callbacks:
/// - the tier binaries `crates/frob-conformance/tests/g*.rs`;
/// - the modules those binaries include with `#[path = "..."]`, directly or through another
///   included module (`g0_laws.rs` → `support/g0_table.rs` → `support/c01.rs`);
/// - the library modules under `crates/frob-conformance/src` that build or extend a
///   `TierTable` (`tiers/builtins.rs`, `status_accounting.rs`, …), or that add rows to the
///   `&mut Vec<Entry>` another module puts into one (`control_runner/admission/hand.rs`).
///
/// A support file that no tier binary reaches binds nothing.
fn runner_entry_sources(root: &Path) -> BTreeSet<PathBuf> {
    let mut sources = BTreeSet::new();
    let mut todo = Vec::new();
    if let Ok(rd) = fs::read_dir(root.join("crates/frob-conformance/tests")) {
        for p in rd.flatten().map(|e| e.path()) {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name.starts_with('g') && name.ends_with(".rs") {
                todo.push(p);
            }
        }
    }
    while let Some(p) = todo.pop() {
        // One spelling per file (`support/../g0/x.rs` is `g0/x.rs`), so each is read once.
        let p = fs::canonicalize(&p).unwrap_or(p);
        if !sources.insert(p.clone()) {
            continue;
        }
        let (Ok(src), Some(dir)) = (fs::read_to_string(&p), p.parent()) else {
            continue;
        };
        // rustc resolves `#[path]` from the directory of the file that contains it.
        todo.extend(src.lines().filter_map(|line| {
            line.trim()
                .strip_prefix("#[path = \"")
                .and_then(|r| r.strip_suffix("\"]"))
                .map(|rel| dir.join(rel))
        }));
    }
    let mut lib = Vec::new();
    walk_files(
        &root.join("crates/frob-conformance/src"),
        &["target"],
        &mut lib,
    );
    for p in lib {
        if p.extension().and_then(|s| s.to_str()) == Some("rs")
            && fs::read_to_string(&p).is_ok_and(|src| {
                let clean = strip_rust(&src, true);
                clean.contains("TierTable") || clean.contains("&mut Vec<Entry>")
            })
        {
            sources.insert(p);
        }
    }
    sources
}

fn collect_runner_entries(root: &Path) -> BTreeSet<String> {
    let mut entries = BTreeSet::new();
    for p in runner_entry_sources(root) {
        let Ok(src) = fs::read_to_string(&p) else {
            continue;
        };
        let clean = strip_rust(&src, false);
        for tok in
            clean.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == ':'))
        {
            // `ka:<id>` / `mr:<id>` is an entry id whatever the row's key looks like
            // (slugged rows such as `ka:bd042-ka-157@auditor` included).
            if let Some(id) = tok.strip_prefix("ka:").or_else(|| tok.strip_prefix("mr:")) {
                if !id.is_empty() {
                    entries.insert(id.to_owned());
                }
            } else if tok.starts_with("KA-")
                || tok.starts_with("CX-")
                || tok.starts_with("NC-")
                || tok.starts_with("MR-")
            {
                entries.insert(tok.to_owned());
            }
        }
    }
    entries
}

/// Gates carried by runner entries: the items of every `gates: &[...]` list in a runner
/// source, as string literals or `const NAME: &str = "GATE-..."` names (resolved in the
/// same file first, then in any runner source). With `controls.toml` present the tier
/// runner evaluates every registered control of each gate an entry touches, so a
/// runnable control of one of these gates runs with that entry.
fn collect_runner_gates(root: &Path) -> BTreeSet<String> {
    fn gate_consts(clean: &str) -> BTreeMap<String, String> {
        let mut consts = BTreeMap::new();
        for line in clean.lines() {
            let Some((_, rest)) = line.split_once("const ") else {
                continue;
            };
            let Some((name, value)) = rest.split_once(": &str =") else {
                continue;
            };
            let value = value.trim().trim_end_matches(';').trim();
            if let Some(gate) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'))
                && gate.starts_with("GATE-")
            {
                consts.insert(name.trim().to_owned(), gate.to_owned());
            }
        }
        consts
    }
    let mut files = Vec::new();
    let mut global = BTreeMap::new();
    for p in runner_entry_sources(root) {
        let Ok(src) = fs::read_to_string(&p) else {
            continue;
        };
        let clean = strip_rust(&src, false);
        let local = gate_consts(&clean);
        global.extend(local.clone());
        files.push((clean, local));
    }
    let mut gates = BTreeSet::new();
    for (clean, local) in &files {
        let mut rest = clean.as_str();
        while let Some(start) = rest.find("gates: &[") {
            rest = &rest[start + "gates: &[".len()..];
            let Some(end) = rest.find(']') else {
                break;
            };
            for item in rest[..end].split(',').map(str::trim) {
                if let Some(lit) = item.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
                    if lit.starts_with("GATE-") {
                        gates.insert(lit.to_owned());
                    }
                } else if let Some(gate) = local.get(item).or_else(|| global.get(item)) {
                    gates.insert(gate.clone());
                }
            }
            rest = &rest[end..];
        }
    }
    gates
}

fn check_registry_bindings(
    root: &Path,
    rs_files: &[PathBuf],
    current_milestone: &str,
    findings: &mut Vec<Finding>,
) {
    let ka = match KnownAnswers::load(root) {
        Ok((v, _)) => v,
        Err(e) => {
            findings.push(Finding {
                rule: "registry-load-error",
                path: registry::KNOWN_ANSWERS_PATH.into(),
                line: 0,
                detail: e.to_string(),
            });
            KnownAnswers::default()
        }
    };
    let ctrls = match Controls::load(root) {
        Ok((v, _)) => v,
        Err(e) => {
            findings.push(Finding {
                rule: "registry-load-error",
                path: registry::CONTROLS_PATH.into(),
                line: 0,
                detail: e.to_string(),
            });
            Controls::default()
        }
    };
    let rels = match Relations::load(root) {
        Ok((v, _)) => v,
        Err(e) => {
            findings.push(Finding {
                rule: "registry-load-error",
                path: registry::RELATIONS_PATH.into(),
                line: 0,
                detail: e.to_string(),
            });
            Relations::default()
        }
    };
    let cxs = match Counterexamples::load(root) {
        Ok((v, _)) => v,
        Err(e) => {
            findings.push(Finding {
                rule: "registry-load-error",
                path: registry::COUNTEREXAMPLES_PATH.into(),
                line: 0,
                detail: e.to_string(),
            });
            Counterexamples::default()
        }
    };

    let mut bound_ids = BTreeSet::new();
    let mut all_fn_names = BTreeSet::new();
    for path in rs_files {
        let Ok(src) = fs::read_to_string(path) else {
            continue;
        };
        let stripped = strip_rust(&src, true);
        let rel = rel_display(root, path);
        for (fname, line) in extract_fn_names(&stripped) {
            all_fn_names.insert(fname.clone());
            if let Some((kind, id)) = bound_id_from_fn(&fname) {
                let exists = match kind {
                    "ka" => ka.get(&id).is_some(),
                    "cx" => cxs.get(&id).is_some(),
                    "nc" => ctrls.get(&id).is_some(),
                    "mr" => rels.get(&id).is_some(),
                    _ => false,
                };
                if !exists {
                    findings.push(Finding {
                        rule: "unbound-registry-test-id",
                        path: rel.clone(),
                        line,
                        detail: format!(
                            "test `{fname}` references `{id}` which is absent from its registry"
                        ),
                    });
                }
                bound_ids.insert(id);
            }
        }
    }

    let Some(cur_m) = parse_milestone(current_milestone) else {
        return;
    };
    let runner_entries = collect_runner_entries(root);
    let is_due = |due: &str| parse_milestone(due).is_some_and(|m| m <= cur_m);

    for row in ka.all() {
        if !is_due(&row.due) {
            continue;
        }
        let key = if !row.id.is_empty() {
            row.id.as_str()
        } else {
            row.slug.as_str()
        };
        let slug_fn_prefix = format!("ka_{}_", row.slug.replace('-', "_"));
        let has_slug_fn =
            !row.slug.is_empty() && all_fn_names.iter().any(|f| f.starts_with(&slug_fn_prefix));
        if !bound_ids.contains(key) && !runner_entries.contains(key) && !has_slug_fn {
            findings.push(Finding {
                rule: "due-row-without-test",
                path: registry::KNOWN_ANSWERS_PATH.into(),
                line: 0,
                detail: format!("known-answer `{key}` due at {} (<= {current_milestone}) has no bound test or runner entry", row.due),
            });
        }
    }
    let runner_gates = collect_runner_gates(root);
    for c in ctrls.all() {
        if c.state != ControlState::Runnable {
            continue;
        }
        let gate_carried = c.gate.iter().any(|g| runner_gates.contains(g));
        if c.due.as_deref().is_some_and(is_due)
            && !bound_ids.contains(&c.id)
            && !runner_entries.contains(&c.id)
            && !gate_carried
        {
            findings.push(Finding {
                rule: "due-row-without-test",
                path: registry::CONTROLS_PATH.into(),
                line: 0,
                detail: format!(
                    "control `{}` due at {} has no bound test or runner entry",
                    c.id,
                    c.due.as_deref().unwrap_or("")
                ),
            });
        }
    }
    for r in rels.all() {
        if is_due(&r.due) && !bound_ids.contains(&r.id) && !runner_entries.contains(&r.id) {
            findings.push(Finding {
                rule: "due-row-without-test",
                path: registry::RELATIONS_PATH.into(),
                line: 0,
                detail: format!(
                    "relation `{}` due at {} has no bound test or runner entry",
                    r.id, r.due
                ),
            });
        }
    }
    for cx in cxs.all() {
        if cx.due.as_deref().is_some_and(is_due)
            && !bound_ids.contains(&cx.id)
            && !runner_entries.contains(&cx.id)
        {
            findings.push(Finding {
                rule: "due-row-without-test",
                path: registry::COUNTEREXAMPLES_PATH.into(),
                line: 0,
                detail: format!(
                    "counterexample `{}` due at {} has no bound test or runner entry",
                    cx.id,
                    cx.due.as_deref().unwrap_or("")
                ),
            });
        }
    }
}

// ============================================================================
// Rule 5: Fixture files carry a kind header (`synthetic`, `oracle`, `recorded`)
// ============================================================================

fn labels_its_fixture(label: &Path) -> bool {
    fs::read(label).is_ok_and(|bytes| parse_fixture_header(&bytes, label).is_ok())
}

/// A sidecar labels a fixture that cannot carry a header, as in `origin::lint_fixture_headers`.
fn has_labelling_sidecar(file: &Path) -> bool {
    let mut full = file.as_os_str().to_os_string();
    full.push(".sidecar.toml");
    labels_its_fixture(Path::new(&full)) || labels_its_fixture(&file.with_extension("sidecar.toml"))
}

/// A `PIN.txt` covers its directory: a vendored copy by `repo:` and `commit:`, files of our own by a
/// kind header.
fn has_valid_pin_ancestor(file: &Path, stop_at: &Path) -> bool {
    let mut cur = file.parent();
    while let Some(d) = cur {
        let pin = d.join("PIN.txt");
        if pin.is_file()
            && let Ok(txt) = fs::read_to_string(&pin)
            && ((txt.contains("repo:") && txt.contains("commit:")) || labels_its_fixture(&pin))
        {
            return true;
        }
        if d == stop_at {
            break;
        }
        cur = d.parent();
    }
    false
}

fn has_fixture_kind_header(content: &str) -> bool {
    let head: String = content
        .lines()
        .take(8)
        .collect::<Vec<_>>()
        .join("\n")
        .to_ascii_lowercase();
    if head.contains("\"synthetic\":true") || head.contains("\"synthetic\": true") {
        return true;
    }
    for kind in ["synthetic", "oracle", "recorded"] {
        if head.contains(&format!("# {kind}"))
            || head.contains(&format!("#{kind}"))
            || head.contains(&format!("// {kind}"))
            || head.contains(&format!("kind: {kind}"))
            || head.contains(&format!("kind:{kind}"))
            || head.contains(&format!("kind = \"{kind}\""))
            || head.contains(&format!("fixture: {kind}"))
            || head.contains(&format!("fixture_kind = \"{kind}\""))
            || head.contains(&format!("\"kind\":\"{kind}\""))
            || head.contains(&format!("\"kind\": \"{kind}\""))
            || head.contains(&format!("\"fixture_kind\":\"{kind}\""))
            || head.contains(&format!("\"fixture_kind\": \"{kind}\""))
            || head.contains(&format!("\"origin\":\"{kind}\""))
            || head.contains(&format!("\"origin\": \"{kind}\""))
        {
            return true;
        }
    }
    false
}

fn check_fixture_headers(root: &Path, findings: &mut Vec<Finding>) {
    let mut roots_to_scan = Vec::new();
    let top_fixtures = root.join("fixtures");
    if top_fixtures.is_dir() {
        roots_to_scan.push(top_fixtures);
    }
    if let Ok(rd) = fs::read_dir(root.join("crates")) {
        for entry in rd.flatten().map(|e| e.path()) {
            if !entry.is_dir() {
                continue;
            }
            for sub in ["fixtures", "tests/fixtures"] {
                let d = entry.join(sub);
                if d.is_dir() {
                    roots_to_scan.push(d);
                }
            }
        }
    }
    for fdir in roots_to_scan {
        let mut files = Vec::new();
        walk_files(&fdir, &[".git", "target"], &mut files);
        for f in files {
            let fname = f.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(fname, "README.md" | "LICENSE" | "PIN.txt" | ".gitkeep") {
                continue;
            }
            if has_valid_pin_ancestor(&f, &fdir) || has_labelling_sidecar(&f) {
                continue;
            }
            let Ok(txt) = fs::read_to_string(&f) else {
                continue;
            };
            if !has_fixture_kind_header(&txt) {
                findings.push(Finding {
                    rule: "fixture-missing-kind-header",
                    path: rel_display(root, &f),
                    line: 1,
                    detail: "fixture file must begin with a kind header (`synthetic`, `oracle`, or `recorded`)".to_owned(),
                });
            }
        }
    }
}

// ============================================================================
// Rule 6: Gate identifier printed with `pass` outside GateReport
// ============================================================================

fn contains_gate_id(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i + 8 < bytes.len() {
        if &bytes[i..i + 5] == b"GATE-" {
            let mut j = i + 5;
            let area_start = j;
            while j < bytes.len() && (bytes[j].is_ascii_uppercase() || bytes[j].is_ascii_digit()) {
                j += 1;
            }
            if j > area_start
                && j + 1 < bytes.len()
                && bytes[j] == b'-'
                && bytes[j + 1].is_ascii_digit()
            {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn contains_word_pass(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut i = 0usize;
    while i + 4 <= bytes.len() {
        if &bytes[i..i + 4] == b"pass" {
            let left_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let right_ok = i + 4 == bytes.len()
                || !(bytes[i + 4].is_ascii_alphanumeric() || bytes[i + 4] == b'_');
            if left_ok && right_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn check_gate_pass_prints(root: &Path, rs_files: &[PathBuf], findings: &mut Vec<Finding>) {
    const MACROS: &[&str] = &[
        "println!(",
        "print!(",
        "eprintln!(",
        "eprint!(",
        "writeln!(",
        "write!(",
    ];
    for path in rs_files {
        let rel = rel_display(root, path);
        if rel == "crates/frob-core/src/testkit/gate.rs" {
            continue;
        }
        let Ok(src) = fs::read_to_string(path) else {
            continue;
        };
        let clean = strip_rust(&src, false);
        let bytes = clean.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            // Skip top-level string literals so macro keywords inside strings are ignored.
            if bytes[i] == b'"' {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'"' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
            let mut matched_len = None;
            let prev_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            if prev_ok {
                for &mac in MACROS {
                    if bytes[i..].starts_with(mac.as_bytes()) {
                        matched_len = Some(mac.len());
                        break;
                    }
                }
            }
            if let Some(mlen) = matched_len {
                let open = i + mlen - 1;
                let mut j = open + 1;
                let mut depth = 1usize;
                let mut in_str = false;
                let mut esc = false;
                while j < bytes.len() && depth > 0 {
                    if in_str {
                        if esc {
                            esc = false;
                        } else if bytes[j] == b'\\' {
                            esc = true;
                        } else if bytes[j] == b'"' {
                            in_str = false;
                        }
                    } else if bytes[j] == b'"' {
                        in_str = true;
                    } else if bytes[j] == b'(' {
                        depth += 1;
                    } else if bytes[j] == b')' {
                        depth -= 1;
                    }
                    j += 1;
                }
                let body_end = if depth == 0 {
                    j.saturating_sub(1)
                } else {
                    bytes.len()
                };
                let call_body = &clean[open + 1..body_end];
                if contains_gate_id(call_body) && contains_word_pass(call_body) {
                    findings.push(Finding {
                        rule: "gate-pass-outside-gate-report",
                        path: rel.clone(),
                        line: line_of_offset(&clean, i),
                        detail: "gate identifier printed with `pass` outside `GateReport`"
                            .to_owned(),
                    });
                }
                i = j;
                continue;
            }
            i += 1;
        }
    }
}

// ============================================================================
// Rule 7: No second physical copy of any registry
// ============================================================================

fn row_ids(path: &Path) -> BTreeSet<String> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            l.strip_prefix("id = ")
                .or_else(|| l.strip_prefix("slug = "))
        })
        .map(|v| v.trim().trim_matches('"').to_owned())
        .filter(|v| !v.is_empty())
        .collect()
}

/// Rows staged below the registry directory until their ids are issued are not a second copy: none
/// of their ids or slugs is in the registry of the same name yet.
fn is_staged_registry_part(root: &Path, path: &Path, rel: &str) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    let registry = root.join("crates/frob-conformance/registry").join(name);
    let staged = row_ids(path);
    rel.starts_with("crates/frob-conformance/registry/")
        && registry.is_file()
        && !staged.is_empty()
        && staged.is_disjoint(&row_ids(&registry))
}

fn check_duplicate_registries(root: &Path, findings: &mut Vec<Finding>) {
    let canonical: BTreeSet<&str> = [
        registry::KNOWN_ANSWERS_PATH,
        registry::CONTROLS_PATH,
        registry::RELATIONS_PATH,
        registry::COUNTEREXAMPLES_PATH,
    ]
    .into_iter()
    .collect();

    let mut files = Vec::new();
    walk_files(
        root,
        &["target", ".git", "planning", "docs", "toml-test"],
        &mut files,
    );
    for p in files {
        let rel = rel_display(root, &p);
        if !rel.ends_with(".toml") || canonical.contains(rel.as_str()) {
            continue;
        }
        let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let parent_dir = p
            .parent()
            .and_then(|d| d.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let is_dup_name = fname.starts_with("known_answers")
            || fname.starts_with("known-answers")
            || fname.starts_with("negative_controls")
            || fname.starts_with("negative-controls")
            || fname == "controls.toml"
            || fname == "relations.toml"
            || fname == "counterexamples.toml";
        let is_dup_dir = matches!(
            parent_dir,
            "known_answers"
                | "known-answers"
                | "negative_controls"
                | "negative-controls"
                | "controls"
                | "relations"
                | "counterexamples"
        );
        if (is_dup_name || is_dup_dir) && !is_staged_registry_part(root, &p, &rel) {
            findings.push(Finding {
                rule: "duplicate-registry-copy",
                path: rel,
                line: 0,
                detail: "second physical registry copy outside `crates/frob-conformance/registry/`"
                    .to_owned(),
            });
        }
    }
}

// ============================================================================
// Rule 8: Evidence line kind=gate status=pass requires caught control line
// ============================================================================

fn check_evidence_streams(root: &Path, findings: &mut Vec<Finding>) {
    let mut dirs = Vec::new();
    for rel in ["target/test-evidence", "evidence"] {
        let d = root.join(rel);
        if d.is_dir() {
            dirs.push(d);
        }
    }
    for dir in dirs {
        let mut files = Vec::new();
        walk_files(&dir, &[".git"], &mut files);
        for f in files {
            if f.extension().and_then(|s| s.to_str()) != Some("ndjson") {
                continue;
            }
            let Ok(txt) = fs::read_to_string(&f) else {
                continue;
            };
            let rel = rel_display(root, &f);
            let mut caught_gates = BTreeSet::new();
            let mut caught_tests = BTreeSet::new();
            let mut pass_gates: Vec<(usize, String, String)> = Vec::new();

            for (idx, line) in txt.lines().enumerate() {
                if line.trim().is_empty() {
                    continue;
                }
                let Ok(val) = json::parse_strict(line) else {
                    continue;
                };
                if val.get("schema").and_then(JsonValue::as_str) != Some("frob.testevidence/1") {
                    continue;
                }
                let kind = val.get("kind").and_then(JsonValue::as_str).unwrap_or("");
                let status = val.get("status").and_then(JsonValue::as_str).unwrap_or("");
                let id = val.get("id").and_then(JsonValue::as_str).unwrap_or("");
                let test = val.get("test").and_then(JsonValue::as_str).unwrap_or("");
                let expected = val
                    .get("expected")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                let planted = val
                    .get("planted")
                    .and_then(JsonValue::as_str)
                    .filter(|s| !s.is_empty());
                if let Some(defect) = planted
                    && status == "pass"
                    && matches!(kind, "gate" | "ka" | "law" | "inv" | "po" | "det" | "mr")
                {
                    findings.push(Finding {
                        rule: "planted-defect-evidence-pass",
                        path: rel.clone(),
                        line: idx + 1,
                        detail: format!(
                            "evidence line reports `kind: {kind}, status: pass` for `{id}` while planted defect `{defect}` was active"
                        ),
                    });
                    continue;
                }
                if kind == "nc" && status == "caught" {
                    if !expected.is_empty() {
                        caught_gates.insert(expected.to_owned());
                    }
                    if !test.is_empty() {
                        caught_tests.insert(test.to_owned());
                    }
                } else if kind == "gate" && status == "pass" {
                    pass_gates.push((idx + 1, id.to_owned(), test.to_owned()));
                }
            }
            for (line_no, gate_id, test_name) in pass_gates {
                let matched = caught_gates.contains(&gate_id)
                    || (!test_name.is_empty() && caught_tests.contains(&test_name));
                if !matched {
                    findings.push(Finding {
                        rule: "gate-pass-evidence-without-caught",
                        path: rel.clone(),
                        line: line_no,
                        detail: format!("evidence line reports `kind: gate, status: pass` for `{gate_id}` without a matching `caught` control line"),
                    });
                }
            }
        }
    }
}

fn run_lint(root: &Path, current_milestone: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut rs_files = Vec::new();
    let crates_dir = root.join("crates");
    if crates_dir.is_dir() {
        walk_files(&crates_dir, &["target", ".git"], &mut rs_files);
        rs_files.retain(|p| p.extension().and_then(|s| s.to_str()) == Some("rs"));
    }

    check_forbidden_mocks(root, &mut findings);
    check_bare_ignores(root, &rs_files, &mut findings);
    check_registry_bindings(root, &rs_files, current_milestone, &mut findings);
    check_fixture_headers(root, &mut findings);
    check_gate_pass_prints(root, &rs_files, &mut findings);
    check_duplicate_registries(root, &mut findings);
    check_evidence_streams(root, &mut findings);
    findings
}

// ============================================================================
// Tests: clean workspace + all 8 planted violations (STD-TEST §9)
// ============================================================================

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_ws(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let n = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base.join("frob-BronzePelican").join(format!(
        "std-test-lint-{label}-{ts}-{}-{n}",
        std::process::id()
    ));
    fs::create_dir_all(dir.join("crates/demo/src")).expect("create scratch ws");
    fs::write(
        dir.join("franken-stack.lock"),
        "schema = \"frob.stack/1\"\n",
    )
    .expect("write lock");
    fs::write(
        dir.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\"]\n",
    )
    .expect("write ws Cargo.toml");
    fs::write(
        dir.join("crates/demo/Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.0.1\"\nedition = \"2024\"\n",
    )
    .expect("write crate Cargo.toml");
    fs::write(
        dir.join("crates/demo/src/lib.rs"),
        "pub fn ok() -> u64 { 1 }\n",
    )
    .expect("write lib.rs");
    dir
}

/// The due row that a finding of rule 4 names.
fn due_row(finding: &Finding) -> Option<&str> {
    (finding.rule == "due-row-without-test").then(|| finding.detail.split('`').nth(1))?
}

/// Splits the findings into those that count and the waiting rows still without a test. A waiting
/// row that has one is a finding of its own, so the list cannot outlive its reason.
fn split_waiting(findings: Vec<Finding>) -> (Vec<Finding>, Vec<&'static str>) {
    let (mut counted, mut waiting) = (Vec::new(), Vec::new());
    for f in findings {
        match WAITING_ROWS.iter().find(|(id, _)| due_row(&f) == Some(*id)) {
            Some((id, _)) => waiting.push(*id),
            None => counted.push(f),
        }
    }
    for (id, bead) in WAITING_ROWS.iter().filter(|(id, _)| !waiting.contains(id)) {
        counted.push(Finding {
            rule: "waiting-row-has-test",
            path: "crates/frob-conformance/tests/std_test_lint.rs".into(),
            line: 0,
            detail: format!("`{id}` no longer waits for {bead}: remove it from WAITING_ROWS"),
        });
    }
    (counted, waiting)
}

fn lint_this_workspace() -> (PathBuf, Vec<Finding>, Vec<&'static str>) {
    let root = env::var_os("FROB_STD_TEST_LINT_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| registry::root().expect("workspace root"));
    let milestone = env::var("FROB_STD_TEST_LINT_MILESTONE").unwrap_or_else(|_| "M0".to_owned());
    let (findings, waiting) = split_waiting(run_lint(&root, &milestone));
    (root, findings, waiting)
}

/// Known failure until the Beads of `WAITING_ROWS` have landed.
#[test]
fn due_rows_have_tests() {
    let (_, _, waiting) = lint_this_workspace();
    assert!(
        waiting.is_empty(),
        "due rows without a test: {waiting:?}, see {WAITING_ROWS:?}"
    );
}

#[test]
fn waiting_rows_excuse_nothing_else() {
    let due = |id: &str| Finding {
        rule: "due-row-without-test",
        path: String::new(),
        line: 0,
        detail: format!("known-answer `{id}` due at M0 (<= M0) has no bound test or runner entry"),
    };
    let all: Vec<_> = WAITING_ROWS.iter().map(|(id, _)| due(id)).collect();
    let (counted, waiting) = split_waiting(all.clone());
    assert!(
        counted.is_empty() && waiting.len() == WAITING_ROWS.len(),
        "{counted:?}"
    );

    // Another due row counts, and so does a waiting row that has a test.
    let (counted, _) = split_waiting(all.iter().cloned().chain([due("KA-001")]).collect());
    assert_eq!(counted, [due("KA-001")]);
    let (counted, _) = split_waiting(all[1..].to_vec());
    assert_eq!(
        counted.iter().map(|f| f.rule).collect::<Vec<_>>(),
        ["waiting-row-has-test"]
    );
    // A waiting id under another rule is not excused.
    let other = Finding {
        rule: "unbound-registry-test-id",
        ..due(WAITING_ROWS[0].0)
    };
    let (counted, _) = split_waiting(all.into_iter().chain([other.clone()]).collect());
    assert_eq!(counted, [other]);
}

#[test]
fn lint_workspace_clean() {
    let (root, findings, _) = lint_this_workspace();
    assert!(
        findings.is_empty(),
        "std_test_lint found {} violation(s) in {}:\n{}",
        findings.len(),
        root.display(),
        findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn lint_catches_forbidden_mock_crate() {
    let ws = scratch_ws("mock");
    fs::write(
        ws.join("crates/demo/Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.0.1\"\nedition = \"2024\"\n[dev-dependencies]\nmockall = \"0.13\"\n",
    )
    .expect("write");
    let findings = run_lint(&ws, "M0");
    assert!(
        findings.iter().any(|f| f.rule == "forbidden-mock-crate"),
        "expected forbidden-mock-crate, got {findings:?}"
    );
}

#[test]
fn lint_catches_ignore_without_reason() {
    let ws = scratch_ws("ignore");
    fs::create_dir_all(ws.join("crates/demo/tests")).expect("mkdir");
    fs::write(
        ws.join("crates/demo/tests/t.rs"),
        "#[test]\n#[ignore]\nfn bare() {}\n",
    )
    .expect("write");
    let findings = run_lint(&ws, "M0");
    assert!(
        findings.iter().any(|f| f.rule == "ignore-without-reason"),
        "expected ignore-without-reason, got {findings:?}"
    );
}

#[test]
fn lint_catches_unbound_registry_test_id() {
    let ws = scratch_ws("unbound");
    fs::create_dir_all(ws.join("crates/demo/tests")).expect("mkdir");
    fs::write(
        ws.join("crates/demo/tests/t.rs"),
        "#[test]\nfn ka_999_unknown() {}\n",
    )
    .expect("write");
    let findings = run_lint(&ws, "M0");
    assert!(
        findings
            .iter()
            .any(|f| f.rule == "unbound-registry-test-id"),
        "expected unbound-registry-test-id, got {findings:?}"
    );
}

#[test]
fn lint_catches_due_row_without_test() {
    let ws = scratch_ws("due-row");
    fs::create_dir_all(ws.join("crates/frob-conformance/registry")).expect("mkdir");
    fs::write(
        ws.join(registry::KNOWN_ANSWERS_PATH),
        "schema = \"frob.gauntlet.known-answers/1\"\n\
         [[ka]]\nid = \"KA-001\"\nsection = \"§1\"\nfixture = \"f\"\ncase = \"c\"\n\
         truth = { kind = \"int\", value = 1 }\ntolerance = { kind = \"exact\" }\n\
         tier = \"G1\"\nsites = [\"host\"]\ncontrol = { text = \"m\", nc = [\"NC-0001\"] }\n\
         derivation = \"d.md\"\nlabel = \"DESIGN\"\ndue = \"M0\"\n",
    )
    .expect("write");
    let findings = run_lint(&ws, "M0");
    assert!(
        findings.iter().any(|f| f.rule == "due-row-without-test"),
        "expected due-row-without-test, got {findings:?}"
    );
}

#[test]
fn runner_entries_follow_tier_includes_and_lib_tables() {
    let ws = scratch_ws("runner-entries");
    let tests = ws.join("crates/frob-conformance/tests");
    let src = ws.join("crates/frob-conformance/src");
    fs::create_dir_all(tests.join("support")).expect("mkdir tests/support");
    fs::create_dir_all(src.join("tiers")).expect("mkdir src/tiers");
    fs::write(
        tests.join("g9_demo.rs"),
        "#[path = \"support/bound.rs\"]\nmod bound;\nfn main() {}\n",
    )
    .expect("write tier binary");
    fs::write(
        tests.join("support/bound.rs"),
        "#[path = \"nested.rs\"]\nmod nested;\npub const ENTRY: &str = \"ka:KA-901@host\";\n",
    )
    .expect("write included support");
    fs::write(
        tests.join("support/nested.rs"),
        "#[path = \"../g9/deep.rs\"]\nmod deep;\npub const ENTRY: &str = \"ka:KA-906@host\";\n",
    )
    .expect("write support included by support");
    fs::create_dir_all(tests.join("g9")).expect("mkdir tests/g9");
    fs::write(
        tests.join("g9/deep.rs"),
        "pub const ENTRY: &str = \"ka:KA-907@host\";\n",
    )
    .expect("write module two includes below the binary");
    fs::write(
        tests.join("support/orphan.rs"),
        "pub const ENTRY: &str = \"ka:KA-902@host\";\n",
    )
    .expect("write orphan support");
    fs::write(
        src.join("tiers/table.rs"),
        "pub fn extend(t: TierTable) -> TierTable { let _ = (\"ka:bd042-ka-903@auditor\", \"NC-0904\"); t }\n",
    )
    .expect("write lib table");
    fs::write(
        src.join("tiers/rows.rs"),
        "pub fn extend(rows: &mut Vec<Entry>) { rows.push(Entry { controls: &[\"NC-0908\"], ..x() }) }\n",
    )
    .expect("write lib rows");
    fs::write(src.join("notes.rs"), "pub const NOTE: &str = \"KA-905\";\n")
        .expect("write unrelated lib file");
    let entries = collect_runner_entries(&ws);
    for bound in [
        "KA-901",
        "bd042-ka-903",
        "NC-0904",
        "KA-906",
        "KA-907",
        "NC-0908",
    ] {
        assert!(
            entries.contains(bound),
            "{bound} must count as bound: {entries:?}"
        );
    }
    for unbound in ["KA-902", "KA-905"] {
        assert!(
            !entries.contains(unbound),
            "{unbound} must not count as bound: {entries:?}"
        );
    }
}

#[test]
fn runner_gates_resolve_literals_and_consts() {
    let ws = scratch_ws("runner-gates");
    let tests = ws.join("crates/frob-conformance/tests");
    let src = ws.join("crates/frob-conformance/src");
    fs::create_dir_all(tests.join("support")).expect("mkdir tests/support");
    fs::create_dir_all(&src).expect("mkdir src");
    fs::write(
        tests.join("g9_demo.rs"),
        "#[path = \"support/law.rs\"]\nmod law;\nconst GATE: &str = \"GATE-DEMO-02\";\n\
         fn e() { let _ = Entry { gates: &[GATE, \"GATE-DEMO-03\"], ..x() }; }\n",
    )
    .expect("write tier binary");
    fs::write(
        tests.join("support/law.rs"),
        "const IDENTITY: &str = \"GATE-DEMO-01\";\n\
         // gates: &[\"GATE-DEMO-08\"] in a comment does not count\n\
         fn e() { let _ = Entry { gates: &[IDENTITY], ..x() }; }\n",
    )
    .expect("write included support");
    fs::write(
        src.join("table.rs"),
        "pub const SHARED: &str = \"GATE-DEMO-04\";\n\
         pub fn extend(t: TierTable) -> TierTable { let _ = Entry { gates: &[], ..x() }; t }\n",
    )
    .expect("write lib table");
    fs::write(
        tests.join("support/orphan.rs"),
        "fn e() { let _ = Entry { gates: &[\"GATE-DEMO-05\"], ..x() }; }\n",
    )
    .expect("write orphan support");
    fs::write(
        src.join("notes.rs"),
        "pub const NOTE: &str = \"GATE-DEMO-06\";\nfn f() { let _ = S { gates: &[NOTE] }; }\n",
    )
    .expect("write unrelated lib file");
    let gates = collect_runner_gates(&ws);
    let expected: BTreeSet<String> = ["GATE-DEMO-01", "GATE-DEMO-02", "GATE-DEMO-03"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(gates, expected);
}

#[test]
fn lint_catches_fixture_missing_kind_header() {
    let ws = scratch_ws("fixture-header");
    fs::create_dir_all(ws.join("fixtures")).expect("mkdir");
    fs::write(ws.join("fixtures/good.toml"), "# synthetic\nvalue = 1\n").expect("write good");
    fs::write(
        ws.join("fixtures/good_json_bool.fbot"),
        "{\n  \"schema\": \"frob.design/1\",\n  \"synthetic\": true\n}\n",
    )
    .expect("write good json bool");
    fs::write(
        ws.join("fixtures/good_json_origin.json"),
        "{\n  \"origin\": \"synthetic\",\n  \"cases\": []\n}\n",
    )
    .expect("write good json origin");
    fs::write(
        ws.join("fixtures/bad_json_false.fbot"),
        "{\n  \"schema\": \"frob.design/1\",\n  \"synthetic\": false\n}\n",
    )
    .expect("write bad json false");
    fs::write(ws.join("fixtures/bad.toml"), "value = 42\n").expect("write bad");
    let findings = run_lint(&ws, "M0");
    assert!(
        findings
            .iter()
            .any(|f| f.rule == "fixture-missing-kind-header" && f.path.ends_with("bad.toml")),
        "got {findings:?}"
    );
    assert!(
        findings
            .iter()
            .any(|f| f.rule == "fixture-missing-kind-header"
                && f.path.ends_with("bad_json_false.fbot")),
        "got {findings:?}"
    );
    assert!(
        !findings.iter().any(|f| f.path.ends_with("good.toml")),
        "good fixture must not be flagged: {findings:?}"
    );
    assert!(
        !findings
            .iter()
            .any(|f| f.path.ends_with("good_json_bool.fbot")),
        "json synthetic:true fixture must not be flagged: {findings:?}"
    );
    assert!(
        !findings
            .iter()
            .any(|f| f.path.ends_with("good_json_origin.json")),
        "json origin:synthetic fixture must not be flagged: {findings:?}"
    );
}

#[test]
fn a_label_beside_a_fixture_covers_only_its_own_files() {
    let ws = scratch_ws("fixture-label");
    let dir = ws.join("fixtures");
    fs::create_dir_all(dir.join("pinned/deep")).expect("mkdir");
    fs::create_dir_all(dir.join("unlabelled")).expect("mkdir");
    for (name, text) in [
        ("a.json", "{}\n"),
        ("a.sidecar.toml", "# synthetic: made for this test\n"),
        ("b.json", "{}\n"),
        ("b.json.sidecar.toml", "# recorded: captured output\n"),
        ("alone.json", "{}\n"),
        ("pinned/PIN.txt", "# recorded: captured output\n"),
        ("pinned/deep/c.json", "{}\n"),
        ("unlabelled/PIN.txt", "these files are fine\n"),
        ("unlabelled/d.json", "{}\n"),
    ] {
        fs::write(dir.join(name), text).expect("write");
    }
    let mut flagged: Vec<_> = run_lint(&ws, "M0")
        .into_iter()
        .filter(|f| f.rule == "fixture-missing-kind-header")
        .map(|f| f.path)
        .collect();
    flagged.sort();
    assert_eq!(
        flagged,
        ["fixtures/alone.json", "fixtures/unlabelled/d.json"]
    );
}

#[test]
fn lint_catches_gate_pass_outside_gate_report() {
    let ws = scratch_ws("gate-pass");
    fs::create_dir_all(ws.join("crates/demo/tests")).expect("mkdir");
    let planted = format!(
        "#[test]\nfn forge() {{\n    println!(\"{}-GAUNT-01: {}\");\n}}\n",
        "GATE", "pass"
    );
    fs::write(ws.join("crates/demo/tests/forge.rs"), planted).expect("write");
    let findings = run_lint(&ws, "M0");
    assert!(
        findings
            .iter()
            .any(|f| f.rule == "gate-pass-outside-gate-report"),
        "got {findings:?}"
    );
}

#[test]
fn lint_catches_duplicate_registry_copy() {
    let ws = scratch_ws("dup-reg");
    fs::create_dir_all(ws.join("crates/frob-conformance/registry")).expect("mkdir");
    fs::create_dir_all(ws.join("registries")).expect("mkdir");
    fs::write(
        ws.join(registry::KNOWN_ANSWERS_PATH),
        "schema = \"frob.gauntlet.known-answers/1\"\n",
    )
    .expect("write");
    fs::write(
        ws.join("registries/known_answers.toml"),
        "schema = \"frob.gauntlet.known-answers/1\"\n",
    )
    .expect("write");
    let findings = run_lint(&ws, "M0");
    assert!(
        findings.iter().any(|f| f.rule == "duplicate-registry-copy"),
        "got {findings:?}"
    );
}

#[test]
fn staged_rows_are_a_copy_once_they_are_issued() {
    let ws = scratch_ws("staged-reg");
    let registry = ws.join("crates/frob-conformance/registry");
    fs::create_dir_all(registry.join("marrow")).expect("mkdir");
    fs::create_dir_all(ws.join("registries")).expect("mkdir");
    let row = |id: &str, slug: &str| format!("[[cx]]\nid = \"{id}\"\nslug = \"{slug}\"\n");
    let copies = || {
        let mut found = Vec::new();
        check_duplicate_registries(&ws, &mut found);
        let mut paths: Vec<_> = found.into_iter().map(|f| f.path).collect();
        paths.sort();
        paths
    };
    let staged = "crates/frob-conformance/registry/marrow/counterexamples.toml";
    let elsewhere = "registries/counterexamples.toml";
    fs::write(
        registry.join("counterexamples.toml"),
        row("CX-001", "other"),
    )
    .expect("write");
    fs::write(ws.join(staged), row("turns", "turns")).expect("write");
    assert!(copies().is_empty(), "{:?}", copies());

    // The same rows outside the registry directory are a copy.
    fs::write(ws.join(elsewhere), row("turns", "turns")).expect("write");
    assert_eq!(copies(), [elsewhere]);
    // So is the staged part once its row is issued, or when it holds no row at all.
    fs::write(
        registry.join("counterexamples.toml"),
        row("CX-125", "turns"),
    )
    .expect("write");
    assert_eq!(copies(), [staged, elsewhere]);
    fs::write(ws.join(staged), "").expect("write");
    assert_eq!(copies(), [staged, elsewhere]);
}

#[test]
fn lint_catches_gate_pass_evidence_without_caught_control() {
    let ws = scratch_ws("evidence-no-caught");
    fs::create_dir_all(ws.join("target/test-evidence")).expect("mkdir");
    let bad_line = "{\"schema\":\"frob.testevidence/1\",\"ts\":\"2026-11-24T00:00:00.000Z\",\"crate\":\"demo\",\"test\":\"t1\",\"kind\":\"gate\",\"id\":\"GATE-GAUNT-01\",\"status\":\"pass\",\"reason\":null,\"observed\":\"0\",\"expected\":\"0\",\"tolerance\":null,\"unit\":null,\"tier\":\"G0\",\"site\":\"host\",\"seed\":0,\"determinism\":\"D0\",\"synthetic\":true}\n";
    fs::write(ws.join("target/test-evidence/demo.ndjson"), bad_line).expect("write");
    let findings = run_lint(&ws, "M0");
    assert!(
        findings
            .iter()
            .any(|f| f.rule == "gate-pass-evidence-without-caught"),
        "got {findings:?}"
    );

    // Positive control: adding a matching caught NC line clears the finding.
    let good_ws = scratch_ws("evidence-with-caught");
    fs::create_dir_all(good_ws.join("target/test-evidence")).expect("mkdir");
    let caught_line = "{\"schema\":\"frob.testevidence/1\",\"ts\":\"2026-11-24T00:00:00.000Z\",\"crate\":\"demo\",\"test\":\"t1\",\"kind\":\"nc\",\"id\":\"NC-0412\",\"status\":\"caught\",\"reason\":null,\"observed\":null,\"expected\":\"GATE-GAUNT-01\",\"tolerance\":null,\"unit\":null,\"tier\":null,\"site\":null,\"seed\":0,\"determinism\":null,\"synthetic\":false}\n";
    fs::write(
        good_ws.join("target/test-evidence/demo.ndjson"),
        format!("{caught_line}{bad_line}"),
    )
    .expect("write");
    let good_findings = run_lint(&good_ws, "M0");
    assert!(
        good_findings.is_empty(),
        "evidence with caught control must pass: {good_findings:?}"
    );
}

#[test]
fn lint_handles_multibyte_utf8_chars() {
    let ws = scratch_ws("utf8");
    fs::create_dir_all(ws.join("crates/demo/tests")).expect("mkdir");
    fs::write(
        ws.join("crates/demo/tests/utf8.rs"),
        "#[test]\nfn utf8_probe() {\n    let pm: char = '±';\n    let raw = r#\"±1e-6 §13 ×2\"#;\n    println!(\"{pm} {raw}\");\n}\n",
    )
    .expect("write");
    let findings = run_lint(&ws, "M0");
    assert!(
        findings.is_empty(),
        "multi-byte UTF-8 must not panic or false-positive: {findings:?}"
    );
}

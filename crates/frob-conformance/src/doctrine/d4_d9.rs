#![deny(unsafe_code)]

//! Doctrine rules D-4 (structure is a test oracle: statements become tests and
//! metamorphic relations) and D-9 (a plausible shortcut ships with its
//! counterexample: counterexamples become permanent negative controls)
//! (`N10a-05`, §9 D-4, §9 D-9, `GATE-GAUNT-01`, `GATE-GAUNT-03`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr printing (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt::{self, Write as _};
use std::fs;
use std::path::Path;

use frob_core::evidence::DetClass;
use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Value};
use frob_core::stack::{BUILD_IDENTITY_MODE, BUILT_UNDER};
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Control, ControlState, Controls, Counterexamples, RELATIONS_PATH,
    RelationRow, Relations,
};

use crate::compendium::rat::{Rat, r, ri};
use crate::constructions::{
    ConstructionRegister, ConstructionRow, ConstructionStatus, detect_current_milestone,
    detect_exited_milestones, load_constructions,
};
use crate::controls::CONTROLS_PATH;
use crate::counterexamples::{SeedFindings, SeedMap};
use crate::gates_v0::{GateRegistry, parse_milestone_num};
use crate::tiers::receipt::{
    GAUNTLET_RECEIPT_SCHEMA, GauntletReceipt, ReceiptCounts, ReceiptEntry, ReceiptError,
    ReceiptMeasured, write_receipt,
};
use crate::tiers::{Site, Tier};

/// Workspace-relative path of the architecture decision register (`registries/decisions.toml`).
pub const DECISIONS_PATH: &str = "registries/decisions.toml";

/// Optional env var supplying `MR-ID=M<n>` overrides for pinned-relation grace-rule tests.
pub const PINNED_DUE_ENV: &str = "FROB_D4_PINNED_DUE";

/// Optional env var supplying a baseline `counterexamples.toml` path for append-only diff checks.
pub const BASELINE_CX_ENV: &str = "FROB_D4_D9_BASELINE_CX";

/// Typed finding reason emitted by D-4 and D-9 doctrine checks (`N10a-05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum D4D9Reason {
    // D-4
    D4StatementTestMissing,
    D4StatementControlMissing,
    D4StatementControlUncaught,
    D4StructureMissingRelation,
    D4PinnedRelationMissing,
    D4RelationMissingMutation,
    D4PinnedRelationWrongSource,
    D4InvalidGeneratedFrom,
    // D-9
    D9CounterexampleWithoutControl,
    D9ControlWithoutGate,
    D9ControlUncaught,
    D9NonNumericCounterexample,
    D9ForbidsShortcutMissingCx,
    D9RenumberedCx,
}

impl D4D9Reason {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::D4StatementTestMissing => "d4.statement-test-missing",
            Self::D4StatementControlMissing => "d4.statement-control-missing",
            Self::D4StatementControlUncaught => "d4.statement-control-uncaught",
            Self::D4StructureMissingRelation => "d4.structure-missing-relation",
            Self::D4PinnedRelationMissing => "d4.pinned-relation-missing",
            Self::D4RelationMissingMutation => "d4.relation-missing-mutation",
            Self::D4PinnedRelationWrongSource => "d4.pinned-relation-wrong-source",
            Self::D4InvalidGeneratedFrom => "d4.invalid-generated-from",
            Self::D9CounterexampleWithoutControl => "d9.counterexample-without-control",
            Self::D9ControlWithoutGate => "d9.control-without-gate",
            Self::D9ControlUncaught => "d9.control-uncaught",
            Self::D9NonNumericCounterexample => "d9.non-numeric-counterexample",
            Self::D9ForbidsShortcutMissingCx => "d9.forbids-shortcut-missing-cx",
            Self::D9RenumberedCx => "d9.renumbered-cx",
        }
    }
}

impl fmt::Display for D4D9Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One typed finding emitted by a D-4 or D-9 doctrine check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct D4D9Finding {
    pub subject: String,
    pub field: String,
    pub reason: D4D9Reason,
    pub detail: String,
}

impl fmt::Display for D4D9Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] {} ({}): {}",
            self.reason, self.subject, self.field, self.detail
        )
    }
}

// ============================================================================
// 1. Pinned D-4 Relations & Named D-9 Examples Tables (`N10a-05`)
// ============================================================================

/// One of the eleven metamorphic relations pinned to constructions C-01..C-15 (`N10a-05` D-4 §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinnedRelationSpec {
    pub id: &'static str,
    pub construction: &'static str,
    pub owner_bead: &'static str,
    pub default_due: u32,
}

/// The eleven relations pinned to the first fifteen constructions (`N10a-05` D-4 §3 table).
pub const PINNED_RELATIONS: &[PinnedRelationSpec] = &[
    PinnedRelationSpec {
        id: "MR-C01",
        construction: "C-09",
        owner_bead: "N38a-15",
        default_due: 2,
    },
    PinnedRelationSpec {
        id: "MR-C02",
        construction: "C-09",
        owner_bead: "N38a-15",
        default_due: 2,
    },
    PinnedRelationSpec {
        id: "MR-C03",
        construction: "C-02",
        owner_bead: "N38a-15",
        default_due: 2,
    },
    PinnedRelationSpec {
        id: "MR-C04",
        construction: "C-14",
        owner_bead: "N38a-15",
        default_due: 2,
    },
    PinnedRelationSpec {
        id: "MR-C05",
        construction: "C-05",
        owner_bead: "N38a-15",
        default_due: 2,
    },
    PinnedRelationSpec {
        id: "MR-C11",
        construction: "C-12",
        owner_bead: "N38a-15",
        default_due: 2,
    },
    PinnedRelationSpec {
        id: "MR-41",
        construction: "C-08",
        owner_bead: "N38a-18",
        default_due: 2,
    },
    PinnedRelationSpec {
        id: "MR-14",
        construction: "C-15",
        owner_bead: "N38a-16",
        default_due: 2,
    },
    PinnedRelationSpec {
        id: "MR-38",
        construction: "C-14",
        owner_bead: "N38a-18",
        default_due: 2,
    },
    PinnedRelationSpec {
        id: "MR-28",
        construction: "C-09",
        owner_bead: "N38a-17",
        default_due: 2,
    },
    PinnedRelationSpec {
        id: "MR-25",
        construction: "C-09",
        owner_bead: "N38a-17",
        default_due: 2,
    },
];

/// One of the four hand-checkable D-9 counterexample anchors (`N10a-05` D-9 §1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NamedD9ExampleSpec {
    pub cx_id: &'static str,
    pub construction: &'static str,
    pub planting_bead: &'static str,
    pub default_milestone: u32,
    pub short_name: &'static str,
}

/// The four D-9 named examples pinned with exact arithmetic and planting beads (`N10a-05` D-9 §1).
pub const NAMED_D9_EXAMPLES: &[NamedD9ExampleSpec] = &[
    NamedD9ExampleSpec {
        cx_id: "CX-023",
        construction: "C-04",
        planting_bead: "SPEC-C-04",
        default_milestone: 1,
        short_name: "lower-three-rows-space-jacobian",
    },
    NamedD9ExampleSpec {
        cx_id: "CX-048",
        construction: "C-18",
        planting_bead: "SPEC-C-18",
        default_milestone: 1,
        short_name: "pairwise-as-joint-compatibility",
    },
    NamedD9ExampleSpec {
        cx_id: "CX-051",
        construction: "C-19",
        planting_bead: "N10b-09",
        default_milestone: 2,
        short_name: "intersecting-per-world-answers",
    },
    NamedD9ExampleSpec {
        cx_id: "CX-074",
        construction: "C-31",
        planting_bead: "N10c-02",
        default_milestone: 4,
        short_name: "project-then-clip",
    },
];

// ============================================================================
// 2. Contract Statement Table Parsing & Workspace Test Index
// ============================================================================

/// Full parsed row from Section 4 (`## 4. Statements`) of a `docs/math/C-nn.md` contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullContractStatement {
    pub id: String,
    pub kind: String,
    pub statement: String,
    pub proof_class: String,
    pub test_cell: String,
    pub control_cell: String,
    pub test_refs: Vec<String>,
    pub nc_refs: Vec<String>,
    pub seed_refs: Vec<String>,
    pub line: usize,
}

/// True iff this statement kind requires a metamorphic relation under D-4 Check B (`N10a-05` §3).
#[must_use]
pub fn statement_needs_relation(stmt: &FullContractStatement) -> bool {
    let kind = stmt.kind.trim().to_ascii_lowercase();
    if kind == "conservation" || kind == "symmetry" {
        return true;
    }
    if kind == "identity" {
        let low = stmt.statement.to_ascii_lowercase();
        let relational_cues = [
            "commutes",
            "invariant",
            "equivarian",
            "unchanged",
            "preserves",
            "mirror",
            "scaling",
            "halving",
            "re-express",
            "transforms",
            "another body frame",
            "dimensionless",
        ];
        return relational_cues.iter().any(|cue| low.contains(cue));
    }
    false
}

fn parse_md_cells_raw(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let stripped = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let stripped = stripped.strip_suffix('|').unwrap_or(stripped);
    stripped.split('|').map(|c| c.trim().to_owned()).collect()
}

fn is_md_sep_row(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|c| {
            let t = c.trim();
            !t.is_empty() && t.bytes().all(|b| matches!(b, b'-' | b':' | b' '))
        })
}

fn extract_backtick_tokens(cell: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = cell;
    while let Some(start) = rest.find('`') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('`') else {
            break;
        };
        let tok = after[..end].trim();
        if !tok.is_empty() {
            out.push(tok.to_owned());
        }
        rest = &after[end + 1..];
    }
    out
}

fn extract_test_refs(cell: &str) -> Vec<String> {
    let bt = extract_backtick_tokens(cell);
    if !bt.is_empty() {
        return bt;
    }
    cell.split([',', ';'])
        .map(|s| s.trim().trim_matches('`').trim())
        .filter(|s| {
            !s.is_empty()
                && s.bytes().all(|b| {
                    b.is_ascii_alphanumeric()
                        || matches!(b, b'_' | b':' | b'/' | b'.' | b'-' | b'*')
                })
        })
        .map(str::to_owned)
        .collect()
}

fn extract_prefixed_ids(text: &str, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let bytes = text.as_bytes();
    let plen = prefix.len();
    let mut i = 0usize;
    while i + plen < bytes.len() {
        // Compared as bytes, because `i` may lie inside a character.
        if bytes[i..i + plen] == *prefix.as_bytes() {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let mut j = i + plen;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let next_ok = j == bytes.len() || !bytes[j].is_ascii_alphanumeric();
            if prev_ok && next_ok && j > i + plen {
                let tok = &text[i..j];
                if seen.insert(tok.to_owned()) {
                    out.push(tok.to_owned());
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Parse all rows from the Section 4 (`## 4. Statements`) Markdown table of a contract.
#[must_use]
pub fn parse_contract_statements(markdown: &str) -> Vec<FullContractStatement> {
    let mut in_fence = false;
    let mut in_sec4 = false;
    let mut cols: BTreeMap<String, usize> = BTreeMap::new();
    let mut saw_sep = false;
    let mut out = Vec::new();

    for (idx, line) in markdown.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(heading) = trimmed.strip_prefix("## ") {
            let low = heading.to_ascii_lowercase();
            if low.contains("statement") {
                in_sec4 = true;
                cols.clear();
                saw_sep = false;
            } else if in_sec4 {
                break;
            }
            continue;
        }
        if !in_sec4 || !trimmed.starts_with('|') {
            continue;
        }
        let cells = parse_md_cells_raw(trimmed);
        if cols.is_empty() {
            for (ci, h) in cells.iter().enumerate() {
                cols.insert(h.trim().trim_matches('`').trim().to_ascii_lowercase(), ci);
            }
            continue;
        }
        if !saw_sep && is_md_sep_row(&cells) {
            saw_sep = true;
            continue;
        }
        if !saw_sep {
            continue;
        }
        let get_col = |names: &[&str]| -> String {
            for name in names {
                if let Some(&ci) = cols.get(*name)
                    && let Some(val) = cells.get(ci)
                {
                    return val.trim().to_owned();
                }
            }
            String::new()
        };
        let id = get_col(&["id"]).trim_matches('`').trim().to_owned();
        if id.is_empty() {
            continue;
        }
        let kind = get_col(&["kind"]).trim_matches('`').trim().to_owned();
        let statement = get_col(&["statement"]);
        let proof_class = get_col(&["proof class", "class", "evidence class"])
            .trim_matches('`')
            .trim()
            .to_owned();
        let test_cell = get_col(&["test", "tests"]);
        let control_cell = get_col(&["negative control", "control"]);
        let test_refs = extract_test_refs(&test_cell);
        let nc_refs = extract_prefixed_ids(&control_cell, "NC-");
        let mut seed_refs = extract_prefixed_ids(&control_cell, "CX-");
        seed_refs.extend(extract_prefixed_ids(&control_cell, "KA-"));
        out.push(FullContractStatement {
            id,
            kind,
            statement,
            proof_class,
            test_cell,
            control_cell,
            test_refs,
            nc_refs,
            seed_refs,
            line: idx + 1,
        });
    }
    out
}

/// Deterministic index of Rust test/function symbols discovered in a workspace tree.
#[derive(Debug, Clone, Default)]
pub struct TestSymbolIndex {
    symbols: BTreeSet<String>,
}

impl TestSymbolIndex {
    /// Construct a synthetic index directly from known function or path names.
    #[must_use]
    pub fn from_names<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            symbols: names.into_iter().map(Into::into).collect(),
        }
    }

    /// Scan `crates/` under `root` for `fn <ident>` and `law!(<ident>,` declarations.
    #[must_use]
    pub fn scan_workspace(root: &Path) -> Self {
        let mut symbols = BTreeSet::new();
        let crates_dir = root.join("crates");
        if crates_dir.is_dir() {
            scan_rust_dir(&crates_dir, &mut symbols);
        }
        Self { symbols }
    }

    /// True iff `test_ref` resolves to a declared function, macro test, wildcard prefix,
    /// or an existing workspace-relative file under `root`.
    #[must_use]
    pub fn resolves(&self, root: &Path, test_ref: &str) -> bool {
        let trimmed = test_ref.trim().trim_matches('`').trim();
        if trimmed.is_empty() {
            return false;
        }
        if self.symbols.contains(trimmed) {
            return true;
        }
        if let Some(prefix) = trimmed.strip_suffix('*')
            && !prefix.is_empty()
            && (self.symbols.iter().any(|s| s.starts_with(prefix))
                || find_matching_file_prefix(root, prefix))
        {
            return true;
        }
        if trimmed.contains('/') {
            let p = root.join(trimmed);
            if p.is_file() {
                return true;
            }
        }
        let leaf = trimmed.rsplit("::").next().unwrap_or(trimmed);
        self.symbols.contains(leaf)
    }
}

fn find_matching_file_prefix(root: &Path, prefix: &str) -> bool {
    let crates_dir = root.join("crates");
    if !crates_dir.is_dir() {
        return false;
    }
    let mut stack = vec![crates_dir];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let name = entry.file_name();
                let s = name.to_string_lossy();
                if s != "target" && !s.starts_with('.') {
                    stack.push(path);
                }
            } else if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix))
            {
                return true;
            }
        }
    }
    false
}

fn scan_rust_dir(dir: &Path, out: &mut BTreeSet<String>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name != "target" && !name.starts_with('.') {
                scan_rust_dir(&path, out);
            }
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        extract_rust_symbols(&text, out);
    }
}

fn extract_rust_symbols(src: &str, out: &mut BTreeSet<String>) {
    for line in src.lines() {
        let t = line.trim();
        // Match `fn foo(` or `pub fn foo(` or `async fn foo<`
        if let Some(pos) = t.find("fn ") {
            let before_ok = pos == 0
                || t[..pos]
                    .chars()
                    .last()
                    .is_some_and(|c| c.is_whitespace() || c == ')');
            if before_ok {
                let rest = t[pos + 3..].trim_start();
                let ident: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !ident.is_empty() {
                    out.insert(ident);
                }
            }
        }
        // Match `law!(s1_foo, ...` macro test declarations (`laws_c03.rs`, `laws_c06.rs`).
        if let Some(rest) = t.strip_prefix("law!(") {
            let ident: String = rest
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !ident.is_empty() {
                out.insert(ident);
            }
        }
    }
}

// ============================================================================
// 3. Deterministic D-4 Generator (`generated_from = "C-nn.Sk"`)
// ============================================================================

/// One deterministic relation stub emitted from a contract statement (`N10a-05` D-4 §4).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct GeneratedRelationStub {
    pub construction: String,
    pub statement_id: String,
    pub kind: String,
    pub statement: String,
    pub due: String,
}

/// Generate deterministic relation records from every active construction's contract statements
/// whose kind requires a relation (`N10a-05` D-4 Check C).
#[must_use]
pub fn generate_relation_stubs(
    root: &Path,
    constructions: &ConstructionRegister,
) -> Vec<GeneratedRelationStub> {
    let mut stubs = Vec::new();
    let mut rows: Vec<&ConstructionRow> = constructions
        .rows
        .iter()
        .filter(|r| r.status == ConstructionStatus::Active && !r.contract.trim().is_empty())
        .collect();
    rows.sort_by(|a, b| a.id.cmp(&b.id));

    for row in rows {
        let path = root.join(row.contract.trim());
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let mut stmts = parse_contract_statements(&text);
        stmts.sort_by(|a, b| a.id.cmp(&b.id));
        for stmt in stmts {
            if statement_needs_relation(&stmt) {
                stubs.push(GeneratedRelationStub {
                    construction: row.id.clone(),
                    statement_id: stmt.id,
                    kind: stmt.kind,
                    statement: stmt.statement,
                    due: "M2".to_owned(),
                });
            }
        }
    }
    stubs.sort();
    stubs
}

/// Render generated relation stubs into canonical D0 TOML text (byte-identical across runs).
#[must_use]
pub fn render_generated_relations_toml(stubs: &[GeneratedRelationStub]) -> String {
    let mut out = String::new();
    out.push_str(
        "# Generated deterministically from docs/math/C-nn.md statements (N10a-05 D-4).\n",
    );
    out.push_str("schema = \"frob.gauntlet.relations/1\"\n");
    for (idx, s) in stubs.iter().enumerate() {
        let escaped = s.statement.replace('\\', "\\\\").replace('"', "\\\"");
        let _ = writeln!(out);
        let _ = writeln!(out, "[[relation]]");
        let _ = writeln!(out, "id = \"MR-GEN-{:03}\"", idx + 1);
        let _ = writeln!(out, "statement = \"{escaped}\"");
        let _ = writeln!(out, "source = [\"{}\"]", s.construction);
        let _ = writeln!(out, "generated_from = \"{}\"", s.statement_id);
        let _ = writeln!(out, "kind = \"{}\"", s.kind);
        let _ = writeln!(out, "due = \"{}\"", s.due);
    }
    out
}

// ============================================================================
// 4. Exact Rational Arithmetic for the Four D-9 Named Examples (`N10a-05` D-9 §1)
// ============================================================================

/// Exact results of the four hand-checkable D-9 examples (`CX-023`, `CX-074`, `CX-051`, `CX-048`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct D9FourExamplesResult {
    // Example 1 (CX-023, KA-049/KA-050): lower three rows of a space Jacobian
    pub jacobian_true_torques: [Rat; 2],
    pub jacobian_shortcut_torques: [Rat; 2],
    pub jacobian_tool_velocity: [Rat; 2],
    pub jacobian_power_task: Rat,
    pub jacobian_power_joint: Rat,
    // Example 2 (CX-074, KA-155): project, then clip
    pub proj_unconstrained: [Rat; 2],
    pub proj_clipped: [Rat; 2],
    pub proj_clipped_lhs: Rat,
    pub proj_breakpoint: [Rat; 2],
    pub proj_breakpoint_lhs: Rat,
    pub proj_rhs: Rat,
    // Example 3 (CX-051, KA-105): intersecting per-world answers (docking late packet)
    pub docking_grid_size: usize,
    pub docking_feasible_gain1: usize,
    pub docking_feasible_gain2: usize,
    pub docking_feasible_joint: usize,
    pub docking_shortcut_claims_feasible: bool,
    // Example 4 (CX-048, KA-114): pairwise compatibility as joint compatibility
    pub pairwise_s1_s2_witness: [Rat; 2],
    pub pairwise_s1_s3_witness: [Rat; 2],
    pub pairwise_s2_s3_witness: [Rat; 2],
    pub pairwise_triple_farkas_gap: Rat,
    pub pairwise_min_labels: usize,
    pub pairwise_shortcut_claims_one_label: bool,
}

/// Evaluate all four D-9 examples in exact rational arithmetic and finite enumeration (`N10a-05`).
#[must_use]
pub fn evaluate_d9_four_examples() -> D9FourExamplesResult {
    // --- Example 1: Planar 2R arm, L1=0.4 m, L2=0.3 m, q=(0, pi/2), f=(10,0) N, qdot=(0.2,-0.1)
    let l1 = r(4, 10);
    let l2 = r(3, 10);
    // At q1 = 0, q2 = pi/2: joint 1 at (0,0), joint 2 at (L1, 0), tip p = (L1, L2).
    let px = l1.clone();
    let py = l2.clone();
    // Space Jacobian lower-3-rows linear columns: v_i = -omega_i x p_i with omega_i = (0,0,1).
    // v1 = (0, 0), v2 = (0, -L1).
    let js_v = [[ri(0), ri(0)], [ri(0), -l1.clone()]];
    // Point-velocity Jacobian columns at tip p: Jp_i = v_i + omega_i x p = v_i + (-py, px).
    let jp = [
        [
            js_v[0][0].clone() - py.clone(),
            js_v[0][1].clone() + px.clone(),
        ],
        [js_v[1][0].clone() - py, js_v[1][1].clone() + px],
    ];
    let force = [ri(10), ri(0)];
    let qdot = [r(2, 10), r(-1, 10)];

    // True torques tau = Jp^T f
    let tau_true = [
        jp[0][0].clone() * force[0].clone() + jp[0][1].clone() * force[1].clone(),
        jp[1][0].clone() * force[0].clone() + jp[1][1].clone() * force[1].clone(),
    ];
    // Planted shortcut: lower three rows of space Jacobian tau_short = Js_v^T f
    let tau_shortcut = [
        js_v[0][0].clone() * force[0].clone() + js_v[0][1].clone() * force[1].clone(),
        js_v[1][0].clone() * force[0].clone() + js_v[1][1].clone() * force[1].clone(),
    ];
    // Tool velocity v = Jp * qdot
    let v_tip = [
        jp[0][0].clone() * qdot[0].clone() + jp[1][0].clone() * qdot[1].clone(),
        jp[0][1].clone() * qdot[0].clone() + jp[1][1].clone() * qdot[1].clone(),
    ];
    let power_task = force[0].clone() * v_tip[0].clone() + force[1].clone() * v_tip[1].clone();
    let power_joint = tau_true[0].clone() * qdot[0].clone() + tau_true[1].clone() * qdot[1].clone();

    // --- Example 2: Project onto u1 + u2 >= 3/2 inside [0, 1]^2 from u_pi = (1, 0), R = I
    let u_pi = [ri(1), ri(0)];
    let a = [ri(1), ri(1)];
    let rhs = r(3, 2);
    let a_norm_sq = a[0].clone() * a[0].clone() + a[1].clone() * a[1].clone();
    let deficit = rhs.clone() - (a[0].clone() * u_pi[0].clone() + a[1].clone() * u_pi[1].clone());
    let lambda_uncon = deficit / a_norm_sq;
    let u_proj = [
        u_pi[0].clone() + lambda_uncon.clone() * a[0].clone(),
        u_pi[1].clone() + lambda_uncon * a[1].clone(),
    ];
    let clip01 = |v: &Rat| -> Rat {
        if *v < ri(0) {
            ri(0)
        } else if *v > ri(1) {
            ri(1)
        } else {
            v.clone()
        }
    };
    let u_clipped = [clip01(&u_proj[0]), clip01(&u_proj[1])];
    let clipped_lhs = u_clipped[0].clone() + u_clipped[1].clone();
    // Exact breakpoint KKT inside [0, 1]^2: u(lambda) = clip(u_pi + lambda*a).
    // Breakpoints for u_pi=(1,0), a=(1,1): lambda_0 = 0 (u1 clamped at 1), lambda_1 = 1 (u2 hits 1).
    // On [0, 1]: u1(lambda) = 1, u2(lambda) = lambda -> 1 + lambda = 3/2 => lambda* = 1/2.
    let lambda_star = rhs.clone() - ri(1);
    let u_bp = [
        clip01(&(u_pi[0].clone() + lambda_star.clone() * a[0].clone())),
        clip01(&(u_pi[1].clone() + lambda_star * a[1].clone())),
    ];
    let bp_lhs = u_bp[0].clone() + u_bp[1].clone();

    // --- Example 3: Docking fixture with late packet, gains w in {1, 2}, 3 ticks.
    // Exact 3-tick dynamics: v[k+1] = v[k] + g*u[k], x[k+1] = x[k] + v[k] + (1/2)*g*u[k].
    // Target: x[3] = 1, v[3] = 0 from (x[0], v[0]) = (0, 0).
    // Finite grid U = {k/4 : k in -4..=4}^3 (9^3 = 729 command triples).
    let half = r(1, 2);
    let grid: Vec<Rat> = (-4..=4).map(|k| r(k, 4)).collect();
    let replay_docks = |gain: &Rat, cmds: &[Rat; 3]| -> bool {
        let mut x = ri(0);
        let mut v = ri(0);
        for u in cmds {
            let acc = gain.clone() * u.clone();
            x = x + v.clone() + half.clone() * acc.clone();
            v = v + acc;
        }
        x == ri(1) && v == ri(0)
    };
    let g1 = ri(1);
    let g2 = ri(2);
    let mut grid_size = 0usize;
    let mut feas_g1 = 0usize;
    let mut feas_g2 = 0usize;
    let mut feas_joint = 0usize;
    for u0 in &grid {
        for u1 in &grid {
            for u2 in &grid {
                grid_size += 1;
                let cmds = [u0.clone(), u1.clone(), u2.clone()];
                let ok1 = replay_docks(&g1, &cmds);
                let ok2 = replay_docks(&g2, &cmds);
                if ok1 {
                    feas_g1 += 1;
                }
                if ok2 {
                    feas_g2 += 1;
                }
                if ok1 && ok2 {
                    feas_joint += 1;
                }
            }
        }
    }
    let docking_shortcut_claims_feasible = feas_g1 > 0 && feas_g2 > 0;

    // --- Example 4: Pairwise compatibility on [0, 1]^2:
    // S1: x >= 2/3, S2: y >= 2/3, S3: x + y <= 1.
    let two_thirds = r(2, 3);
    let one_third = r(1, 3);
    let in_s1 =
        |p: &[Rat; 2]| p[0] >= two_thirds && p[0] <= ri(1) && p[1] >= ri(0) && p[1] <= ri(1);
    let in_s2 =
        |p: &[Rat; 2]| p[1] >= two_thirds && p[0] >= ri(0) && p[0] <= ri(1) && p[1] <= ri(1);
    let in_s3 = |p: &[Rat; 2]| {
        p[0].clone() + p[1].clone() <= ri(1)
            && p[0] >= ri(0)
            && p[0] <= ri(1)
            && p[1] >= ri(0)
            && p[1] <= ri(1)
    };
    let w12 = [two_thirds.clone(), two_thirds.clone()];
    let w13 = [two_thirds.clone(), one_third.clone()];
    let w23 = [one_third, two_thirds.clone()];
    let all_pairs_hit =
        in_s1(&w12) && in_s2(&w12) && in_s1(&w13) && in_s3(&w13) && in_s2(&w23) && in_s3(&w23);
    // Exact Farkas certificate for S1 ∩ S2 ∩ S3 = ∅:
    // (x >= 2/3) + (y >= 2/3) => x + y >= 4/3, vs x + y <= 1 => contradiction gap = 4/3 - 1 = 1/3 > 0.
    let farkas_gap = (two_thirds.clone() + two_thirds) - ri(1);
    let min_labels = if farkas_gap > ri(0) && all_pairs_hit {
        2
    } else {
        1
    };

    D9FourExamplesResult {
        jacobian_true_torques: tau_true,
        jacobian_shortcut_torques: tau_shortcut,
        jacobian_tool_velocity: v_tip,
        jacobian_power_task: power_task,
        jacobian_power_joint: power_joint,
        proj_unconstrained: u_proj,
        proj_clipped: u_clipped,
        proj_clipped_lhs: clipped_lhs,
        proj_breakpoint: u_bp,
        proj_breakpoint_lhs: bp_lhs,
        proj_rhs: rhs,
        docking_grid_size: grid_size,
        docking_feasible_gain1: feas_g1,
        docking_feasible_gain2: feas_g2,
        docking_feasible_joint: feas_joint,
        docking_shortcut_claims_feasible,
        pairwise_s1_s2_witness: w12,
        pairwise_s1_s3_witness: w13,
        pairwise_s2_s3_witness: w23,
        pairwise_triple_farkas_gap: farkas_gap,
        pairwise_min_labels: min_labels,
        pairwise_shortcut_claims_one_label: all_pairs_hit,
    }
}

// ============================================================================
// 5. D-9 New-Rule Hook (`forbids-shortcut`) & Append-Only Guard
// ============================================================================

/// One decision record checked by the D-9 rule-for-new-rules hook (`N10a-05` D-9 §4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionShortcutRecord {
    pub id: String,
    pub source: String,
    pub tags: Vec<String>,
    pub cited_cx: Vec<String>,
}

/// Load `registries/decisions.toml` decision records and inspect `forbids-shortcut` tags.
pub fn load_decision_records(root: &Path) -> Result<Vec<DecisionShortcutRecord>, String> {
    let path = root.join(DECISIONS_PATH);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let bytes = fs::read(&path).map_err(|e| format!("failed reading `{DECISIONS_PATH}`: {e}"))?;
    parse_decision_records_bytes(&bytes, DECISIONS_PATH)
}

/// Parse `decisions.toml` bytes for `forbids-shortcut` tags and cited `CX-` identifiers.
pub fn parse_decision_records_bytes(
    bytes: &[u8],
    file: &str,
) -> Result<Vec<DecisionShortcutRecord>, String> {
    let tbl = toml::parse(bytes).map_err(|e| format!("{file}: parse failed: {e}"))?;
    let Some(Value::Array(items)) = tbl.get("decision") else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (idx, sp) in items.iter().enumerate() {
        let Value::Table(row) = &sp.value else {
            continue;
        };
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .map_or_else(|| format!("decision[{idx}]"), str::to_owned);
        let mut tags = Vec::new();
        if let Some(Value::Array(arr)) = row.get("tags") {
            for t in arr {
                if let Some(s) = t.value.as_str() {
                    tags.push(s.to_owned());
                }
            }
        }
        if row.get("forbids_shortcut").and_then(Value::as_bool) == Some(true)
            && !tags.iter().any(|t| t == "forbids-shortcut")
        {
            tags.push("forbids-shortcut".to_owned());
        }
        let mut cited = Vec::new();
        let mut seen = BTreeSet::new();
        for key in [
            "counterexamples",
            "counterexample",
            "cx",
            "enforcement",
            "notes",
        ] {
            if let Some(val) = row.get(key) {
                match val {
                    Value::Str(s) => {
                        for cid in extract_prefixed_ids(s, "CX-") {
                            if seen.insert(cid.clone()) {
                                cited.push(cid);
                            }
                        }
                    }
                    Value::Array(arr) => {
                        for elem in arr {
                            if let Some(s) = elem.value.as_str() {
                                for cid in extract_prefixed_ids(s, "CX-") {
                                    if seen.insert(cid.clone()) {
                                        cited.push(cid);
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        out.push(DecisionShortcutRecord {
            id,
            source: file.to_owned(),
            tags,
            cited_cx: cited,
        });
    }
    Ok(out)
}

/// Check D-9 rule for new rules: every decision record tagged `forbids-shortcut` MUST cite
/// at least one `CX-` identifier that exists in `counterexamples.toml`.
#[must_use]
pub fn check_d9_new_rule_hook(
    decisions: &[DecisionShortcutRecord],
    counterexamples: &Counterexamples,
) -> Vec<D4D9Finding> {
    let mut findings = Vec::new();
    for rec in decisions {
        if !rec.tags.iter().any(|t| t == "forbids-shortcut") {
            continue;
        }
        let valid_cites: Vec<&str> = rec
            .cited_cx
            .iter()
            .filter(|cid| counterexamples.get(cid).is_some())
            .map(String::as_str)
            .collect();
        if valid_cites.is_empty() {
            findings.push(D4D9Finding {
                subject: rec.id.clone(),
                field: "forbids-shortcut".to_owned(),
                reason: D4D9Reason::D9ForbidsShortcutMissingCx,
                detail: if rec.cited_cx.is_empty() {
                    format!(
                        "decision `{}` tagged `forbids-shortcut` cites no `CX-` counterexample",
                        rec.id
                    )
                } else {
                    format!(
                        "decision `{}` tagged `forbids-shortcut` cites unknown `CX-` id(s): {:?}",
                        rec.id, rec.cited_cx
                    )
                },
            });
        }
    }
    findings
}

/// Check D-9 append-only invariant between a baseline and a candidate `Counterexamples` registry.
/// Every baseline `CX-nnn` must retain its identity (`defined_in`, `shortcut`) without deletion
/// or renumbering, and candidate IDs must remain strictly increasing without duplicates.
#[must_use]
pub fn check_d9_append_only(
    baseline: &Counterexamples,
    candidate: &Counterexamples,
) -> Vec<D4D9Finding> {
    let mut findings = Vec::new();

    // 1. Check candidate internal strict monotonicity & uniqueness of numbered CX-nnn IDs.
    let mut prev_num: Option<u64> = None;
    let mut seen = BTreeSet::new();
    for row in candidate.all() {
        if !seen.insert(row.id.as_str()) {
            findings.push(D4D9Finding {
                subject: row.id.clone(),
                field: "id".to_owned(),
                reason: D4D9Reason::D9RenumberedCx,
                detail: format!("duplicate counterexample identifier `{}`", row.id),
            });
        }
        if let Some(num) = row
            .id
            .strip_prefix("CX-")
            .and_then(|s| s.parse::<u64>().ok())
        {
            if let Some(prev) = prev_num
                && num <= prev
            {
                findings.push(D4D9Finding {
                    subject: row.id.clone(),
                    field: "id".to_owned(),
                    reason: D4D9Reason::D9RenumberedCx,
                    detail: format!(
                        "counterexample `{}` breaks append-only numbering after `CX-{prev:03}`",
                        row.id
                    ),
                });
            }
            prev_num = Some(num);
        }
    }

    // 2. Check every baseline CX-nnn still exists with matching defined_in and shortcut.
    for base_row in baseline.all() {
        match candidate.get(&base_row.id) {
            None => findings.push(D4D9Finding {
                subject: base_row.id.clone(),
                field: "id".to_owned(),
                reason: D4D9Reason::D9RenumberedCx,
                detail: format!(
                    "baseline counterexample `{}` (`{}`) was deleted or renumbered",
                    base_row.id, base_row.shortcut
                ),
            }),
            Some(cand_row) => {
                if cand_row.defined_in != base_row.defined_in
                    || cand_row.shortcut != base_row.shortcut
                {
                    findings.push(D4D9Finding {
                        subject: base_row.id.clone(),
                        field: "id".to_owned(),
                        reason: D4D9Reason::D9RenumberedCx,
                        detail: format!(
                            "counterexample `{}` was reused/reassigned (was `{}` / `{}`; now `{}` / `{}`)",
                            base_row.id,
                            base_row.defined_in,
                            base_row.shortcut,
                            cand_row.defined_in,
                            cand_row.shortcut
                        ),
                    });
                }
            }
        }
    }

    findings
}

// ============================================================================
// 6. Full D-4 + D-9 Evaluation Engine & Reports (`N10a-05`)
// ============================================================================

/// Options controlling D-4 and D-9 evaluation (`N10a-05`).
#[derive(Debug, Clone)]
pub struct D4D9Options {
    /// Milestone (`0..=8`) at which due/pending obligations are evaluated.
    pub current_milestone: u32,
    /// Default due milestone for metamorphic relations (2 = `M2` per `N10a-05` D-4 §3).
    pub default_relation_due: u32,
    /// Optional per-pinned-relation due milestone override (e.g. `MR-C01 -> 1`).
    pub pinned_due_overrides: BTreeMap<String, u32>,
    /// When true, evaluate the 11 pinned relations table.
    pub check_pinned_relations: bool,
    /// When true, evaluate the 4 named D-9 examples against `counterexamples.toml` & `controls.toml`.
    pub check_named_examples: bool,
    /// Optional baseline `Counterexamples` for append-only diff verification.
    pub baseline_cx: Option<Counterexamples>,
}

impl D4D9Options {
    /// Options for evaluating a live workspace or `FROB_LINT_ROOT` tree.
    #[must_use]
    pub fn for_tree(root: &Path) -> Self {
        let exited = detect_exited_milestones(root);
        let current = detect_current_milestone(root, &exited);
        let mut pinned_due_overrides = BTreeMap::new();
        if let Ok(raw) = env::var(PINNED_DUE_ENV) {
            for pair in raw.split(',') {
                if let Some((id, ms)) = pair.trim().split_once('=')
                    && let Some(m) = parse_milestone_num(ms.trim())
                {
                    pinned_due_overrides.insert(id.trim().to_owned(), m);
                }
            }
        }
        let baseline_cx = env::var_os(BASELINE_CX_ENV)
            .filter(|v| !v.is_empty())
            .and_then(|p| fs::read(&p).ok())
            .and_then(|bytes| Counterexamples::parse_bytes(&bytes, "baseline_cx.toml").ok());
        Self {
            current_milestone: current,
            default_relation_due: 2,
            pinned_due_overrides,
            check_pinned_relations: true,
            check_named_examples: true,
            baseline_cx,
        }
    }

    /// Options for a synthetic unit test evaluated at milestone `M<n>`.
    #[must_use]
    pub fn synthetic(current_milestone: u32) -> Self {
        Self {
            current_milestone,
            default_relation_due: 2,
            pinned_due_overrides: BTreeMap::new(),
            check_pinned_relations: false,
            check_named_examples: false,
            baseline_cx: None,
        }
    }
}

/// Status of one of the eleven pinned D-4 relations (`N10a-05` D-4 §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinnedRelationStatus {
    Present { due: u32, mutation_count: usize },
    Pending { due: u32, owner_bead: String },
    Failed { detail: String },
}

/// Status of one of the four named D-9 examples (`N10a-05` D-9 §1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamedExampleStatus {
    Caught { control_ids: Vec<String> },
    Pending { planting_bead: String, due: u32 },
    Failed { detail: String },
}

/// Status of D-4 Check C (`generated_from` resolution & generator audit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeneratorAuditStatus {
    /// Registry holds zero relation rows yet (reports `pending`, never `pass`).
    Pending,
    /// Registry holds rows; records generated vs hand-written per construction.
    Checked {
        total_records: usize,
        generated_total: usize,
        hand_written_total: usize,
        generated_per_construction: BTreeMap<String, usize>,
        hand_written_per_construction: BTreeMap<String, usize>,
    },
}

/// Per-construction coverage summary across D-4 and D-9 (`N10a-05` AC1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConstructionCoverage {
    pub construction_id: String,
    pub first_gate_milestone: Option<u32>,
    pub statements: usize,
    pub tests_resolved: usize,
    pub tests_pending: usize,
    pub statement_controls_caught: usize,
    pub statement_controls_pending: usize,
    pub relations_present: usize,
    pub relations_pending: usize,
    pub generated_relations: usize,
    pub hand_written_relations: usize,
    pub cx_entries: usize,
    pub cx_controls: usize,
    pub cx_caught: usize,
    pub cx_owed: usize,
    pub cx_pending: usize,
    pub cx_uncovered: usize,
}

/// Content hashes of every registry read during a D-4/D-9 tree check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct D4D9Hashes {
    pub constructions_blake3: String,
    pub relations_blake3: String,
    pub counterexamples_blake3: String,
    pub controls_blake3: String,
    pub decisions_blake3: String,
}

/// Complete deterministic report emitted by [`check_d4_d9`] and [`check_structure_tree`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct D4D9Report {
    pub milestone: u32,
    pub hashes: D4D9Hashes,
    pub d4_findings: Vec<D4D9Finding>,
    pub d9_findings: Vec<D4D9Finding>,
    pub coverage: Vec<ConstructionCoverage>,
    pub pinned_relations: BTreeMap<String, PinnedRelationStatus>,
    pub named_examples: BTreeMap<String, NamedExampleStatus>,
    pub generator_status: GeneratorAuditStatus,
    pub non_numeric_cx_obligations: Vec<String>,
}

impl D4D9Report {
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.d4_findings.is_empty() && self.d9_findings.is_empty()
    }

    #[must_use]
    pub fn total_findings(&self) -> usize {
        self.d4_findings.len() + self.d9_findings.len()
    }

    /// Deterministic human- and machine-readable coverage + findings summary (`--nocapture` & E2E).
    #[must_use]
    pub fn format_summary(&self) -> String {
        let mut out = String::new();
        let mut tot_stmts = 0usize;
        let mut tot_tests = 0usize;
        let mut tot_rels = 0usize;
        let mut tot_rels_pend = 0usize;
        let mut tot_cx = 0usize;
        let mut tot_cx_ctrl = 0usize;
        let mut tot_cx_caught = 0usize;
        let mut tot_cx_pend = 0usize;
        for c in &self.coverage {
            tot_stmts += c.statements;
            tot_tests += c.tests_resolved;
            tot_rels += c.relations_present;
            tot_rels_pend += c.relations_pending;
            tot_cx += c.cx_entries;
            tot_cx_ctrl += c.cx_controls;
            tot_cx_caught += c.cx_caught;
            tot_cx_pend += c.cx_pending;
        }
        let gen_tag = match &self.generator_status {
            GeneratorAuditStatus::Pending => "pending".to_owned(),
            GeneratorAuditStatus::Checked {
                generated_total,
                hand_written_total,
                ..
            } => format!("checked(gen={generated_total},hand={hand_written_total})"),
        };
        let _ = writeln!(
            out,
            "D4D9_SUMMARY milestone=M{} d4_failing={} d9_failing={} statements={} tests={} relations_present={} relations_pending={} cx_entries={} cx_controls={} cx_caught={} cx_pending={} generator={} non_numeric_cx={}",
            self.milestone,
            self.d4_findings.len(),
            self.d9_findings.len(),
            tot_stmts,
            tot_tests,
            tot_rels,
            tot_rels_pend,
            tot_cx,
            tot_cx_ctrl,
            tot_cx_caught,
            tot_cx_pend,
            gen_tag,
            self.non_numeric_cx_obligations.len(),
        );
        for c in &self.coverage {
            if c.statements == 0
                && c.relations_present == 0
                && c.relations_pending == 0
                && c.cx_entries == 0
            {
                continue;
            }
            let fg = c
                .first_gate_milestone
                .map_or_else(|| "none".to_owned(), |m| format!("M{m}"));
            let _ = writeln!(
                out,
                "D4D9_ROW construction={} first_gate={} statements={} tests={} tests_pending={} stmt_controls_caught={} stmt_controls_pending={} relations={} relations_pending={} generated={} hand_written={} cx={} cx_controls={} cx_caught={} cx_owed={} cx_pending={} cx_uncovered={}",
                c.construction_id,
                fg,
                c.statements,
                c.tests_resolved,
                c.tests_pending,
                c.statement_controls_caught,
                c.statement_controls_pending,
                c.relations_present,
                c.relations_pending,
                c.generated_relations,
                c.hand_written_relations,
                c.cx_entries,
                c.cx_controls,
                c.cx_caught,
                c.cx_owed,
                c.cx_pending,
                c.cx_uncovered,
            );
        }
        for (id, st) in &self.pinned_relations {
            match st {
                PinnedRelationStatus::Present {
                    due,
                    mutation_count,
                } => {
                    let _ = writeln!(
                        out,
                        "D4D9_PINNED id={id} status=present due=M{due} mutations={mutation_count}"
                    );
                }
                PinnedRelationStatus::Pending { due, owner_bead } => {
                    let _ = writeln!(
                        out,
                        "D4D9_PINNED id={id} status=pending due=M{due} owner={owner_bead}"
                    );
                }
                PinnedRelationStatus::Failed { detail } => {
                    let _ = writeln!(out, "D4D9_PINNED id={id} status=failed detail={detail}");
                }
            }
        }
        for (cx, st) in &self.named_examples {
            match st {
                NamedExampleStatus::Caught { control_ids } => {
                    let _ = writeln!(
                        out,
                        "D4D9_EXAMPLE cx={cx} status=caught controls={}",
                        control_ids.join(",")
                    );
                }
                NamedExampleStatus::Pending { planting_bead, due } => {
                    let _ = writeln!(
                        out,
                        "D4D9_EXAMPLE cx={cx} status=pending bead={planting_bead} due=M{due}"
                    );
                }
                NamedExampleStatus::Failed { detail } => {
                    let _ = writeln!(out, "D4D9_EXAMPLE cx={cx} status=failed detail={detail}");
                }
            }
        }
        for f in self.d4_findings.iter().chain(self.d9_findings.iter()) {
            let _ = writeln!(out, "  FAIL {f}");
        }
        out
    }
}

/// Borrowed registries evaluated by [`check_d4_d9`].
pub struct D4D9Context<'a> {
    pub constructions: &'a ConstructionRegister,
    pub gates: &'a GateRegistry,
    pub controls: &'a Controls,
    pub relations: &'a Relations,
    pub counterexamples: &'a Counterexamples,
    pub seed_map: &'a SeedMap,
    pub seed_findings: &'a SeedFindings,
    pub decisions: &'a [DecisionShortcutRecord],
    pub test_index: &'a TestSymbolIndex,
}

fn construction_first_gate_ms(row: &ConstructionRow, gates: &GateRegistry) -> Option<u32> {
    let mut earliest: Option<u32> = None;
    let mut consider = |m: u32| {
        earliest = Some(earliest.map_or(m, |cur| cur.min(m)));
    };
    for gid in &row.gates {
        if let Some(g) = gates.get(gid)
            && let Some(m) = parse_milestone_num(&g.milestone)
        {
            consider(m);
        }
    }
    if !row.payoff.gate.is_empty()
        && let Some(g) = gates.get(&row.payoff.gate)
        && let Some(m) = parse_milestone_num(&g.milestone)
    {
        consider(m);
    }
    if !row.payoff.by.is_empty()
        && let Some(m) = parse_milestone_num(&row.payoff.by)
    {
        consider(m);
    }
    earliest
}

fn controls_for_seed<'a>(
    seed: &str,
    controls: &'a Controls,
    seed_map: &SeedMap,
) -> Vec<&'a Control> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for c in controls.all() {
        if c.seed == seed && seen.insert(c.id.as_str()) {
            out.push(c);
        }
    }
    for entry in seed_map.all() {
        if entry.seed == seed
            && let Some(c) = controls.get(&entry.nc)
            && seen.insert(c.id.as_str())
        {
            out.push(c);
        }
    }
    out
}

fn relation_has_valid_mutation(row: &RelationRow) -> bool {
    !row.mutations.is_empty()
        && row.mutations.iter().all(|m| {
            !m.name.trim().is_empty()
                && !m.text.trim().is_empty()
                && !m.control.trim().is_empty()
                && !m.feature.trim().is_empty()
        })
}

fn is_valid_generated_from_syntax(origin: &str) -> Option<(&str, &str)> {
    let (cons, stmt) = origin.split_once(".S")?;
    let cdigits = cons.strip_prefix("C-")?;
    if cdigits.len() == 2
        && cdigits.bytes().all(|b| b.is_ascii_digit())
        && !stmt.is_empty()
        && stmt.bytes().all(|b| b.is_ascii_digit())
    {
        Some((cons, stmt))
    } else {
        None
    }
}

fn construction_id_from_cx(defined_in: &str) -> Option<String> {
    let t = defined_in.trim();
    if let Some(rest) = t.strip_prefix("C-") {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if digits.len() == 2 {
            return Some(format!("C-{digits}"));
        }
    }
    None
}

fn is_construction_cx_number(id: &str) -> bool {
    id.strip_prefix("CX-")
        .and_then(|s| s.parse::<u64>().ok())
        .is_some_and(|n| (19..=97).contains(&n))
}

/// Evaluate all D-4 and D-9 doctrine checks over `ctx` under `root` (`N10a-05`).
#[must_use]
pub fn check_d4_d9(
    root: &Path,
    ctx: &D4D9Context<'_>,
    opts: &D4D9Options,
    hashes: D4D9Hashes,
) -> D4D9Report {
    let mut d4_findings = Vec::new();
    let mut d9_findings = Vec::new();
    let mut cov_by_id: BTreeMap<String, ConstructionCoverage> = BTreeMap::new();
    let mut first_ms_by_cons: BTreeMap<String, Option<u32>> = BTreeMap::new();
    let mut stmts_by_cons: BTreeMap<String, Vec<FullContractStatement>> = BTreeMap::new();

    for row in &ctx.constructions.rows {
        let fg = construction_first_gate_ms(row, ctx.gates);
        first_ms_by_cons.insert(row.id.clone(), fg);
        cov_by_id.insert(
            row.id.clone(),
            ConstructionCoverage {
                construction_id: row.id.clone(),
                first_gate_milestone: fg,
                ..ConstructionCoverage::default()
            },
        );
        if !row.contract.trim().is_empty()
            && let Ok(text) = fs::read_to_string(root.join(row.contract.trim()))
        {
            stmts_by_cons.insert(row.id.clone(), parse_contract_statements(&text));
        }
    }

    // ------------------------------------------------------------------------
    // D-4 Check A (Statement -> Test & Control) & Check B (Structure -> Relation)
    // ------------------------------------------------------------------------
    for row in &ctx.constructions.rows {
        if row.status != ConstructionStatus::Active {
            continue;
        }
        let fg = first_ms_by_cons.get(&row.id).copied().flatten();
        let is_due = fg.is_some_and(|m| opts.current_milestone >= m);
        let Some(stmts) = stmts_by_cons.get(&row.id) else {
            continue;
        };
        let cov = cov_by_id
            .entry(row.id.clone())
            .or_insert_with(|| ConstructionCoverage {
                construction_id: row.id.clone(),
                first_gate_milestone: fg,
                ..ConstructionCoverage::default()
            });
        cov.statements = stmts.len();

        let has_relation_for_cons = ctx
            .relations
            .all()
            .iter()
            .any(|rel| rel.source.iter().any(|s| s == &row.id));

        for stmt in stmts {
            // 1. Test existence
            let test_ok = !stmt.test_refs.is_empty()
                && stmt
                    .test_refs
                    .iter()
                    .all(|tr| ctx.test_index.resolves(root, tr));
            if test_ok {
                cov.tests_resolved += 1;
            } else if is_due {
                d4_findings.push(D4D9Finding {
                    subject: stmt.id.clone(),
                    field: "test".to_owned(),
                    reason: D4D9Reason::D4StatementTestMissing,
                    detail: format!(
                        "statement `{}` ({}) test reference `{}` did not resolve in workspace",
                        stmt.id, row.id, stmt.test_cell
                    ),
                });
            } else {
                cov.tests_pending += 1;
            }

            // 2. Statement negative control presence, gate, and caught status
            let mut resolved_ctrls: Vec<&Control> = Vec::new();
            let mut seen_ids = BTreeSet::new();
            for nc_id in &stmt.nc_refs {
                if let Some(c) = ctx.controls.get(nc_id)
                    && seen_ids.insert(c.id.as_str())
                {
                    resolved_ctrls.push(c);
                }
            }
            for seed_id in &stmt.seed_refs {
                for c in controls_for_seed(seed_id, ctx.controls, ctx.seed_map) {
                    if seen_ids.insert(c.id.as_str()) {
                        resolved_ctrls.push(c);
                    }
                }
            }

            if resolved_ctrls.is_empty() {
                if is_due {
                    d4_findings.push(D4D9Finding {
                        subject: stmt.id.clone(),
                        field: "negative_control".to_owned(),
                        reason: D4D9Reason::D4StatementControlMissing,
                        detail: format!(
                            "statement `{}` ({}) has no registered control in `{CONTROLS_PATH}` (cell: `{}`)",
                            stmt.id, row.id, stmt.control_cell
                        ),
                    });
                } else {
                    cov.statement_controls_pending += 1;
                }
            } else {
                let any_missing_gate = resolved_ctrls.iter().any(|c| c.gate.is_empty());
                if any_missing_gate && is_due {
                    for c in &resolved_ctrls {
                        if c.gate.is_empty() {
                            d9_findings.push(D4D9Finding {
                                subject: c.id.clone(),
                                field: "gate".to_owned(),
                                reason: D4D9Reason::D9ControlWithoutGate,
                                detail: format!(
                                    "control `{}` for statement `{}` has no gate",
                                    c.id, stmt.id
                                ),
                            });
                        }
                    }
                }
                let any_caught = resolved_ctrls
                    .iter()
                    .any(|c| c.last_seen.as_ref().is_some_and(|ls| ls.caught));
                if any_caught {
                    cov.statement_controls_caught += 1;
                } else if is_due {
                    let ids: Vec<&str> = resolved_ctrls.iter().map(|c| c.id.as_str()).collect();
                    d4_findings.push(D4D9Finding {
                        subject: stmt.id.clone(),
                        field: "negative_control".to_owned(),
                        reason: D4D9Reason::D4StatementControlUncaught,
                        detail: format!(
                            "statement `{}` ({}) control(s) {:?} lack `last_seen.caught = true`",
                            stmt.id, row.id, ids
                        ),
                    });
                } else {
                    cov.statement_controls_pending += 1;
                }
            }

            // 3. Check B: conservation / symmetry / two-evaluation identity needs a relation
            if statement_needs_relation(stmt) {
                if has_relation_for_cons {
                    cov.relations_present += 1;
                } else {
                    let rel_due = fg.map_or(opts.default_relation_due, |m| {
                        m.max(opts.default_relation_due)
                    });
                    if opts.current_milestone >= rel_due {
                        d4_findings.push(D4D9Finding {
                            subject: stmt.id.clone(),
                            field: "relations".to_owned(),
                            reason: D4D9Reason::D4StructureMissingRelation,
                            detail: format!(
                                "statement `{}` (kind `{}`) of `{}` has no relation in `{RELATIONS_PATH}` (due M{rel_due})",
                                stmt.id, stmt.kind, row.id
                            ),
                        });
                    } else {
                        cov.relations_pending += 1;
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------------
    // D-4 Check B: Eleven Pinned Relations & General Relation Mutation Guard
    // ------------------------------------------------------------------------
    let mut pinned_relations = BTreeMap::new();
    if opts.check_pinned_relations {
        for spec in PINNED_RELATIONS {
            let override_due = opts.pinned_due_overrides.get(spec.id).copied();
            match ctx.relations.get(spec.id) {
                None => {
                    let eff_due = override_due.unwrap_or(spec.default_due);
                    if opts.current_milestone >= eff_due {
                        let detail = format!(
                            "pinned relation `{}` ({}, owner {}) missing from `{RELATIONS_PATH}` at M{} (due M{eff_due})",
                            spec.id, spec.construction, spec.owner_bead, opts.current_milestone
                        );
                        d4_findings.push(D4D9Finding {
                            subject: spec.id.to_owned(),
                            field: "relation".to_owned(),
                            reason: D4D9Reason::D4PinnedRelationMissing,
                            detail: detail.clone(),
                        });
                        pinned_relations
                            .insert(spec.id.to_owned(), PinnedRelationStatus::Failed { detail });
                    } else {
                        pinned_relations.insert(
                            spec.id.to_owned(),
                            PinnedRelationStatus::Pending {
                                due: eff_due,
                                owner_bead: spec.owner_bead.to_owned(),
                            },
                        );
                        if let Some(cov) = cov_by_id.get_mut(spec.construction) {
                            cov.relations_pending += 1;
                        }
                    }
                }
                Some(rel) => {
                    let row_due = parse_milestone_num(&rel.due).unwrap_or(spec.default_due);
                    let eff_due = override_due.unwrap_or(row_due);
                    let mut row_err: Option<String> = None;

                    if !relation_has_valid_mutation(rel) && opts.current_milestone >= eff_due {
                        let detail = format!(
                            "pinned relation `{}` has empty or incomplete mutation (due M{eff_due})",
                            spec.id
                        );
                        d4_findings.push(D4D9Finding {
                            subject: spec.id.to_owned(),
                            field: "mutation".to_owned(),
                            reason: D4D9Reason::D4RelationMissingMutation,
                            detail: detail.clone(),
                        });
                        row_err = Some(detail);
                    }
                    if !rel.source.iter().any(|s| s == spec.construction)
                        && opts.current_milestone >= eff_due
                    {
                        let detail = format!(
                            "pinned relation `{}` source {:?} does not list `{}`",
                            spec.id, rel.source, spec.construction
                        );
                        d4_findings.push(D4D9Finding {
                            subject: spec.id.to_owned(),
                            field: "source".to_owned(),
                            reason: D4D9Reason::D4PinnedRelationWrongSource,
                            detail: detail.clone(),
                        });
                        row_err = Some(detail);
                    }
                    if let Some(detail) = row_err {
                        pinned_relations
                            .insert(spec.id.to_owned(), PinnedRelationStatus::Failed { detail });
                    } else {
                        pinned_relations.insert(
                            spec.id.to_owned(),
                            PinnedRelationStatus::Present {
                                due: eff_due,
                                mutation_count: rel.mutations.len(),
                            },
                        );
                    }
                }
            }
        }
    }

    // Check every relation row (pinned or non-pinned) for missing mutation when due.
    for rel in ctx.relations.all() {
        let rel_due = parse_milestone_num(&rel.due).unwrap_or(opts.default_relation_due);
        let eff_due = opts
            .pinned_due_overrides
            .get(&rel.id)
            .copied()
            .unwrap_or(rel_due);
        if opts.current_milestone >= eff_due && !relation_has_valid_mutation(rel) {
            let already = d4_findings
                .iter()
                .any(|f| f.subject == rel.id && f.reason == D4D9Reason::D4RelationMissingMutation);
            if !already {
                d4_findings.push(D4D9Finding {
                    subject: rel.id.clone(),
                    field: "mutation".to_owned(),
                    reason: D4D9Reason::D4RelationMissingMutation,
                    detail: format!(
                        "relation `{}` has no valid mutation control (due M{eff_due})",
                        rel.id
                    ),
                });
            }
        }
    }

    // ------------------------------------------------------------------------
    // D-4 Check C: `generated_from` Resolution & Generated vs Hand-Written Counts
    // ------------------------------------------------------------------------
    let generator_status = if ctx.relations.all().is_empty() {
        GeneratorAuditStatus::Pending
    } else {
        let mut generated_total = 0usize;
        let mut hand_written_total = 0usize;
        let mut generated_per_construction: BTreeMap<String, usize> = BTreeMap::new();
        let mut hand_written_per_construction: BTreeMap<String, usize> = BTreeMap::new();

        for rel in ctx.relations.all() {
            if let Some(origin) = &rel.generated_from {
                let mut valid = false;
                if let Some((cons_id, _)) = is_valid_generated_from_syntax(origin)
                    && rel.source.iter().any(|s| s == cons_id)
                    && let Some(stmts) = stmts_by_cons.get(cons_id)
                    && stmts.iter().any(|s| s.id == *origin)
                {
                    valid = true;
                }
                if valid {
                    generated_total += 1;
                    if let Some((cons_id, _)) = is_valid_generated_from_syntax(origin) {
                        *generated_per_construction
                            .entry(cons_id.to_owned())
                            .or_default() += 1;
                        if let Some(cov) = cov_by_id.get_mut(cons_id) {
                            cov.generated_relations += 1;
                        }
                    }
                } else {
                    d4_findings.push(D4D9Finding {
                        subject: rel.id.clone(),
                        field: "generated_from".to_owned(),
                        reason: D4D9Reason::D4InvalidGeneratedFrom,
                        detail: format!(
                            "relation `{}` cites `generated_from = \"{origin}\"` which does not resolve to a statement in its contract",
                            rel.id
                        ),
                    });
                }
            } else {
                hand_written_total += 1;
                for src in &rel.source {
                    if src.starts_with("C-") {
                        *hand_written_per_construction
                            .entry(src.clone())
                            .or_default() += 1;
                        if let Some(cov) = cov_by_id.get_mut(src) {
                            cov.hand_written_relations += 1;
                        }
                    }
                }
            }
        }
        GeneratorAuditStatus::Checked {
            total_records: ctx.relations.all().len(),
            generated_total,
            hand_written_total,
            generated_per_construction,
            hand_written_per_construction,
        }
    };

    // ------------------------------------------------------------------------
    // D-9 Check 1: Four Named Examples Control Coverage (with Grace Rule)
    // ------------------------------------------------------------------------
    let mut named_examples = BTreeMap::new();
    if opts.check_named_examples {
        for spec in NAMED_D9_EXAMPLES {
            let cons_fg = first_ms_by_cons.get(spec.construction).copied().flatten();
            let is_due = cons_fg.is_some_and(|m| opts.current_milestone >= m);
            let due_display = cons_fg.unwrap_or(spec.default_milestone);

            if ctx.counterexamples.get(spec.cx_id).is_none() {
                let detail = format!(
                    "named D-9 example `{}` ({}) missing from `{COUNTEREXAMPLES_PATH}`",
                    spec.cx_id, spec.short_name
                );
                d9_findings.push(D4D9Finding {
                    subject: spec.cx_id.to_owned(),
                    field: "counterexample".to_owned(),
                    reason: D4D9Reason::D9CounterexampleWithoutControl,
                    detail: detail.clone(),
                });
                named_examples.insert(spec.cx_id.to_owned(), NamedExampleStatus::Failed { detail });
                continue;
            }

            let ctrls = controls_for_seed(spec.cx_id, ctx.controls, ctx.seed_map);
            let caught_ids: Vec<String> = ctrls
                .iter()
                .filter(|c| !c.gate.is_empty() && c.last_seen.as_ref().is_some_and(|ls| ls.caught))
                .map(|c| c.id.clone())
                .collect();
            if !caught_ids.is_empty() {
                named_examples.insert(
                    spec.cx_id.to_owned(),
                    NamedExampleStatus::Caught {
                        control_ids: caught_ids,
                    },
                );
            } else if !is_due {
                named_examples.insert(
                    spec.cx_id.to_owned(),
                    NamedExampleStatus::Pending {
                        planting_bead: spec.planting_bead.to_owned(),
                        due: due_display,
                    },
                );
            } else if ctrls.is_empty() {
                let detail = format!(
                    "named D-9 example `{}` ({}, due M{due_display}) has no registered control",
                    spec.cx_id, spec.construction
                );
                d9_findings.push(D4D9Finding {
                    subject: spec.cx_id.to_owned(),
                    field: "control".to_owned(),
                    reason: D4D9Reason::D9CounterexampleWithoutControl,
                    detail: detail.clone(),
                });
                named_examples.insert(spec.cx_id.to_owned(), NamedExampleStatus::Failed { detail });
            } else if ctrls.iter().all(|c| c.gate.is_empty()) {
                let detail = format!("named D-9 example `{}` control(s) have no gate", spec.cx_id);
                d9_findings.push(D4D9Finding {
                    subject: spec.cx_id.to_owned(),
                    field: "gate".to_owned(),
                    reason: D4D9Reason::D9ControlWithoutGate,
                    detail: detail.clone(),
                });
                named_examples.insert(spec.cx_id.to_owned(), NamedExampleStatus::Failed { detail });
            } else {
                let detail = format!(
                    "named D-9 example `{}` ({}, due M{due_display}) control is not yet caught",
                    spec.cx_id, spec.construction
                );
                d9_findings.push(D4D9Finding {
                    subject: spec.cx_id.to_owned(),
                    field: "control".to_owned(),
                    reason: D4D9Reason::D9ControlUncaught,
                    detail: detail.clone(),
                });
                named_examples.insert(spec.cx_id.to_owned(), NamedExampleStatus::Failed { detail });
            }
        }
    }

    // ------------------------------------------------------------------------
    // D-9 Check 2 & 3: Construction Counterexamples (`CX-019..CX-097`) Join & Numeric Obligation
    // ------------------------------------------------------------------------
    let finding_entries: BTreeSet<&str> = ctx
        .seed_findings
        .findings
        .iter()
        .map(|f| f.entry.as_str())
        .collect();
    let mut non_numeric_cx_obligations = Vec::new();

    for cx in ctx.counterexamples.all() {
        let cons_id = construction_id_from_cx(&cx.defined_in);
        if cons_id.is_none() && !is_construction_cx_number(&cx.id) {
            continue;
        }
        let bucket = cons_id
            .clone()
            .unwrap_or_else(|| cx.defined_in.trim().to_owned());
        let cons_fg = cons_id
            .as_deref()
            .and_then(|cid| first_ms_by_cons.get(cid).copied().flatten());
        let is_due = cons_fg.is_some_and(|m| opts.current_milestone >= m);

        let cov = cov_by_id
            .entry(bucket.clone())
            .or_insert_with(|| ConstructionCoverage {
                construction_id: bucket.clone(),
                first_gate_milestone: cons_fg,
                ..ConstructionCoverage::default()
            });
        cov.cx_entries += 1;

        if !cx.numeric {
            non_numeric_cx_obligations.push(cx.id.clone());
            cov.cx_uncovered += 1;
            if is_due {
                d9_findings.push(D4D9Finding {
                    subject: cx.id.clone(),
                    field: "numeric".to_owned(),
                    reason: D4D9Reason::D9NonNumericCounterexample,
                    detail: format!(
                        "counterexample `{}` ({bucket}) has `numeric = false` and remains uncovered",
                        cx.id
                    ),
                });
            }
            continue;
        }

        if finding_entries.contains(cx.id.as_str()) {
            cov.cx_uncovered += 1;
            if is_due {
                d9_findings.push(D4D9Finding {
                    subject: cx.id.clone(),
                    field: "seed_findings".to_owned(),
                    reason: D4D9Reason::D9CounterexampleWithoutControl,
                    detail: format!(
                        "counterexample `{}` ({bucket}) is still listed in `seed_findings.toml` without disposition",
                        cx.id
                    ),
                });
            } else {
                cov.cx_pending += 1;
            }
            continue;
        }

        let ctrls = controls_for_seed(&cx.id, ctx.controls, ctx.seed_map);
        if ctrls.is_empty() {
            cov.cx_uncovered += 1;
            if is_due {
                let already = d9_findings.iter().any(|f| {
                    f.subject == cx.id && f.reason == D4D9Reason::D9CounterexampleWithoutControl
                });
                if !already {
                    d9_findings.push(D4D9Finding {
                        subject: cx.id.clone(),
                        field: "control".to_owned(),
                        reason: D4D9Reason::D9CounterexampleWithoutControl,
                        detail: format!(
                            "counterexample `{}` ({bucket}) has no control in `{CONTROLS_PATH}` or `seed_map.toml`",
                            cx.id
                        ),
                    });
                }
            } else {
                cov.cx_pending += 1;
            }
            continue;
        }

        cov.cx_controls += ctrls.len();
        let mut any_caught = false;
        let mut all_obligation = true;
        for c in &ctrls {
            if c.gate.is_empty() && is_due {
                let already = d9_findings
                    .iter()
                    .any(|f| f.subject == c.id && f.reason == D4D9Reason::D9ControlWithoutGate);
                if !already {
                    d9_findings.push(D4D9Finding {
                        subject: c.id.clone(),
                        field: "gate".to_owned(),
                        reason: D4D9Reason::D9ControlWithoutGate,
                        detail: format!(
                            "control `{}` for counterexample `{}` has empty `gate`",
                            c.id, cx.id
                        ),
                    });
                }
            }
            if c.state != ControlState::Obligation {
                all_obligation = false;
            }
            if c.state == ControlState::Runnable
                && !c.gate.is_empty()
                && c.last_seen.as_ref().is_some_and(|ls| ls.caught)
            {
                any_caught = true;
            }
        }
        if all_obligation {
            cov.cx_owed += 1;
            if !is_due {
                cov.cx_pending += 1;
            }
        } else if any_caught {
            cov.cx_caught += 1;
        } else if is_due {
            let already = d9_findings
                .iter()
                .any(|f| f.subject == cx.id && f.reason == D4D9Reason::D9ControlUncaught);
            if !already {
                d9_findings.push(D4D9Finding {
                    subject: cx.id.clone(),
                    field: "control".to_owned(),
                    reason: D4D9Reason::D9ControlUncaught,
                    detail: format!(
                        "counterexample `{}` ({bucket}) control has not been caught in a recorded run",
                        cx.id
                    ),
                });
            }
        } else {
            cov.cx_pending += 1;
        }
    }

    // Check every due control in controls.toml for empty `gate` (D-9 control-without-gate plant).
    for c in ctx.controls.all() {
        let c_due = c.due.as_deref().and_then(parse_milestone_num).unwrap_or(0);
        if c.gate.is_empty() && opts.current_milestone >= c_due {
            let already = d9_findings
                .iter()
                .any(|f| f.subject == c.id && f.reason == D4D9Reason::D9ControlWithoutGate);
            if !already {
                d9_findings.push(D4D9Finding {
                    subject: c.id.clone(),
                    field: "gate".to_owned(),
                    reason: D4D9Reason::D9ControlWithoutGate,
                    detail: format!("control `{}` (due M{c_due}) lists no gate", c.id),
                });
            }
        }
    }

    // ------------------------------------------------------------------------
    // D-9 Check 4: Rule for New Rules (`forbids-shortcut`) & Append-Only Diff
    // ------------------------------------------------------------------------
    d9_findings.extend(check_d9_new_rule_hook(ctx.decisions, ctx.counterexamples));
    if let Some(ref baseline) = opts.baseline_cx {
        d9_findings.extend(check_d9_append_only(baseline, ctx.counterexamples));
    }

    D4D9Report {
        milestone: opts.current_milestone,
        hashes,
        d4_findings,
        d9_findings,
        coverage: cov_by_id.into_values().collect(),
        pinned_relations,
        named_examples,
        generator_status,
        non_numeric_cx_obligations,
    }
}

fn file_blake3_or_empty(path: &Path) -> String {
    let bytes = fs::read(path).unwrap_or_default();
    hash_blob(&bytes).to_hex()
}

/// Load every registry under `root` and run the full D-4 / D-9 doctrine check (`N10a-05`).
pub fn check_structure_tree(root: &Path, opts: &D4D9Options) -> Result<D4D9Report, String> {
    let constructions = load_constructions(root).map_err(|e| e.to_string())?;
    let gates = GateRegistry::load(root).map_err(|e| e.to_string())?;
    let (controls, _) = Controls::load(root).map_err(|e| e.to_string())?;
    let (relations, _) = Relations::load(root).map_err(|e| e.to_string())?;
    let (counterexamples, _) = Counterexamples::load(root).map_err(|e| e.to_string())?;
    let (seed_map, _) = SeedMap::load(root).map_err(|e| e.to_string())?;
    let (seed_findings, _) = SeedFindings::load(root).map_err(|e| e.to_string())?;
    let decisions = load_decision_records(root)?;
    let test_index = TestSymbolIndex::scan_workspace(root);

    let hashes = D4D9Hashes {
        constructions_blake3: constructions.content_blake3.clone(),
        relations_blake3: file_blake3_or_empty(&root.join(RELATIONS_PATH)),
        counterexamples_blake3: file_blake3_or_empty(&root.join(COUNTEREXAMPLES_PATH)),
        controls_blake3: file_blake3_or_empty(&root.join(CONTROLS_PATH)),
        decisions_blake3: file_blake3_or_empty(&root.join(DECISIONS_PATH)),
    };

    let ctx = D4D9Context {
        constructions: &constructions,
        gates: &gates,
        controls: &controls,
        relations: &relations,
        counterexamples: &counterexamples,
        seed_map: &seed_map,
        seed_findings: &seed_findings,
        decisions: &decisions,
        test_index: &test_index,
    };
    Ok(check_d4_d9(root, &ctx, opts, hashes))
}

/// Write a hash-named G0 Gauntlet receipt (`frob.gauntlet.receipt/1`) for D-4 and D-9 (`N10a-05`).
pub fn write_doctrine_structure_receipt(
    root: &Path,
    receipts_dir: &Path,
    report: &D4D9Report,
    wall_ms: u64,
    session: &str,
) -> Result<(GauntletReceipt, std::path::PathBuf, String), ReceiptError> {
    let (commit, dirty) = super::git_commit_and_dirty_ro(root);
    let toolchain = super::read_toolchain_channel(root);
    let fingerprint = super::host_fingerprint_hex();
    let profile = if cfg!(debug_assertions) {
        "debug".to_owned()
    } else {
        "release".to_owned()
    };

    let d4_ok = report.d4_findings.is_empty();
    let d9_ok = report.d9_findings.is_empty();
    let entries = vec![
        ReceiptEntry {
            id: "doctrine:d4".to_owned(),
            site: Site::Host,
            outcome: if d4_ok { "pass" } else { "fail" }.to_owned(),
            measured: Some(ReceiptMeasured {
                class: None,
                parity: None,
                name: "relations_blake3".to_owned(),
                value: report.hashes.relations_blake3.clone(),
                unit: "blake3".to_owned(),
                threshold: format!(
                    "constructions_blake3={} pinned={} failing=0",
                    report.hashes.constructions_blake3,
                    report.pinned_relations.len()
                ),
            }),
            first_diff: report.d4_findings.first().map(ToString::to_string),
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
            reduced: None,
        },
        ReceiptEntry {
            id: "doctrine:d9".to_owned(),
            site: Site::Host,
            outcome: if d9_ok { "pass" } else { "fail" }.to_owned(),
            measured: Some(ReceiptMeasured {
                class: None,
                parity: None,
                name: "counterexamples_blake3".to_owned(),
                value: report.hashes.counterexamples_blake3.clone(),
                unit: "blake3".to_owned(),
                threshold: format!(
                    "controls_blake3={} decisions_blake3={} failing=0",
                    report.hashes.controls_blake3, report.hashes.decisions_blake3
                ),
            }),
            first_diff: report.d9_findings.first().map(ToString::to_string),
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
            reduced: None,
        },
    ];

    let pass = entries.iter().filter(|e| e.outcome == "pass").count() as u64;
    let fail = entries.iter().filter(|e| e.outcome != "pass").count() as u64;
    let pending_total: usize = report
        .coverage
        .iter()
        .map(|c| c.relations_pending + c.cx_pending)
        .sum();
    let counts = ReceiptCounts {
        known_answers: None,
        pass,
        fail,
        refused: 0,
        skipped: u64::from(matches!(
            report.generator_status,
            GeneratorAuditStatus::Pending
        )),
        obligations: (pending_total + report.non_numeric_cx_obligations.len()) as u64,
    };
    let receipt = GauntletReceipt {
        schema: GAUNTLET_RECEIPT_SCHEMA.to_owned(),
        tier: Tier::G0Laws,
        filter: "d4 d9".to_owned(),
        commit,
        dirty,
        toolchain,
        fingerprint,
        seed: 0,
        profile,
        started: super::utc_now_iso8601(),
        wall_ms,
        entries,
        controls: Vec::new(),
        gates: Vec::new(),
        counts,
        session: session.to_owned(),
        stack_receipt: BUILT_UNDER.receipt.to_string(),
        stack_dev: BUILT_UNDER.dev,
        build_identity: BUILD_IDENTITY_MODE.to_owned(),
        planted: frob_core::planted::active_spec().map(str::to_owned),
    };

    let (path, hash) = write_receipt(receipts_dir, &receipt)?;
    Ok((receipt, path, hash))
}

#[cfg(test)]
mod tests {
    use super::extract_prefixed_ids;

    #[test]
    fn ids_are_found_beside_letters_outside_ascii() {
        assert_eq!(
            extract_prefixed_ids("ρ(g)·χ, NC-1268; ιNC-0007 ι, xNC-9", "NC-"),
            ["NC-1268", "NC-0007"]
        );
        assert!(extract_prefixed_ids("χ̄ − NC-", "NC-").is_empty());
    }
}

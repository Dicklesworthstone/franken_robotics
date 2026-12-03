#![deny(unsafe_code)]

//! Unit and conformance tests for `registries/ev_matrix.toml` (`NAB-17`, `NAB-19`, `NAB-21`, Appendix C.1).
//!
//! Covers all eleven tests named in the `NAB-17` test plan:
//! - `score_examples`
//! - `score_half_rounds_away_from_zero`
//! - `real_tree_is_clean`
//! - `tables_sorted_descending`
//! - `below_two_rule`
//! - `construction_coverage`
//! - `queue_before_queue_records`
//! - `planted_findings`
//! - `history_unlocks_frozen_copy`
//! - `history_edited_against_base`
//! - `print_summary`
//!
//! Module `frontier_moonshot` covers all twelve tests named in the `NAB-19` test plan
//! (`EV-F01`..`EV-F59` and all negative controls).
//!
//! Module `moonshot_queue` covers all fifteen tests and negative controls named in the
//! `NAB-21` test plan (`MQ-01`..`MQ-21`, `next_entries`, cap of four, and queue lints).
//!
//! Never deletes files or directories (COMMON.md 9b).

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::ev_matrix::{
    EV_SUMMARY_ENV, EV_SUMMARY_SCHEMA, EvFindingCode, EvGitBase, EvLintContext, EvSkipKind,
    FrozenKillGate, FrozenRow, KILL_GATES_FIXTURE_REL, lint_repo, lint_str, load_base_from_git,
    parse_frozen_table_tsv, parse_kill_gates_tsv, write_summary_if_env_set, write_summary_to_path,
};
use frob_core::json::{Limits, admit};
use frob_core::registry::ev_matrix::{
    self, EV_MATRIX_REL, EV_MATRIX_SCHEMA, EvMatrixErrorCode, EvTable, score,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn fresh_dir(tag: &str) -> PathBuf {
    static CTR: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "frob_ev_matrix_{tag}_{}_{}",
        std::process::id(),
        CTR.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).expect("mkdir scratch");
    dir
}

/// Helper: build a clean 3-table fixture covering every construction `C-16..=C-40`
/// (optionally omitting one construction or the `parked` table).
fn three_table_fixture(omit_construction: Option<u8>, include_parked: bool) -> String {
    let mut solid_where = Vec::new();
    let mut fm_where = Vec::new();
    let mut parked_where = Vec::new();
    for c in 16..=40u8 {
        if omit_construction == Some(c) {
            continue;
        }
        let tok = format!("\"C-{c:02}\"");
        if c <= 23 {
            solid_where.push(tok);
        } else if c <= 33 {
            fm_where.push(tok);
        } else {
            parked_where.push(tok);
        }
    }
    if !include_parked {
        // Leave C-34..=C-40 unassigned when parked is omitted, or C-27 omitted.
        parked_where.clear();
    }

    let mut out = String::new();
    out.push_str("schema = \"frob.evmatrix/1\"\n\n");
    out.push_str(&format!(
        "[[family]]\n\
         id = \"EV-S01\"\n\
         table = \"solid\"\n\
         family = \"Solid spine family\"\n\
         where = [{}]\n\
         impact = 4\n\
         confidence = 5\n\
         effort = 1\n\
         score = \"20.0\"\n\
         decision = \"adopted\"\n\
         tiers = [\"S\"]\n\
         decision_text = \"Adopted [S]\"\n\
         kill_gates = [\"KILL-LEMMA\"]\n\n",
        solid_where.join(", ")
    ));
    out.push_str(&format!(
        "[[family]]\n\
         id = \"EV-F01\"\n\
         table = \"frontier-moonshot\"\n\
         family = \"Frontier pilot family\"\n\
         where = [{}]\n\
         impact = 4\n\
         confidence = 3\n\
         effort = 4\n\
         score = \"3.0\"\n\
         decision = \"adopted\"\n\
         tiers = [\"F\"]\n\
         decision_text = \"Adopted [F]; KILL-KIR\"\n\
         kill_gates = [\"KILL-KIR\"]\n\n",
        fm_where.join(", ")
    ));
    if include_parked {
        out.push_str(&format!(
            "[[family]]\n\
             id = \"EV-P01\"\n\
             table = \"parked\"\n\
             family = \"Parked mechanism family\"\n\
             where = [{}]\n\
             impact = 2\n\
             confidence = 2\n\
             effort = 4\n\
             score = \"1.0\"\n\
             decision = \"parked\"\n\
             tiers = []\n\
             decision_text = \"Parked until profile shows need\"\n\
             reopen_on = \"M2 profile shows share above 20 percent\"\n\n",
            parked_where.join(", ")
        ));
    }
    out
}

fn minimal_clean_ctx() -> EvLintContext {
    let mut known_kill_gates = BTreeSet::new();
    known_kill_gates.insert("KILL-LEMMA".to_owned());
    known_kill_gates.insert("KILL-KIR".to_owned());
    known_kill_gates.insert("KILL-SKILL".to_owned());
    known_kill_gates.insert("KILL-MEGA".to_owned());
    EvLintContext {
        known_kill_gates,
        ..EvLintContext::default()
    }
}

#[test]
fn score_examples() {
    let cases = [
        ((4, 5, 1), "20.0"),
        ((3, 3, 4), "2.3"),
        ((5, 3, 4), "3.8"),
        ((5, 4, 3), "6.7"),
        ((4, 4, 3), "5.3"),
        ((3, 2, 4), "1.5"),
        ((2, 2, 3), "1.3"),
        ((2, 2, 5), "0.8"),
        ((3, 1, 5), "0.6"),
        ((2, 1, 5), "0.4"),
        ((1, 4, 3), "1.3"),
    ];
    for ((i, c, e), expected) in cases {
        let got = score(i, c, e).expect("valid factors in 1..=5");
        assert_eq!(
            got, expected,
            "score({i}, {c}, {e}) must equal {expected}, got {got}"
        );
    }
    assert!(score(0, 3, 3).is_err());
    assert!(score(3, 6, 3).is_err());
    assert!(score(3, 3, 0).is_err());
}

#[test]
fn score_half_rounds_away_from_zero() {
    // 3 * 3 / 4 = 2.25 -> must round half away from zero to "2.3", not "2.2".
    assert_eq!(score(3, 3, 4).expect("valid"), "2.3");
    assert_ne!(score(3, 3, 4).expect("valid"), "2.2");
    // Additional exact-half cases on the 1..=5 grid:
    // 5 * 3 / 4 = 3.75 -> "3.8"
    assert_eq!(score(5, 3, 4).expect("valid"), "3.8");
    // 1 * 1 / 4 = 0.25 -> "0.3"
    assert_eq!(score(1, 1, 4).expect("valid"), "0.3");
    // 5 * 1 / 4 = 1.25 -> "1.3"
    assert_eq!(score(5, 1, 4).expect("valid"), "1.3");
}

#[test]
fn real_tree_is_clean() {
    let root = repo_root();
    let reg_path = root.join(EV_MATRIX_REL);

    // 1. Live registries/ev_matrix.toml loads cleanly through the strict loader.
    let loaded = ev_matrix::load(&reg_path).expect("live registries/ev_matrix.toml must load");
    assert_eq!(loaded.schema, EV_MATRIX_SCHEMA);

    // 2. JSON Schema parses cleanly as valid JSON.
    let schema_bytes =
        fs::read(root.join("schemas/registries/ev_matrix.schema.json")).expect("read schema");
    let schema_doc = admit(&schema_bytes, &Limits::default()).expect("valid JSON schema");
    assert_eq!(
        schema_doc.value().get("$schema").and_then(|v| v.as_str()),
        Some("https://json-schema.org/draft/2020-12/schema")
    );

    // 3. Frozen 82-row kill_gates.tsv loads cleanly with exact count 82.
    let kg_path = root.join(KILL_GATES_FIXTURE_REL);
    let kg_src = fs::read_to_string(&kg_path).expect("read kill_gates.tsv");
    let kg_map = parse_kill_gates_tsv(&kg_src, &kg_path.display().to_string())
        .expect("parse kill_gates.tsv");
    assert_eq!(
        kg_map.len(),
        82,
        "kill_gates.tsv must hold 82 plan-time kill gates"
    );

    // 4. Lints on the live tree produce zero findings (only recorded skips until NAB-18..21 land).
    let report = lint_repo(&root).expect("lint live repo");
    assert!(
        report.is_clean(),
        "live registries/ev_matrix.toml must have zero findings, got: {:?}",
        report.findings
    );
    if loaded.families.is_empty() {
        assert!(
            report.has_skip(EvSkipKind::ConstructionTableEmpty),
            "empty tree should record ConstructionTableEmpty skips"
        );
    }

    // 5. Populated fixture holding rows from all three tables plus a Moonshot queue record loads cleanly.
    let mut populated = three_table_fixture(None, true);
    populated.push_str(
        "[[family]]\n\
         id = \"EV-F02\"\n\
         table = \"frontier-moonshot\"\n\
         family = \"Fused per-world step kernel\"\n\
         where = [\"§21.18\"]\n\
         impact = 3\n\
         confidence = 1\n\
         effort = 3\n\
         score = \"1.0\"\n\
         decision = \"admitted\"\n\
         tiers = [\"M\"]\n\
         decision_text = \"Admitted [M]; KILL-MEGA; queued\"\n\
         kill_gates = [\"KILL-MEGA\"]\n\
         queue = [\"MQ-01\"]\n\n\
         [[moonshot_queue]]\n\
         id = \"MQ-01\"\n\
         order = 1\n\
         item = \"Fused per-world step kernel\"\n\
         where = [\"§21.18\"]\n\
         pilot = \"Fuse kinematics, dynamics terms and one Newton iteration\"\n\
         pilot_gate = \"\"\n\
         kill_gate = \"KILL-MEGA\"\n\
         fallback = \"the staged step plan\"\n\
         milestone = \"M2\"\n\
         milestone_note = \"After the M2 profile\"\n\
         register_milestone = \"M1\"\n\
         waits_for = []\n\
         frontier_part_first = false\n\
         family = [\"EV-F02\"]\n\
         state = \"queued\"\n\
         feature_flag = \"spark-mega\"\n\
         epic = \"BD-410\"\n",
    );
    let parsed = ev_matrix::parse_str(&populated, "populated.toml")
        .expect("three-table + queue fixture must load");
    assert_eq!(parsed.families.len(), 4);
    assert_eq!(parsed.moonshot_queue.len(), 1);
    let pop_report = lint_str(&populated, "populated.toml", &minimal_clean_ctx()).expect("lint");
    assert!(
        pop_report.is_clean(),
        "clean populated fixture must have 0 findings, got {:?}",
        pop_report.findings
    );
    assert!(
        pop_report.skips.is_empty(),
        "complete populated fixture must have 0 skips, got {:?}",
        pop_report.skips
    );

    // 6. Partial-landing trees (e.g. only Solid landed, or Solid + Frontier landed) pass with zero findings.
    let solid_only = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-S01"
table = "solid"
family = "Inertia on the positive-definite cone"
where = ["C-03", "§11.5"]
impact = 4
confidence = 5
effort = 1
score = "20.0"
decision = "adopted"
tiers = ["S"]
decision_text = "Adopted [S]"
"#;
    let partial_report =
        lint_str(solid_only, "solid_only.toml", &minimal_clean_ctx()).expect("lint solid_only");
    assert!(
        partial_report.is_clean(),
        "partial tree (solid only) must have 0 findings, got {:?}",
        partial_report.findings
    );
    assert!(partial_report.has_skip(EvSkipKind::ConstructionTableEmpty));
}

#[test]
fn tables_sorted_descending() {
    let ctx = minimal_clean_ctx();

    // Unsorted: 3.0 precedes 5.0 in table solid -> loader refuses AND lint emits ev.unsorted.
    let unsorted_toml = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-S01"
table = "solid"
family = "Lower scoring row first"
where = ["§11.1"]
impact = 3
confidence = 2
effort = 2
score = "3.0"
decision = "adopted"
tiers = ["S"]
decision_text = "Adopted [S]"

[[family]]
id = "EV-S02"
table = "solid"
family = "Higher scoring row second"
where = ["§11.2"]
impact = 5
confidence = 2
effort = 2
score = "5.0"
decision = "adopted"
tiers = ["S"]
decision_text = "Adopted [S]"
"#;
    let load_err = ev_matrix::parse_str(unsorted_toml, "unsorted.toml")
        .expect_err("loader must refuse unsorted table");
    assert_eq!(load_err.code, EvMatrixErrorCode::Unsorted);

    let rep = lint_str(unsorted_toml, "unsorted.toml", &ctx).expect("parse_raw");
    assert!(rep.has_finding(EvFindingCode::Unsorted));
    assert_eq!(rep.summary.unsorted, 1);

    // Equal-score rows swapped (metamorphic relation): neither loader nor lint flags ev.unsorted.
    let tie_a = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-S01"
table = "solid"
family = "Tie row A"
where = ["§11.1"]
impact = 4
confidence = 5
effort = 1
score = "20.0"
decision = "adopted"
tiers = ["S"]
decision_text = "Adopted [S]"

[[family]]
id = "EV-S02"
table = "solid"
family = "Tie row B"
where = ["§11.2"]
impact = 4
confidence = 5
effort = 1
score = "20.0"
decision = "adopted"
tiers = ["S"]
decision_text = "Adopted [S]"
"#;
    let tie_b = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-S02"
table = "solid"
family = "Tie row B"
where = ["§11.2"]
impact = 4
confidence = 5
effort = 1
score = "20.0"
decision = "adopted"
tiers = ["S"]
decision_text = "Adopted [S]"

[[family]]
id = "EV-S01"
table = "solid"
family = "Tie row A"
where = ["§11.1"]
impact = 4
confidence = 5
effort = 1
score = "20.0"
decision = "adopted"
tiers = ["S"]
decision_text = "Adopted [S]"
"#;
    ev_matrix::parse_str(tie_a, "tie_a.toml").expect("tie_a loads");
    ev_matrix::parse_str(tie_b, "tie_b.toml").expect("tie_b loads");
    let rep_a = lint_str(tie_a, "tie_a.toml", &ctx).expect("lint tie_a");
    let rep_b = lint_str(tie_b, "tie_b.toml", &ctx).expect("lint tie_b");
    assert!(!rep_a.has_finding(EvFindingCode::Unsorted));
    assert!(!rep_b.has_finding(EvFindingCode::Unsorted));
    assert_eq!(rep_a.findings, rep_b.findings);
    assert_eq!(rep_a.summary, rep_b.summary);
}

#[test]
fn below_two_rule() {
    let ctx = minimal_clean_ctx();

    // 1. [F]-only frontier-moonshot row at 1.5 with no needed_by -> ev.below-two-unjustified.
    let f_only_no_need = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F44"
table = "frontier-moonshot"
family = "Tree-operator route"
where = ["§16.6"]
impact = 3
confidence = 2
effort = 4
score = "1.5"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F]"
"#;
    let rep = lint_str(f_only_no_need, "f_only.toml", &ctx).expect("lint");
    assert!(rep.has_finding(EvFindingCode::BelowTwoUnjustified));
    assert_eq!(rep.summary.below_two.frontier_moonshot, 1);

    // 2. Same [F]-only row WITH needed_by -> passes.
    let f_only_with_need = format!(
        "{f_only_no_need}needed_by = \"Hybrids above 64 degrees of freedom need tree-operator route\"\n"
    );
    let rep = lint_str(&f_only_with_need, "f_need.toml", &ctx).expect("lint");
    assert!(!rep.has_finding(EvFindingCode::BelowTwoUnjustified));
    assert!(rep.is_clean(), "expected clean, got {:?}", rep.findings);

    // 3. Solid row at 1.5 with no needed_by -> ev.below-two-unjustified; with needed_by -> passes.
    let solid_no_need = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-S99"
table = "solid"
family = "Hypothetical low-scoring solid row"
where = ["§16.6"]
impact = 3
confidence = 2
effort = 4
score = "1.5"
decision = "adopted"
tiers = ["S"]
decision_text = "Adopted [S]"
"#;
    let rep = lint_str(solid_no_need, "solid_no_need.toml", &ctx).expect("lint");
    assert!(rep.has_finding(EvFindingCode::BelowTwoUnjustified));
    let solid_with_need = format!("{solid_no_need}needed_by = \"Required by core spine\"\n");
    let rep = lint_str(&solid_with_need, "solid_need.toml", &ctx).expect("lint");
    assert!(!rep.has_finding(EvFindingCode::BelowTwoUnjustified));

    // 4. ["F", "M"] row at 1.3 -> passes (tier M justifies below-2.0).
    let fm_row = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F46"
table = "frontier-moonshot"
family = "Symmetry at the instant of contact"
where = ["§25.20"]
impact = 2
confidence = 2
effort = 3
score = "1.3"
decision = "adopted"
tiers = ["F", "M"]
decision_text = "[F] as a test; [M] as an amortization"
"#;
    let rep = lint_str(fm_row, "fm_row.toml", &ctx).expect("lint");
    assert!(!rep.has_finding(EvFindingCode::BelowTwoUnjustified));
    assert!(rep.is_clean(), "expected clean, got {:?}", rep.findings);

    // 5. Parked row at 0.4 -> passes.
    let parked_low = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-P43"
table = "parked"
family = "Continuation on the GPU with proof-checked root certificates"
where = ["§25.21.4"]
impact = 2
confidence = 1
effort = 5
score = "0.4"
decision = "rejected"
tiers = []
decision_text = "Rejected (C.2 entry 47); the CPU lane is [M]"
killed_idea = ["KI-47"]
"#;
    let rep = lint_str(parked_low, "parked_low.toml", &ctx).expect("lint");
    assert!(!rep.has_finding(EvFindingCode::BelowTwoUnjustified));
    assert!(rep.is_clean(), "expected clean, got {:?}", rep.findings);
    assert_eq!(rep.summary.below_two.parked, 1);
}

#[test]
fn construction_coverage() {
    let ctx = minimal_clean_ctx();

    // 1. Three-table fixture missing C-27 -> fails ev.construction-missing naming C-27.
    let missing_c27 = three_table_fixture(Some(27), true);
    let rep = lint_str(&missing_c27, "missing_c27.toml", &ctx).expect("lint");
    assert!(
        rep.findings
            .iter()
            .any(|f| f.code == EvFindingCode::ConstructionMissing && f.subject == "C-27"),
        "expected ev.construction-missing for C-27, got {:?}",
        rep.findings
    );

    // 2. Same fixture with `parked` table empty -> recorded skip naming `parked`, NO ev.construction-missing finding.
    let no_parked = three_table_fixture(Some(27), false);
    let rep_skip = lint_str(&no_parked, "no_parked.toml", &ctx).expect("lint");
    assert!(
        !rep_skip.has_finding(EvFindingCode::ConstructionMissing),
        "empty parked table must suppress ev.construction-missing, got {:?}",
        rep_skip.findings
    );
    assert!(
        rep_skip.skips.iter().any(|s| {
            s.kind == EvSkipKind::ConstructionTableEmpty
                && s.subject == "C-27"
                && s.detail.contains("parked")
        }),
        "expected ConstructionTableEmpty skip for C-27 naming parked, got {:?}",
        rep_skip.skips
    );

    // 3. Complete three-table fixture covering C-16..=C-40 -> clean.
    let full = three_table_fixture(None, true);
    let rep_full = lint_str(&full, "full.toml", &ctx).expect("lint");
    assert!(
        rep_full.is_clean(),
        "complete C-16..=C-40 fixture must be clean, got {:?}",
        rep_full.findings
    );
}

#[test]
fn queue_before_queue_records() {
    let ctx = minimal_clean_ctx();

    // 1. Row listing MQ-16 with NO [[moonshot_queue]] record -> recorded skip, 0 findings.
    let before_queue = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F45"
table = "frontier-moonshot"
family = "Skill transport"
where = ["§22.10", "§25.11"]
impact = 3
confidence = 2
effort = 4
score = "1.5"
decision = "admitted"
tiers = ["M"]
decision_text = "Admitted [M]; KILL-SKILL; queued"
kill_gates = ["KILL-SKILL"]
queue = ["MQ-16"]
"#;
    let rep = lint_str(before_queue, "before_queue.toml", &ctx).expect("lint");
    assert!(
        rep.is_clean(),
        "expected clean before queue lands, got {:?}",
        rep.findings
    );
    assert!(
        rep.skips
            .iter()
            .any(|s| s.kind == EvSkipKind::QueueNotLanded && s.detail.contains("MQ-16")),
        "expected QueueNotLanded skip mentioning MQ-16, got {:?}",
        rep.skips
    );

    // 2. Adding MQ-16 whose `family` does NOT name EV-F45 -> ev.queue-mismatch!
    let mismatched_queue = format!(
        "{before_queue}\n\
         [[moonshot_queue]]\n\
         id = \"MQ-16\"\n\
         order = 16\n\
         item = \"Skill transport through a physical interface\"\n\
         where = [\"§25.11\"]\n\
         pilot = \"The tray interface\"\n\
         kill_gate = \"KILL-SKILL\"\n\
         fallback = \"family policies\"\n\
         milestone = \"M8\"\n\
         family = []\n\
         state = \"queued\"\n"
    );
    let rep_bad = lint_str(&mismatched_queue, "mismatched_queue.toml", &ctx).expect("lint");
    assert!(
        rep_bad.has_finding(EvFindingCode::QueueMismatch),
        "expected ev.queue-mismatch when MQ-16 family omits EV-F45, got {:?}",
        rep_bad.findings
    );

    // 3. Matching MQ-16 naming EV-F45 + a standalone queue item with family = [] -> clean!
    let matched_queue = format!(
        "{before_queue}\n\
         [[moonshot_queue]]\n\
         id = \"MQ-16\"\n\
         order = 16\n\
         item = \"Skill transport through a physical interface\"\n\
         where = [\"§25.11\"]\n\
         pilot = \"The tray interface\"\n\
         kill_gate = \"KILL-SKILL\"\n\
         fallback = \"family policies\"\n\
         milestone = \"M8\"\n\
         family = [\"EV-F45\"]\n\
         state = \"queued\"\n\n\
         [[moonshot_queue]]\n\
         id = \"MQ-05\"\n\
         order = 5\n\
         item = \"Persistent ruts and footprints\"\n\
         where = [\"§18.10\"]\n\
         pilot = \"The leak fixture\"\n\
         fallback = \"Off; terrain resets each episode\"\n\
         milestone = \"M6\"\n\
         family = []\n\
         state = \"queued\"\n"
    );
    let rep_ok = lint_str(&matched_queue, "matched_queue.toml", &ctx).expect("lint");
    assert!(
        rep_ok.is_clean(),
        "expected clean matched queue, got {:?}",
        rep_ok.findings
    );
    assert_eq!(rep_ok.summary.queue_items, 2);

    // 4. An admitted/queued row with empty `queue = []` fails ev.queue-mismatch EVEN before [[moonshot_queue]] lands!
    let admitted_empty = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F45"
table = "frontier-moonshot"
family = "Skill transport"
where = ["§22.10"]
impact = 3
confidence = 2
effort = 4
score = "1.5"
decision = "admitted"
tiers = ["M"]
decision_text = "Admitted [M]; queued"
queue = []
"#;
    let rep_empty = lint_str(admitted_empty, "admitted_empty.toml", &ctx).expect("lint");
    assert!(rep_empty.has_finding(EvFindingCode::QueueMismatch));
}

#[test]
fn history_unlocks_frozen_copy() {
    let tsv = "# frozen test fixture\n\
               EV-F26\tDerived kernels\tC-14\t4\t3\t4\t3.0\tAdopted [F]; KILL-KIR\n";
    let frozen_vec =
        parse_frozen_table_tsv(tsv, EvTable::FrontierMoonshot, "fm.tsv").expect("parse frozen tsv");
    let mut ctx = minimal_clean_ctx();
    for r in frozen_vec {
        ctx.frozen_rows.insert(r.id.clone(), r);
    }

    // 1. Confidence changed (3 -> 2, score 3.0 -> 2.0) with NO history -> ev.carried-changed-silently.
    let changed_no_hist = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F26"
table = "frontier-moonshot"
family = "Derived kernels"
where = ["C-14"]
impact = 4
confidence = 2
effort = 4
score = "2.0"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F]; KILL-KIR"
kill_gates = ["KILL-KIR"]
carried = true
"#;
    let rep = lint_str(changed_no_hist, "changed_no_hist.toml", &ctx).expect("lint");
    assert!(rep.has_finding(EvFindingCode::CarriedChangedSilently));

    // 2. With history entry carrying new factors and non-empty evidence -> passes!
    let changed_with_hist = format!(
        "{changed_no_hist}\n\
         [[family.history]]\n\
         exit = \"M1\"\n\
         impact = 4\n\
         confidence = 2\n\
         effort = 4\n\
         score = \"2.0\"\n\
         decision = \"adopted\"\n\
         reason = \"M1 pilot narrowed ceiling\"\n\
         evidence = [\"GATE-SPARK-05\"]\n\
         session = \"sweep-m1-independent\"\n"
    );
    let rep_ok = lint_str(&changed_with_hist, "changed_with_hist.toml", &ctx).expect("lint");
    assert!(
        rep_ok.is_clean(),
        "evidence-backed history must unlock frozen copy, got {:?}",
        rep_ok.findings
    );

    // 3. Decision text with "fell back to …" appended fails WITHOUT history and passes ONLY WITH history.
    let fallback_no_hist = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F26"
table = "frontier-moonshot"
family = "Derived kernels"
where = ["C-14"]
impact = 4
confidence = 2
effort = 4
score = "2.0"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F]; KILL-KIR; fell back to hand-written kernels"
kill_gates = ["KILL-KIR"]
"#;
    let rep_fb_bad = lint_str(fallback_no_hist, "fb_no_hist.toml", &ctx).expect("lint");
    assert!(rep_fb_bad.has_finding(EvFindingCode::CarriedChangedSilently));

    let fallback_with_hist = format!(
        "{fallback_no_hist}\n\
         [[family.history]]\n\
         exit = \"M2\"\n\
         impact = 4\n\
         confidence = 2\n\
         effort = 4\n\
         score = \"2.0\"\n\
         decision = \"adopted\"\n\
         reason = \"KILL-KIR fired at M2\"\n\
         evidence = [\"ADR-KILL-KIR\"]\n\
         session = \"sweep-m2\"\n"
    );
    let rep_fb_ok = lint_str(&fallback_with_hist, "fb_with_hist.toml", &ctx).expect("lint");
    assert!(
        rep_fb_ok.is_clean(),
        "fallback suffix must pass with evidence-backed history, got {:?}",
        rep_fb_ok.findings
    );

    // 4. Arbitrary rewrite of decision_text still fails even with history.
    let rewritten_text = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F26"
table = "frontier-moonshot"
family = "Derived kernels"
where = ["C-14"]
impact = 4
confidence = 2
effort = 4
score = "2.0"
decision = "adopted"
tiers = ["F"]
decision_text = "Completely rewritten decision prose"
kill_gates = ["KILL-KIR"]

[[family.history]]
exit = "M2"
impact = 4
confidence = 2
effort = 4
score = "2.0"
decision = "adopted"
reason = "Updated"
evidence = ["ADR-KILL-KIR"]
"#;
    let rep_rewrite = lint_str(rewritten_text, "rewritten.toml", &ctx).expect("lint");
    assert!(rep_rewrite.has_finding(EvFindingCode::CarriedChangedSilently));

    // 5. Multi-entry history: M1 rescores factors, M2 fires kill gate and moves to parked without re-stating factors.
    let multi_move = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F26"
table = "parked"
family = "Derived kernels"
where = ["C-14"]
impact = 4
confidence = 2
effort = 4
score = "2.0"
decision = "parked"
tiers = ["F"]
decision_text = "Adopted [F]; KILL-KIR; fell back to hand-written kernels"
kill_gates = ["KILL-KIR"]
reopen_on = "New kernel backend removes bottleneck"

[[family.history]]
exit = "M1"
impact = 4
confidence = 2
effort = 4
score = "2.0"
decision = "adopted"
reason = "M1 pilot narrowed ceiling"
evidence = ["GATE-SPARK-05"]

[[family.history]]
exit = "M2"
decision = "parked"
reason = "KILL-KIR fired at M2"
evidence = ["ADR-KILL-KIR"]
move = "frontier-moonshot → parked"
"#;
    let rep_multi = lint_str(multi_move, "multi_move.toml", &ctx).expect("lint multi_move");
    assert!(
        rep_multi.is_clean(),
        "multi-entry factor rescore + subsequent move must pass, got {:?}",
        rep_multi.findings
    );
}

#[test]
fn history_edited_against_base() {
    let base_toml = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F26"
table = "frontier-moonshot"
family = "Derived kernels"
where = ["C-14"]
impact = 4
confidence = 2
effort = 4
score = "2.0"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F]; KILL-KIR"
kill_gates = ["KILL-KIR"]

[[family.history]]
exit = "M1"
impact = 4
confidence = 2
effort = 4
score = "2.0"
decision = "adopted"
reason = "Original M1 sweep reason"
evidence = ["GATE-SPARK-05"]
session = "sweep-m1"
"#;
    let base_matrix = ev_matrix::parse_str(base_toml, "base.toml").expect("parse base");
    let mut ctx = minimal_clean_ctx();
    ctx.base_matrix = Some(base_matrix);

    // 1. Editing the existing history entry triggers ev.history-edited.
    let edited_toml = base_toml.replace("Original M1 sweep reason", "Rewritten M1 sweep reason");
    let rep_edit = lint_str(&edited_toml, "edited.toml", &ctx).expect("lint edited");
    assert!(rep_edit.has_finding(EvFindingCode::HistoryEdited));

    // 2. Removing the history entry triggers ev.history-edited.
    let removed_toml = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F26"
table = "frontier-moonshot"
family = "Derived kernels"
where = ["C-14"]
impact = 4
confidence = 2
effort = 4
score = "2.0"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F]; KILL-KIR"
kill_gates = ["KILL-KIR"]
"#;
    let rep_rm = lint_str(removed_toml, "removed.toml", &ctx).expect("lint removed");
    assert!(rep_rm.has_finding(EvFindingCode::HistoryEdited));

    // 3. Appending a new valid history entry passes cleanly.
    let appended_toml = format!(
        "{base_toml}\n\
         [[family.history]]\n\
         exit = \"M2\"\n\
         unchanged = true\n\
         looked_at = [\"GATE-SPARK-06\"]\n\
         session = \"sweep-m2\"\n"
    );
    let rep_app = lint_str(&appended_toml, "appended.toml", &ctx).expect("lint appended");
    assert!(
        !rep_app.has_finding(EvFindingCode::HistoryEdited),
        "appending history must not fire ev.history-edited, got {:?}",
        rep_app.findings
    );
    assert!(rep_app.is_clean());

    // 4. Exercise real git base lookup (HEAD when dirty, HEAD~1 when clean) in an isolated temp repo.
    let tmp = fresh_dir("git_base");
    fs::create_dir_all(tmp.join("registries")).expect("mkdir registries");
    let run_git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&tmp)
            .args(args)
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run_git(&["init", "-q"]);
    run_git(&["config", "user.email", "test@franken.local"]);
    run_git(&["config", "user.name", "Test"]);
    fs::write(tmp.join(EV_MATRIX_REL), base_toml).expect("write base");
    run_git(&["add", EV_MATRIX_REL]);
    run_git(&["commit", "-q", "-m", "init ev_matrix"]);

    // Working tree differs from HEAD -> base must be HEAD.
    fs::write(tmp.join(EV_MATRIX_REL), &edited_toml).expect("write dirty edit");
    let dirty_base = load_base_from_git(&tmp, EV_MATRIX_REL).expect("load dirty git base");
    let EvGitBase::Present(dirty_mat) = dirty_base else {
        panic!("expected Present base for dirty edit, got {dirty_base:?}");
    };
    assert_eq!(
        dirty_mat.families[0].history[0].reason,
        "Original M1 sweep reason"
    );

    // Commit the edit -> working tree clean -> base must be HEAD~1 (which still has original reason).
    run_git(&["add", EV_MATRIX_REL]);
    run_git(&["commit", "-q", "-m", "edit history"]);
    let clean_base = load_base_from_git(&tmp, EV_MATRIX_REL).expect("load clean git base");
    let EvGitBase::Present(clean_mat) = clean_base else {
        panic!("expected Present base at HEAD~1, got {clean_base:?}");
    };
    assert_eq!(
        clean_mat.families[0].history[0].reason,
        "Original M1 sweep reason"
    );
}

#[test]
fn planted_findings() {
    let mut covered: BTreeSet<EvFindingCode> = BTreeSet::new();

    // 1. ev.score-mismatch ("2.2" for 3,3,4)
    {
        let doc = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F37"
table = "frontier-moonshot"
family = "Trapezoidal variational step"
where = ["C-36"]
impact = 3
confidence = 3
effort = 4
score = "2.2"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F]"
"#;
        let rep = lint_str(doc, "score_mismatch.toml", &minimal_clean_ctx()).expect("lint");
        assert!(rep.has_finding(EvFindingCode::ScoreMismatch));
        covered.insert(EvFindingCode::ScoreMismatch);
    }

    // 2. ev.unsorted
    {
        let doc = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-S01"
table = "solid"
family = "Lower"
where = ["§11.1"]
impact = 2
confidence = 2
effort = 2
score = "2.0"
decision = "adopted"
tiers = ["S"]
decision_text = "Adopted [S]"

[[family]]
id = "EV-S02"
table = "solid"
family = "Higher"
where = ["§11.2"]
impact = 4
confidence = 5
effort = 1
score = "20.0"
decision = "adopted"
tiers = ["S"]
decision_text = "Adopted [S]"
"#;
        let rep = lint_str(doc, "unsorted.toml", &minimal_clean_ctx()).expect("lint");
        assert!(rep.has_finding(EvFindingCode::Unsorted));
        covered.insert(EvFindingCode::Unsorted);
    }

    // 3. ev.below-two-unjustified
    {
        let doc = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-S98"
table = "solid"
family = "Unjustified low Solid"
where = ["§11.1"]
impact = 3
confidence = 2
effort = 4
score = "1.5"
decision = "adopted"
tiers = ["S"]
decision_text = "Adopted [S]"
"#;
        let rep = lint_str(doc, "below_two.toml", &minimal_clean_ctx()).expect("lint");
        assert!(rep.has_finding(EvFindingCode::BelowTwoUnjustified));
        covered.insert(EvFindingCode::BelowTwoUnjustified);
    }

    // 4. ev.carried-changed-silently
    {
        let mut ctx = minimal_clean_ctx();
        ctx.frozen_rows.insert(
            "EV-F40".to_owned(),
            FrozenRow {
                table: EvTable::FrontierMoonshot,
                id: "EV-F40".to_owned(),
                family: "Connection-curvature oracle".to_owned(),
                where_col: "C-08".to_owned(),
                impact: 2,
                confidence: 3,
                effort: 3,
                score: "2.0".to_owned(),
                decision_text: "Adopted [F]; rescored from 3.0".to_owned(),
            },
        );
        let doc = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F40"
table = "frontier-moonshot"
family = "Connection-curvature oracle"
where = ["C-08"]
impact = 3
confidence = 3
effort = 3
score = "3.0"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F]; rescored from 3.0"
carried = true
rescored_from = "3.0"
"#;
        let rep = lint_str(doc, "carried.toml", &ctx).expect("lint");
        assert!(rep.has_finding(EvFindingCode::CarriedChangedSilently));
        covered.insert(EvFindingCode::CarriedChangedSilently);
    }

    // 5. ev.construction-missing
    {
        let doc = three_table_fixture(Some(27), true);
        let rep = lint_str(&doc, "construction_missing.toml", &minimal_clean_ctx()).expect("lint");
        assert!(rep.has_finding(EvFindingCode::ConstructionMissing));
        covered.insert(EvFindingCode::ConstructionMissing);
    }

    // 6. ev.kill-gate-unknown (both unknown ID AND frozen ID absent after milestone exit; also verify skip before exit)
    {
        let doc_unknown = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F01"
table = "frontier-moonshot"
family = "Bogus kill gate"
where = ["§11.1"]
impact = 4
confidence = 3
effort = 4
score = "3.0"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F]; KILL-DOES-NOT-EXIST"
kill_gates = ["KILL-DOES-NOT-EXIST"]
"#;
        let rep = lint_str(doc_unknown, "kg_unknown.toml", &minimal_clean_ctx()).expect("lint");
        assert!(rep.has_finding(EvFindingCode::KillGateUnknown));
        assert_eq!(rep.summary.kill_gates_unresolved, 1);

        // Frozen kill gate absent from gates.toml: skip before M1 exit, finding once M1 exit exists.
        let mut ctx_pending = EvLintContext::default();
        ctx_pending.frozen_kill_gates.insert(
            "KILL-KIR".to_owned(),
            FrozenKillGate {
                id: "KILL-KIR".to_owned(),
                ledger_group: "body".to_owned(),
                milestone: "M1".to_owned(),
            },
        );
        let doc_frozen = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F26"
table = "frontier-moonshot"
family = "Derived kernels"
where = ["C-14"]
impact = 4
confidence = 3
effort = 4
score = "3.0"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F]; KILL-KIR"
kill_gates = ["KILL-KIR"]
"#;
        let rep_skip = lint_str(doc_frozen, "kg_skip.toml", &ctx_pending).expect("lint");
        assert!(!rep_skip.has_finding(EvFindingCode::KillGateUnknown));
        assert!(rep_skip.has_skip(EvSkipKind::KillGateLedgerPending));
        assert_eq!(rep_skip.summary.kill_gates_skipped, 1);

        let mut ctx_exited = ctx_pending;
        ctx_exited.exited_milestones.insert("M1".to_owned());
        let rep_after_exit = lint_str(doc_frozen, "kg_after_exit.toml", &ctx_exited).expect("lint");
        assert!(rep_after_exit.has_finding(EvFindingCode::KillGateUnknown));
        assert_eq!(rep_after_exit.summary.kill_gates_unresolved, 1);
        covered.insert(EvFindingCode::KillGateUnknown);
    }

    // 7. ev.rejected-without-reason
    {
        let doc = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-P39"
table = "parked"
family = "Persistent homology of configuration spaces"
where = []
impact = 1
confidence = 2
effort = 4
score = "0.5"
decision = "rejected"
tiers = []
decision_text = "Rejected"
"#;
        let rep = lint_str(doc, "rejected_no_reason.toml", &minimal_clean_ctx()).expect("lint");
        assert!(rep.has_finding(EvFindingCode::RejectedWithoutReason));
        covered.insert(EvFindingCode::RejectedWithoutReason);
    }

    // 8. ev.parked-without-reopen
    {
        let doc = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-P21"
table = "parked"
family = "Path signatures as telemetry features"
where = []
impact = 2
confidence = 2
effort = 3
score = "1.3"
decision = "parked"
tiers = []
decision_text = "Parked"
"#;
        let rep = lint_str(doc, "parked_no_reopen.toml", &minimal_clean_ctx()).expect("lint");
        assert!(rep.has_finding(EvFindingCode::ParkedWithoutReopen));
        covered.insert(EvFindingCode::ParkedWithoutReopen);
    }

    // 9. ev.tier-table-mismatch
    {
        let doc = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F03"
table = "frontier-moonshot"
family = "Wrong leading tier"
where = ["C-12"]
impact = 4
confidence = 4
effort = 2
score = "8.0"
decision = "adopted"
tiers = ["S", "F"]
decision_text = "Adopted [S] and [F]"
"#;
        let rep = lint_str(doc, "tier_mismatch.toml", &minimal_clean_ctx()).expect("lint");
        assert!(rep.has_finding(EvFindingCode::TierTableMismatch));
        covered.insert(EvFindingCode::TierTableMismatch);
    }

    // 10. ev.queue-mismatch
    {
        let doc = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F58"
table = "frontier-moonshot"
family = "Fused per-world step kernel"
where = ["§21.18"]
impact = 3
confidence = 1
effort = 3
score = "1.0"
decision = "admitted"
tiers = ["M"]
decision_text = "Admitted [M]; queued"
queue = []
"#;
        let rep = lint_str(doc, "queue_mismatch.toml", &minimal_clean_ctx()).expect("lint");
        assert!(rep.has_finding(EvFindingCode::QueueMismatch));
        covered.insert(EvFindingCode::QueueMismatch);
    }

    // 11. ev.history-edited
    {
        let base_doc = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F26"
table = "frontier-moonshot"
family = "Derived kernels"
where = ["C-14"]
impact = 4
confidence = 3
effort = 4
score = "3.0"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F]"

[[family.history]]
exit = "M1"
unchanged = true
looked_at = ["GATE-SPARK-05"]
"#;
        let mut ctx = minimal_clean_ctx();
        ctx.base_matrix = Some(ev_matrix::parse_str(base_doc, "base.toml").expect("parse base"));
        let edited_doc = base_doc.replace("GATE-SPARK-05", "GATE-SPARK-99");
        let rep = lint_str(&edited_doc, "hist_edited.toml", &ctx).expect("lint");
        assert!(rep.has_finding(EvFindingCode::HistoryEdited));
        covered.insert(EvFindingCode::HistoryEdited);
    }

    // 12. ev.history-without-evidence (both lint finding AND strict loader refusal)
    {
        let doc = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F26"
table = "frontier-moonshot"
family = "Derived kernels"
where = ["C-14"]
impact = 4
confidence = 3
effort = 4
score = "3.0"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F]"

[[family.history]]
exit = "M1"
impact = 4
confidence = 3
effort = 4
score = "3.0"
evidence = []
unchanged = false
"#;
        let load_err = ev_matrix::parse_str(doc, "hist_no_ev.toml")
            .expect_err("loader must refuse history without evidence");
        assert_eq!(load_err.code, EvMatrixErrorCode::HistoryWithoutEvidence);

        let rep = lint_str(doc, "hist_no_ev.toml", &minimal_clean_ctx()).expect("lint");
        assert!(rep.has_finding(EvFindingCode::HistoryWithoutEvidence));

        // Also check unchanged = true with empty looked_at is refused.
        let doc_unchanged = doc.replace("unchanged = false", "unchanged = true\nlooked_at = []");
        let load_err2 = ev_matrix::parse_str(&doc_unchanged, "hist_unchanged_empty.toml")
            .expect_err("loader must refuse unchanged history with empty looked_at");
        assert_eq!(load_err2.code, EvMatrixErrorCode::HistoryWithoutEvidence);
        let rep2 = lint_str(
            &doc_unchanged,
            "hist_unchanged_empty.toml",
            &minimal_clean_ctx(),
        )
        .expect("lint");
        assert!(rep2.has_finding(EvFindingCode::HistoryWithoutEvidence));

        covered.insert(EvFindingCode::HistoryWithoutEvidence);
    }

    // 13. ev.queue-unrecorded-change (NAB-21)
    {
        let doc = r#"schema = "frob.evmatrix/1"

[[moonshot_queue]]
id = "MQ-04"
order = 3
item = "Tactile hands: micro-patch contact pads"
where = ["§14.10", "§18.17"]
pilot = "A fingertip pad as 2 × 2 and 4 × 4 four-dimensional contacts"
fallback = "One patch per pad"
milestone = "M6"
state = "queued"
"#;
        let load_err = ev_matrix::parse_str(doc, "queue_unrecorded.toml")
            .expect_err("loader must refuse unrecorded queue order change");
        assert_eq!(load_err.code, EvMatrixErrorCode::QueueUnrecordedChange);
        let rep = lint_str(doc, "queue_unrecorded.toml", &minimal_clean_ctx()).expect("lint");
        assert!(rep.has_finding(EvFindingCode::QueueUnrecordedChange));
        covered.insert(EvFindingCode::QueueUnrecordedChange);
    }

    // 14. ev.queue-second-copy (NAB-21)
    {
        let mut ctx = minimal_clean_ctx();
        ctx.second_queue_copies
            .push("registries/moonshots.toml".to_owned());
        let doc = "schema = \"frob.evmatrix/1\"\n";
        let rep = lint_str(doc, "second_copy.toml", &ctx).expect("lint");
        assert!(rep.has_finding(EvFindingCode::QueueSecondCopy));
        covered.insert(EvFindingCode::QueueSecondCopy);
    }

    // 15. ev.queue-missing-fallback (NAB-21)
    {
        let doc = r#"schema = "frob.evmatrix/1"

[[moonshot_queue]]
id = "MQ-04"
order = 4
item = "Tactile hands: micro-patch contact pads"
where = ["§14.10", "§18.17"]
pilot = "A fingertip pad as 2 × 2 and 4 × 4 four-dimensional contacts"
kill_gate = ""
fallback = ""
milestone = "M6"
state = "queued"
"#;
        let load_err = ev_matrix::parse_str(doc, "queue_no_fallback.toml")
            .expect_err("loader must refuse queue item with neither kill_gate nor fallback");
        assert_eq!(load_err.code, EvMatrixErrorCode::QueueMissingFallback);
        let rep = lint_str(doc, "queue_no_fallback.toml", &minimal_clean_ctx()).expect("lint");
        assert!(rep.has_finding(EvFindingCode::QueueMissingFallback));
        covered.insert(EvFindingCode::QueueMissingFallback);
    }

    let expected_all: BTreeSet<EvFindingCode> = EvFindingCode::ALL.into_iter().collect();
    assert_eq!(
        covered, expected_all,
        "planted_findings must exercise all 15 finding codes"
    );
}

#[test]
fn print_summary() {
    let root = repo_root();
    let report = lint_repo(&root).expect("lint live repo");
    assert!(
        report.is_clean(),
        "live repo must be clean: {:?}",
        report.findings
    );

    // 1. Honor FROB_EV_SUMMARY when set (writes nothing when unset).
    let maybe_written =
        write_summary_if_env_set(&report.summary).expect("write_summary_if_env_set");
    if std::env::var_os(EV_SUMMARY_ENV).is_some_and(|v| !v.is_empty()) {
        let out_path = maybe_written.expect("must return written path when FROB_EV_SUMMARY is set");
        assert!(
            out_path.is_file(),
            "summary file must exist at {}",
            out_path.display()
        );
        let bytes = fs::read(&out_path).expect("read written summary");
        validate_summary_json(&bytes);
    } else {
        assert!(
            maybe_written.is_none(),
            "must write nothing when FROB_EV_SUMMARY is unset"
        );
    }

    // 2. Always verify canonical summary serialization & schema into an isolated scratch file.
    let scratch = fresh_dir("summary").join("summary.json");
    write_summary_to_path(&report.summary, &scratch).expect("write scratch summary");
    let bytes = fs::read(&scratch).expect("read scratch summary");
    validate_summary_json(&bytes);

    // 3. D0 determinism: rendering twice produces identical bytes.
    let a = report.summary.to_canonical_json().expect("json a");
    let b = report.summary.to_canonical_json().expect("json b");
    assert_eq!(a, b);
}

fn validate_summary_json(bytes: &[u8]) {
    let doc = admit(bytes, &Limits::default()).expect("summary must be valid canonical JSON");
    let obj = doc.value();
    assert_eq!(
        obj.get("schema").and_then(|v| v.as_str()),
        Some(EV_SUMMARY_SCHEMA)
    );
    for key in ["families", "below_two"] {
        let sub = obj.get(key).expect("nested table-count object must exist");
        for tbl in ["solid", "frontier-moonshot", "parked"] {
            assert!(
                sub.get(tbl).and_then(|v| v.as_int53().ok()).is_some(),
                "summary.{key}.{tbl} must be an integer"
            );
        }
    }
    for key in [
        "score_mismatches",
        "unsorted",
        "constructions_missing",
        "kill_gates_named",
        "kill_gates_unresolved",
        "kill_gates_skipped",
        "queue_items",
    ] {
        assert!(
            obj.get(key).and_then(|v| v.as_int53().ok()).is_some(),
            "summary.{key} must be an integer"
        );
    }
    let allowed: BTreeSet<&str> = [
        "schema",
        "families",
        "score_mismatches",
        "unsorted",
        "below_two",
        "constructions_missing",
        "kill_gates_named",
        "kill_gates_unresolved",
        "kill_gates_skipped",
        "queue_items",
    ]
    .into_iter()
    .collect();
    let actual_keys: BTreeSet<&str> = obj
        .as_object()
        .expect("root JSON object")
        .iter()
        .map(|m| m.name.as_str())
        .collect();
    assert_eq!(
        actual_keys, allowed,
        "summary JSON must match exact NAB-17 key set"
    );
}

mod frontier_moonshot {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::PathBuf;

    use frob_conformance::ev_matrix::{
        EV_FIXTURES_DIR_REL, EvFindingCode, EvLintContext, lint_repo, lint_str,
        load_context_from_repo, parse_frozen_table_tsv,
    };
    use frob_core::registry::ev_matrix::{
        self, EV_MATRIX_REL, EvDecision, EvMatrix, EvTable, EvTier, FamilyRow,
    };

    fn root() -> PathBuf {
        super::repo_root()
    }

    fn load_live_matrix() -> EvMatrix {
        let path = root().join(EV_MATRIX_REL);
        ev_matrix::load(&path).expect("registries/ev_matrix.toml must load cleanly")
    }

    fn fm_rows(matrix: &EvMatrix) -> Vec<&FamilyRow> {
        matrix
            .families_in_table(EvTable::FrontierMoonshot)
            .collect()
    }

    fn load_frozen_fm() -> Vec<frob_conformance::ev_matrix::FrozenRow> {
        let path = root()
            .join(EV_FIXTURES_DIR_REL)
            .join("frontier_moonshot.tsv");
        let src = fs::read_to_string(&path).expect("frontier_moonshot.tsv must be readable");
        parse_frozen_table_tsv(&src, EvTable::FrontierMoonshot, &path.display().to_string())
            .expect("frontier_moonshot.tsv must parse cleanly")
    }

    #[test]
    fn count_is_59() {
        let matrix = load_live_matrix();
        let rows = fm_rows(&matrix);
        assert_eq!(
            rows.len(),
            59,
            "frontier-moonshot table must hold exactly 59 rows"
        );
        let expected_ids: Vec<String> = (1..=59).map(|i| format!("EV-F{i:02}")).collect();
        let actual_ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
        assert_eq!(actual_ids, expected_ids);

        let report = lint_repo(&root()).expect("lint live repo");
        assert!(
            report.is_clean(),
            "live registries/ev_matrix.toml must pass all NAB-17 lints cleanly, got: {:?}",
            report.findings
        );
        assert_eq!(report.summary.families.frontier_moonshot, 59);
    }

    #[test]
    fn order_matches_frozen_list() {
        let matrix = load_live_matrix();
        let rows = fm_rows(&matrix);
        let frozen = load_frozen_fm();
        assert_eq!(frozen.len(), 59);
        assert_eq!(rows.len(), frozen.len());

        for (row, frow) in rows.iter().zip(frozen.iter()) {
            assert_eq!(row.id, frow.id, "row order mismatch at {}", row.id);
            assert_eq!(
                row.family, frow.family,
                "family name mismatch at {}",
                row.id
            );
            assert_eq!(
                row.where_refs.join("; "),
                frow.where_col,
                "where column mismatch at {}",
                row.id
            );
        }
    }

    #[test]
    fn scores() {
        let matrix = load_live_matrix();
        let rows = fm_rows(&matrix);
        assert_eq!(rows.len(), 59);

        // Every printed score equals derived half-away-from-zero score; table sorted descending.
        for row in &rows {
            assert_eq!(
                row.score,
                row.derived_score(),
                "{} printed score differs from derived",
                row.id
            );
        }
        for pair in rows.windows(2) {
            assert!(
                pair[1].derived_score_tenths() <= pair[0].derived_score_tenths(),
                "frontier-moonshot unsorted: {} ({}) precedes {} ({})",
                pair[0].id,
                pair[0].score,
                pair[1].id,
                pair[1].score
            );
        }

        // First two rows score 12.0; last row scores 0.6.
        assert_eq!(rows[0].score, "12.0");
        assert_eq!(rows[1].score, "12.0");
        assert_eq!(rows[58].score, "0.6");

        // Six spot values named in NAB-19 test plan.
        let spot_cases: [(&str, (u8, u8, u8), &str); 6] = [
            ("EV-F07", (5, 3, 3), "5.0"),
            ("EV-F21", (5, 3, 4), "3.8"),
            ("EV-F37", (3, 3, 4), "2.3"),
            ("EV-F58", (2, 2, 5), "0.8"),
            ("EV-F59", (3, 1, 5), "0.6"),
            ("EV-F57", (3, 1, 3), "1.0"),
        ];
        for (id, (imp, conf, eff), expected_score) in spot_cases {
            let row = matrix.family_by_id(id).expect("expected spot family row");
            assert_eq!(
                (row.impact, row.confidence, row.effort),
                (imp, conf, eff),
                "factors mismatch on {id}"
            );
            assert_eq!(row.score, expected_score, "score mismatch on {id}");
            assert_eq!(row.derived_score(), expected_score);
        }
    }

    #[test]
    fn sixteen_below_two() {
        let matrix = load_live_matrix();
        let rows = fm_rows(&matrix);

        let below_two: Vec<&FamilyRow> = rows.into_iter().filter(|r| r.is_below_two()).collect();
        assert_eq!(below_two.len(), 16, "exactly 16 rows must score below 2.0");
        let expected_ids: Vec<String> = (44..=59).map(|i| format!("EV-F{i:02}")).collect();
        let actual_ids: Vec<String> = below_two.iter().map(|r| r.id.clone()).collect();
        assert_eq!(actual_ids, expected_ids);

        let mut moonshot_count = 0usize;
        let mut needed_by_ids = Vec::new();
        for row in &below_two {
            if row.tiers.contains(&EvTier::M) {
                moonshot_count += 1;
            } else {
                assert!(
                    !row.needed_by.trim().is_empty(),
                    "{} below 2.0 without tier M must carry non-empty needed_by",
                    row.id
                );
                needed_by_ids.push(row.id.as_str());
            }
        }
        assert_eq!(moonshot_count, 14);
        assert_eq!(needed_by_ids, vec!["EV-F44", "EV-F48"]);

        // Negative control: an [F]-only row at 1.5 with no `needed_by` fails `ev.below-two-unjustified`.
        let bad = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F44"
table = "frontier-moonshot"
family = "Tree-operator route without justification"
where = ["§16.6"]
impact = 3
confidence = 2
effort = 4
score = "1.5"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F]; KILL-TREEOP"
kill_gates = ["KILL-TREEOP"]
"#;
        let mut ctx = EvLintContext::default();
        ctx.known_kill_gates.insert("KILL-TREEOP".to_owned());
        let rep = lint_str(bad, "below_two_bad.toml", &ctx).expect("lint bad fixture");
        assert!(
            rep.has_finding(EvFindingCode::BelowTwoUnjustified),
            "F-only row at 1.5 without needed_by must emit ev.below-two-unjustified"
        );
    }

    #[test]
    fn kill_gate_rows_are_55() {
        let matrix = load_live_matrix();
        let rows = fm_rows(&matrix);

        let with_kg: Vec<&FamilyRow> = rows
            .into_iter()
            .filter(|r| !r.kill_gates.is_empty())
            .collect();
        assert_eq!(
            with_kg.len(),
            55,
            "55 rows must name at least one kill gate"
        );

        let report = lint_repo(&root()).expect("lint live repo");
        assert!(
            !report.has_finding(EvFindingCode::KillGateUnknown),
            "every named kill gate must resolve in gates.toml or kill_gates.tsv, got: {:?}",
            report.findings
        );
        assert_eq!(report.summary.kill_gates_unresolved, 0);

        // Negative control: renaming a kill gate to a name in neither gates.toml nor kill_gates.tsv
        // triggers `ev.kill-gate-unknown` immediately.
        let live_ctx = load_context_from_repo(&root()).expect("load repo lint context");
        let bad_kg = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F01"
table = "frontier-moonshot"
family = "Gymnasium-compatible adapter"
where = ["§23.18", "GATE-CORTEX-16"]
impact = 3
confidence = 4
effort = 1
score = "12.0"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F]; KILL-GYMADAPT"
kill_gates = ["KILL-NONEXISTENT-999"]
"#;
        let rep = lint_str(bad_kg, "bad_kg.toml", &live_ctx).expect("lint bad kill gate");
        assert!(
            rep.has_finding(EvFindingCode::KillGateUnknown),
            "unknown kill gate must emit ev.kill-gate-unknown at once"
        );
    }

    #[test]
    fn rows_without_kill_gate_are_four() {
        let matrix = load_live_matrix();
        let without_kg: Vec<&str> = fm_rows(&matrix)
            .into_iter()
            .filter(|r| r.kill_gates.is_empty())
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(
            without_kg,
            vec!["EV-F02", "EV-F40", "EV-F51", "EV-F52"],
            "exact four rows without a kill gate must be EV-F02, EV-F40, EV-F51, EV-F52"
        );
    }

    #[test]
    fn tiers() {
        let matrix = load_live_matrix();
        for id in ["EV-F03", "EV-F11", "EV-F14", "EV-F37", "EV-F39"] {
            let row = matrix.family_by_id(id).expect("split F/S row");
            assert_eq!(
                row.tiers,
                vec![EvTier::F, EvTier::S],
                "{id} must have tiers [\"F\", \"S\"]"
            );
        }
        for id in ["EV-F46", "EV-F55", "EV-F56"] {
            let row = matrix.family_by_id(id).expect("split F/M row");
            assert_eq!(
                row.tiers,
                vec![EvTier::F, EvTier::M],
                "{id} must have tiers [\"F\", \"M\"]"
            );
        }
        let f24 = matrix.family_by_id("EV-F24").expect("EV-F24");
        assert_eq!(f24.tiers, vec![EvTier::F], "EV-F24 must have tiers [\"F\"]");
    }

    #[test]
    fn admitted_rows_are_queued() {
        let matrix = load_live_matrix();
        let admitted: Vec<&FamilyRow> = fm_rows(&matrix)
            .into_iter()
            .filter(|r| r.decision == EvDecision::Admitted)
            .collect();
        assert_eq!(
            admitted.len(),
            12,
            "exactly 12 rows must have decision=admitted"
        );
        let expected_admitted: Vec<&str> = vec![
            "EV-F43", "EV-F45", "EV-F47", "EV-F49", "EV-F50", "EV-F51", "EV-F52", "EV-F53",
            "EV-F54", "EV-F57", "EV-F58", "EV-F59",
        ];
        let actual_admitted: Vec<&str> = admitted.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(actual_admitted, expected_admitted);
        for row in &admitted {
            assert!(
                !row.queue.is_empty(),
                "admitted row {} must carry non-empty queue",
                row.id
            );
            assert_eq!(
                row.tiers,
                vec![EvTier::M],
                "admitted row {} must have tiers [\"M\"]",
                row.id
            );
        }

        // Negative control: an `admitted` row with empty `queue` emits `ev.queue-mismatch`.
        let bad = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F43"
table = "frontier-moonshot"
family = "Rotor port for flight"
where = ["§14.10", "§15.4"]
impact = 2
confidence = 3
effort = 3
score = "2.0"
decision = "admitted"
tiers = ["M"]
decision_text = "Admitted [M]; KILL-SINEW-ROTOR; queued (the Moonshot queue)"
kill_gates = ["KILL-SINEW-ROTOR"]
queue = []
"#;
        let mut ctx = EvLintContext::default();
        ctx.known_kill_gates.insert("KILL-SINEW-ROTOR".to_owned());
        let rep = lint_str(bad, "admitted_empty_queue.toml", &ctx).expect("lint bad admitted");
        assert!(
            rep.has_finding(EvFindingCode::QueueMismatch),
            "admitted row with empty queue must emit ev.queue-mismatch"
        );
    }

    #[test]
    fn queue_lists() {
        let matrix = load_live_matrix();
        let expected: BTreeMap<&str, Vec<&str>> = BTreeMap::from([
            ("EV-F43", vec!["MQ-03"]),
            ("EV-F45", vec!["MQ-16", "MQ-17"]),
            ("EV-F46", vec!["MQ-10"]),
            ("EV-F47", vec!["MQ-18"]),
            ("EV-F49", vec!["MQ-19"]),
            ("EV-F50", vec!["MQ-14"]),
            ("EV-F51", vec!["MQ-15"]),
            ("EV-F52", vec!["MQ-04"]),
            ("EV-F53", vec!["MQ-13"]),
            ("EV-F54", vec!["MQ-12"]),
            ("EV-F55", vec!["MQ-09"]),
            ("EV-F56", vec!["MQ-11"]),
            ("EV-F57", vec!["MQ-01"]),
            ("EV-F58", vec!["MQ-02"]),
            ("EV-F59", vec!["MQ-20"]),
        ]);
        assert_eq!(expected.len(), 15);
        let total_items: usize = expected.values().map(Vec::len).sum();
        assert_eq!(total_items, 16);

        for row in fm_rows(&matrix) {
            let actual: Vec<&str> = row.queue.iter().map(String::as_str).collect();
            let exp = expected.get(row.id.as_str()).cloned().unwrap_or_default();
            assert_eq!(
                actual, exp,
                "queue mismatch on {} (expected {:?}, got {:?})",
                row.id, exp, actual
            );
        }
    }

    #[test]
    fn rescored_row() {
        let matrix = load_live_matrix();
        let f40 = matrix
            .family_by_id("EV-F40")
            .expect("EV-F40 connection-curvature oracle");
        assert!(f40.family.contains("Connection-curvature oracle"));
        assert!(f40.carried, "EV-F40 must have carried = true");
        assert_eq!(f40.rescored_from, "3.0");
        assert_eq!(f40.score, "2.0");
        assert_eq!(f40.killed_idea, vec!["KI-21".to_owned()]);

        // Carried = true for EV-F04, EV-F37, EV-F40 only (NAB-19 transcription rule).
        let carried_ids: BTreeSet<&str> = fm_rows(&matrix)
            .into_iter()
            .filter(|r| r.carried)
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(carried_ids, BTreeSet::from(["EV-F04", "EV-F37", "EV-F40"]));
    }

    #[test]
    fn split_tier_rows_sit_in_table_of_larger_part() {
        let matrix = load_live_matrix();
        let split_rows: Vec<&FamilyRow> = fm_rows(&matrix)
            .into_iter()
            .filter(|r| r.tiers.len() > 1)
            .collect();
        let split_ids: Vec<&str> = split_rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            split_ids,
            vec![
                "EV-F03", "EV-F11", "EV-F14", "EV-F37", "EV-F39", "EV-F46", "EV-F55", "EV-F56"
            ]
        );
        for row in split_rows {
            assert_eq!(row.table, EvTable::FrontierMoonshot);
            assert_eq!(
                row.tiers[0],
                EvTier::F,
                "split-tier row {} in frontier-moonshot must list leading tier F first",
                row.id
            );
        }

        let report = lint_repo(&root()).expect("lint live repo");
        assert!(
            !report.has_finding(EvFindingCode::TierTableMismatch),
            "no row may trigger ev.tier-table-mismatch: {:?}",
            report.findings
        );
    }

    #[test]
    fn decision_text_frozen() {
        let matrix = load_live_matrix();
        let frozen = load_frozen_fm();
        let frozen_by_id: BTreeMap<&str, &frob_conformance::ev_matrix::FrozenRow> =
            frozen.iter().map(|r| (r.id.as_str(), r)).collect();

        for row in fm_rows(&matrix) {
            let frow = frozen_by_id
                .get(row.id.as_str())
                .expect("every EV-F row must appear in frontier_moonshot.tsv");
            if row.history.is_empty() {
                assert_eq!(
                    (row.impact, row.confidence, row.effort),
                    (frow.impact, frow.confidence, frow.effort),
                    "factors drifted silently on {}",
                    row.id
                );
                assert_eq!(
                    row.score, frow.score,
                    "score drifted silently on {}",
                    row.id
                );
                assert_eq!(
                    row.decision_text, frow.decision_text,
                    "decision_text drifted silently on {}",
                    row.id
                );
            }
        }

        // Negative control: altering decision_text without a history entry emits `ev.carried-changed-silently`.
        let mut ctx = load_context_from_repo(&root()).expect("load repo context");
        ctx.base_matrix = None;
        let altered = r#"schema = "frob.evmatrix/1"

[[family]]
id = "EV-F01"
table = "frontier-moonshot"
family = "Gymnasium-compatible adapter"
where = ["§23.18", "GATE-CORTEX-16"]
impact = 3
confidence = 4
effort = 1
score = "12.0"
decision = "adopted"
tiers = ["F"]
decision_text = "Adopted [F] silently edited; KILL-GYMADAPT"
kill_gates = ["KILL-GYMADAPT"]
"#;
        let rep = lint_str(altered, "silent_edit.toml", &ctx).expect("lint silent edit");
        assert!(
            rep.has_finding(EvFindingCode::CarriedChangedSilently),
            "silently editing decision_text without history must emit ev.carried-changed-silently"
        );
    }
}

mod moonshot_queue {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::PathBuf;

    use frob_conformance::ev_matrix::{
        EvFindingCode, EvSkipKind, MOONSHOT_CAP, MOONSHOT_QUEUE_LEN, MOONSHOT_QUEUE_NOTES,
        PLAN_TIME_QUEUE_REL, QueueState, active_moonshot_count, find_second_queue_copies,
        lint_matrix, lint_repo, lint_str, load_context_from_repo, next_entries,
        next_entries_with_gates, plan_time_order_and_state,
    };
    use frob_core::registry::ev_matrix::{
        self, EV_MATRIX_REL, EvMatrix, EvMatrixErrorCode, MoonshotQueueItem,
    };

    fn root() -> PathBuf {
        super::repo_root()
    }

    fn load_live_matrix() -> EvMatrix {
        ev_matrix::load(&root().join(EV_MATRIX_REL))
            .expect("registries/ev_matrix.toml must load cleanly")
    }

    fn load_plan_time_queue() -> Vec<MoonshotQueueItem> {
        let path = root().join(PLAN_TIME_QUEUE_REL);
        let mat = ev_matrix::load(&path)
            .expect("crates/frob-conformance/tests/data/moonshot_queue_plan_time.toml must load");
        assert_eq!(mat.moonshot_queue.len(), MOONSHOT_QUEUE_LEN);
        mat.moonshot_queue
    }

    fn set_state(queue: &mut [MoonshotQueueItem], id: &str, state: QueueState) {
        let item = queue
            .iter_mut()
            .find(|q| q.id == id)
            .unwrap_or_else(|| panic!("missing queue item {id}"));
        item.state = state;
    }

    #[test]
    fn twenty_one_items_in_order() {
        let live = load_live_matrix();
        let plan_time = load_plan_time_queue();
        let queue = &live.moonshot_queue;

        assert_eq!(queue.len(), 21, "Moonshot queue must hold exactly 21 items");
        assert_eq!(
            queue, &plan_time,
            "at M0 plan time, live [[moonshot_queue]] must match pinned moonshot_queue_plan_time.toml"
        );

        let expected_ids: Vec<String> = (1..=21).map(|i| format!("MQ-{i:02}")).collect();
        let actual_ids: Vec<String> = queue.iter().map(|q| q.id.clone()).collect();
        assert_eq!(actual_ids, expected_ids);

        let orders: Vec<u32> = queue.iter().map(|q| q.order).collect();
        assert_eq!(orders, (1..=21u32).collect::<Vec<_>>());

        let queued_count = queue
            .iter()
            .filter(|q| q.state == QueueState::Queued)
            .count();
        let deferred_ids: Vec<&str> = queue
            .iter()
            .filter(|q| q.state == QueueState::Deferred)
            .map(|q| q.id.as_str())
            .collect();
        assert_eq!(queued_count, 20);
        assert_eq!(deferred_ids, vec!["MQ-21"]);
        assert_eq!(active_moonshot_count(queue), 0);

        // Waits-for and frontier_part_first assignments.
        for q in queue {
            let expected_waits: &[&str] = match q.id.as_str() {
                "MQ-08" => &["MQ-02"],
                "MQ-15" => &["MQ-14"],
                _ => &[],
            };
            let actual_waits: Vec<&str> = q.waits_for.iter().map(String::as_str).collect();
            assert_eq!(
                actual_waits, expected_waits,
                "waits_for mismatch on {}",
                q.id
            );

            let expected_fpf = matches!(q.id.as_str(), "MQ-09" | "MQ-10" | "MQ-11");
            assert_eq!(
                q.frontier_part_first, expected_fpf,
                "frontier_part_first mismatch on {}",
                q.id
            );

            assert!(
                !q.feature_flag.trim().is_empty(),
                "every queue item must name a feature_flag ({})",
                q.id
            );
            assert!(
                !q.fallback.trim().is_empty(),
                "every queue item must name a non-empty fallback ({})",
                q.id
            );
            assert_eq!(
                plan_time_order_and_state(&q.id),
                Some((q.order, q.state)),
                "plan_time_order_and_state mismatch on {}",
                q.id
            );
        }

        // Verify the seven items with no kill gate all have non-empty fallback, and the 14 others have kill gates.
        let no_kg: Vec<&str> = queue
            .iter()
            .filter(|q| q.kill_gate.is_empty())
            .map(|q| q.id.as_str())
            .collect();
        assert_eq!(
            no_kg,
            vec![
                "MQ-04", "MQ-05", "MQ-06", "MQ-07", "MQ-08", "MQ-15", "MQ-21"
            ]
        );
        let with_kg: usize = queue.iter().filter(|q| !q.kill_gate.is_empty()).count();
        assert_eq!(with_kg, 14);

        // Verify earliest milestone counts match NAB-21 Known Answers.
        let by_ms = |m: &str| -> Vec<&str> {
            queue
                .iter()
                .filter(|q| q.milestone == m)
                .map(|q| q.id.as_str())
                .collect()
        };
        assert_eq!(by_ms("M2"), vec!["MQ-01"]);
        assert_eq!(by_ms("M4"), vec!["MQ-11"]);
        assert_eq!(
            by_ms("M6"),
            vec![
                "MQ-02", "MQ-03", "MQ-04", "MQ-05", "MQ-06", "MQ-07", "MQ-08", "MQ-09", "MQ-10",
                "MQ-12",
            ]
        );
        assert_eq!(
            by_ms("M8"),
            vec![
                "MQ-13", "MQ-14", "MQ-15", "MQ-16", "MQ-17", "MQ-18", "MQ-19", "MQ-20",
            ]
        );
        assert_eq!(by_ms(""), vec!["MQ-21"]);

        // Exact pilot numbers required by NAB-21 Known Answers.
        let pilot =
            |id: &str| -> &str { &queue.iter().find(|q| q.id == id).expect("queue item").pilot };
        assert!(pilot("MQ-01").contains("8,192 worlds"));
        assert!(pilot("MQ-01").contains("one week"));
        assert!(pilot("MQ-02").contains("three scenes, 200 episodes each"));
        assert!(pilot("MQ-04").contains("2 × 2 and 4 × 4"));
        assert!(pilot("MQ-06").contains("40 links"));
        assert!(pilot("MQ-13").contains("10⁶ vectors bit-equal"));
        assert!(pilot("MQ-14").contains("40 certified roots on ten generic parameter sets"));
        assert!(pilot("MQ-17").contains("24 target bodies"));
        assert!(pilot("MQ-17").contains("three treatments"));
        assert!(pilot("MQ-17").contains("about 40 GPU-hours"));
        assert!(pilot("MQ-19").contains("Three arms with three seeds each"));
        assert!(pilot("MQ-19").contains("about 90 GPU-hours"));

        // Every feature_flag must be off by default (absent from any workspace Cargo.toml default list).
        let crates_dir = root().join("crates");
        let mut cargo_tomls = vec![root().join("Cargo.toml")];
        for entry in fs::read_dir(&crates_dir).expect("read crates/") {
            let p = entry.expect("dir entry").path().join("Cargo.toml");
            if p.is_file() {
                cargo_tomls.push(p);
            }
        }
        for manifest in &cargo_tomls {
            let text = fs::read_to_string(manifest).expect("read Cargo.toml");
            for line in text.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with("default") && trimmed.contains('=') {
                    for q in queue {
                        let quoted = format!("\"{}\"", q.feature_flag);
                        assert!(
                            !trimmed.contains(&quoted),
                            "Moonshot feature_flag `{}` must be off by default in {}",
                            q.feature_flag,
                            manifest.display()
                        );
                    }
                }
            }
        }

        // Live repo lint passes cleanly with 21 queue items, 0 unresolved kill gates, and 0 moonshots.toml copies.
        let report = lint_repo(&root()).expect("lint live repo");
        assert!(
            report.is_clean(),
            "live repo must pass all EV matrix + Moonshot queue lints cleanly, got: {:?}",
            report.findings
        );
        assert_eq!(report.summary.queue_items, 21);
        assert_eq!(report.summary.kill_gates_unresolved, 0);
        assert!(
            find_second_queue_copies(&root())
                .expect("scan for moonshots.toml")
                .is_empty(),
            "no file named moonshots.toml may exist in the repository"
        );
        assert_eq!(MOONSHOT_QUEUE_NOTES.len(), 4);
        assert!(MOONSHOT_QUEUE_NOTES[1].contains("KILL-REFLECT"));
        assert!(MOONSHOT_QUEUE_NOTES[3].contains("frontier_part_first"));
    }

    #[test]
    fn next_entries_at_m2_profile() {
        let queue = load_plan_time_queue();
        assert!(next_entries(&queue, "M0", 0).is_empty());
        assert!(next_entries(&queue, "M1", 0).is_empty());
        assert_eq!(next_entries(&queue, "M2", 0), vec!["MQ-01".to_owned()]);
    }

    #[test]
    fn next_entries_at_m6() {
        let mut queue = load_plan_time_queue();
        set_state(&mut queue, "MQ-01", QueueState::Passed);
        assert_eq!(
            next_entries(&queue, "M6", 0),
            vec![
                "MQ-02".to_owned(),
                "MQ-03".to_owned(),
                "MQ-04".to_owned(),
                "MQ-05".to_owned(),
            ]
        );
    }

    #[test]
    fn next_entries_respects_cap() {
        let mut queue = load_plan_time_queue();
        set_state(&mut queue, "MQ-01", QueueState::Passed);

        assert_eq!(
            next_entries(&queue, "M6", 2),
            vec!["MQ-02".to_owned(), "MQ-03".to_owned()]
        );

        // Cap of four: active_count == 4 (and > 4) returns nothing at every milestone M0..=M8.
        let all_gates: BTreeSet<String> = ["GATE-AUGUR-19", "GATE-AUGUR-20", "GATE-AUGUR-21"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        for n in 0..=8u8 {
            let ms = format!("M{n}");
            assert!(
                next_entries(&queue, &ms, MOONSHOT_CAP).is_empty(),
                "active_count = 4 must return empty at {ms}"
            );
            assert!(
                next_entries(&queue, &ms, MOONSHOT_CAP + 1).is_empty(),
                "active_count = 5 must return empty at {ms}"
            );
            assert!(
                next_entries_with_gates(&queue, &ms, MOONSHOT_CAP, &all_gates, MOONSHOT_CAP)
                    .is_empty(),
                "active_count = 4 must return empty at {ms} even with all frontier gates passed"
            );
        }

        // Lowered ADR cap (e.g. cap = 3) returns at most 3; raising cap above 4 is clamped to 4.
        assert_eq!(
            next_entries_with_gates(&queue, "M6", 0, &BTreeSet::new(), 3),
            vec!["MQ-02".to_owned(), "MQ-03".to_owned(), "MQ-04".to_owned()]
        );
        assert_eq!(
            next_entries_with_gates(&queue, "M6", 0, &BTreeSet::new(), 7).len(),
            MOONSHOT_CAP
        );
    }

    #[test]
    fn continuum_arm_waits_for_islands() {
        let mut queue = load_plan_time_queue();
        // Clear earlier M6 items so MQ-08 would be eligible if its dependency were satisfied.
        for id in [
            "MQ-01", "MQ-03", "MQ-04", "MQ-05", "MQ-06", "MQ-07", "MQ-12",
        ] {
            set_state(&mut queue, id, QueueState::Passed);
        }

        // With MQ-02 `queued`: MQ-08 is NOT returned.
        let when_queued = next_entries(&queue, "M6", 0);
        assert_eq!(when_queued, vec!["MQ-02".to_owned()]);
        assert!(!when_queued.iter().any(|id| id == "MQ-08"));

        // With MQ-02 `killed`: MQ-08 is still NOT returned, and `next_entries` is pure (mutates nothing).
        set_state(&mut queue, "MQ-02", QueueState::Killed);
        let snapshot = queue.clone();
        let when_killed = next_entries(&queue, "M6", 0);
        assert!(
            when_killed.is_empty(),
            "MQ-08 must not enter when MQ-02 is killed, got {when_killed:?}"
        );
        assert_eq!(
            queue, snapshot,
            "next_entries must be pure and write no state"
        );

        // With MQ-02 `passed`: MQ-08 IS returned.
        set_state(&mut queue, "MQ-02", QueueState::Passed);
        assert_eq!(next_entries(&queue, "M6", 0), vec!["MQ-08".to_owned()]);

        // Also check MQ-15 waits for MQ-14 at M8.
        let mut q2 = load_plan_time_queue();
        for id in [
            "MQ-01", "MQ-02", "MQ-03", "MQ-04", "MQ-05", "MQ-06", "MQ-07", "MQ-08", "MQ-12",
            "MQ-13", "MQ-16", "MQ-17", "MQ-18", "MQ-19", "MQ-20",
        ] {
            set_state(&mut q2, id, QueueState::Passed);
        }
        assert_eq!(next_entries(&q2, "M8", 0), vec!["MQ-14".to_owned()]);
        set_state(&mut q2, "MQ-14", QueueState::Killed);
        assert!(next_entries(&q2, "M8", 0).is_empty());
        set_state(&mut q2, "MQ-14", QueueState::Passed);
        assert_eq!(next_entries(&q2, "M8", 0), vec!["MQ-15".to_owned()]);
    }

    #[test]
    fn frontier_part_first() {
        let mut queue = load_plan_time_queue();
        for id in [
            "MQ-01", "MQ-02", "MQ-03", "MQ-04", "MQ-05", "MQ-06", "MQ-07", "MQ-08", "MQ-12",
        ] {
            set_state(&mut queue, id, QueueState::Passed);
        }

        // Without GATE-AUGUR-20 recorded as passed, MQ-09 is not returned.
        assert!(next_entries(&queue, "M6", 0).is_empty());
        let unrelated: BTreeSet<String> = ["GATE-HAB-09".to_owned()].into_iter().collect();
        assert!(next_entries_with_gates(&queue, "M6", 0, &unrelated, MOONSHOT_CAP).is_empty());

        // With GATE-AUGUR-20 passed, MQ-09 IS returned.
        let g20: BTreeSet<String> = ["GATE-AUGUR-20".to_owned()].into_iter().collect();
        assert_eq!(
            next_entries_with_gates(&queue, "M6", 0, &g20, MOONSHOT_CAP),
            vec!["MQ-09".to_owned()]
        );

        // With GATE-AUGUR-21 passed, MQ-10 is returned; with GATE-AUGUR-19 passed at M4, MQ-11 is returned.
        let g21: BTreeSet<String> = ["GATE-AUGUR-21".to_owned()].into_iter().collect();
        assert_eq!(
            next_entries_with_gates(&queue, "M6", 0, &g21, MOONSHOT_CAP),
            vec!["MQ-10".to_owned()]
        );
        let g19: BTreeSet<String> = ["GATE-AUGUR-19".to_owned()].into_iter().collect();
        assert_eq!(
            next_entries_with_gates(&queue, "M4", 0, &g19, MOONSHOT_CAP),
            vec!["MQ-11".to_owned()]
        );
    }

    #[test]
    fn lean_theorems_never_returned() {
        let mut queue = load_plan_time_queue();
        for i in 1..=20 {
            set_state(&mut queue, &format!("MQ-{i:02}"), QueueState::Passed);
        }
        let all_gates: BTreeSet<String> = ["GATE-AUGUR-19", "GATE-AUGUR-20", "GATE-AUGUR-21"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        for n in 0..=8u8 {
            let ms = format!("M{n}");
            assert!(
                next_entries_with_gates(&queue, &ms, 0, &all_gates, MOONSHOT_CAP).is_empty(),
                "deferred MQ-21 must never be returned at {ms}"
            );
        }
    }

    #[test]
    fn slot_freed_on_three_events() {
        let mut queue = load_plan_time_queue();
        set_state(&mut queue, "MQ-01", QueueState::Passed);
        for id in ["MQ-02", "MQ-03", "MQ-04", "MQ-05"] {
            set_state(&mut queue, id, QueueState::Active);
        }
        assert_eq!(active_moonshot_count(&queue), 4);
        assert!(next_entries(&queue, "M6", active_moonshot_count(&queue)).is_empty());

        // 1. Passing frees a slot.
        set_state(&mut queue, "MQ-03", QueueState::Passed);
        assert!(QueueState::Passed.frees_slot());
        assert_eq!(active_moonshot_count(&queue), 3);
        assert_eq!(
            next_entries(&queue, "M6", active_moonshot_count(&queue)),
            vec!["MQ-06".to_owned()]
        );

        // 2. Fired kill gate with fallback recorded (`killed`) frees a second slot.
        set_state(&mut queue, "MQ-02", QueueState::Killed);
        assert!(QueueState::Killed.frees_slot());
        assert_eq!(active_moonshot_count(&queue), 2);
        assert_eq!(
            next_entries(&queue, "M6", active_moonshot_count(&queue)),
            vec!["MQ-06".to_owned(), "MQ-07".to_owned()]
        );

        // 3. Falsified pilot (`falsified`) frees a third slot.
        set_state(&mut queue, "MQ-04", QueueState::Falsified);
        assert!(QueueState::Falsified.frees_slot());
        assert_eq!(active_moonshot_count(&queue), 1);
        assert_eq!(
            next_entries(&queue, "M6", active_moonshot_count(&queue)),
            vec!["MQ-06".to_owned(), "MQ-07".to_owned(), "MQ-12".to_owned()]
        );
    }

    #[test]
    fn slot_freed_on_expiry() {
        let mut queue = load_plan_time_queue();
        set_state(&mut queue, "MQ-01", QueueState::Passed);
        for id in ["MQ-02", "MQ-03", "MQ-04", "MQ-05"] {
            set_state(&mut queue, id, QueueState::Active);
        }
        assert_eq!(active_moonshot_count(&queue), 4);

        // Expiry frees the slot and prevents automatic re-entry without a new ADR.
        set_state(&mut queue, "MQ-02", QueueState::Expired);
        assert!(QueueState::Expired.frees_slot());
        assert!(!QueueState::Expired.holds_slot());
        assert_eq!(active_moonshot_count(&queue), 3);
        let next = next_entries(&queue, "M6", active_moonshot_count(&queue));
        assert_eq!(next, vec!["MQ-06".to_owned()]);
        assert!(
            !next.iter().any(|id| id == "MQ-02"),
            "expired MQ-02 must not re-enter automatically"
        );

        // Even with 0 active slots and all other M6 items passed, expired MQ-02 is never returned.
        for id in ["MQ-03", "MQ-04", "MQ-05", "MQ-06", "MQ-07", "MQ-12"] {
            set_state(&mut queue, id, QueueState::Passed);
        }
        assert_eq!(active_moonshot_count(&queue), 0);
        assert!(next_entries(&queue, "M6", 0).is_empty());
    }

    #[test]
    fn state_vocabulary_closed() {
        let allowed = [
            "queued",
            "active",
            "passed",
            "killed",
            "falsified",
            "expired",
            "deferred",
        ];
        assert_eq!(QueueState::ALL.len(), 7);
        for word in allowed {
            assert!(
                QueueState::parse(word).is_some(),
                "expected `{word}` to be in closed QueueState vocabulary"
            );
            let doc = format!(
                "schema = \"frob.evmatrix/1\"\n\n\
                 [[moonshot_queue]]\n\
                 id = \"MQ-01\"\n\
                 order = 1\n\
                 item = \"Fused per-world step kernel\"\n\
                 where = [\"§21.18\"]\n\
                 pilot = \"Fuse kinematics\"\n\
                 kill_gate = \"KILL-MEGA\"\n\
                 fallback = \"the staged step plan\"\n\
                 milestone = \"M2\"\n\
                 state = \"{word}\"\n\
                 adr = \"ADR-TEST\"\n"
            );
            ev_matrix::parse_str(&doc, "state_ok.toml")
                .unwrap_or_else(|e| panic!("valid state `{word}` must load, got {e}"));
        }

        for rejected in ["waiting", "delivered", "parked"] {
            assert!(
                QueueState::parse(rejected).is_none(),
                "word `{rejected}` must not parse as QueueState"
            );
            let doc = format!(
                "schema = \"frob.evmatrix/1\"\n\n\
                 [[moonshot_queue]]\n\
                 id = \"MQ-01\"\n\
                 order = 1\n\
                 item = \"Fused per-world step kernel\"\n\
                 where = [\"§21.18\"]\n\
                 pilot = \"Fuse kinematics\"\n\
                 kill_gate = \"KILL-MEGA\"\n\
                 fallback = \"the staged step plan\"\n\
                 milestone = \"M2\"\n\
                 state = \"{rejected}\"\n\
                 adr = \"ADR-TEST\"\n"
            );
            let err = ev_matrix::parse_str(&doc, "state_bad.toml")
                .expect_err("invalid QueueState word must fail to load");
            assert_eq!(err.code, EvMatrixErrorCode::Schema);
        }
    }

    #[test]
    fn unrecorded_change_rejected() {
        // 1. Order changed (MQ-04 moved ahead of cheaper M6 pilot MQ-03) with empty `adr` fails load + lint.
        let moved_order = r#"schema = "frob.evmatrix/1"

[[moonshot_queue]]
id = "MQ-03"
order = 4
item = "Rotor port for flight, with the aerial-terrestrial hybrid variant"
where = ["§14.10", "§15.4"]
pilot = "Hover by hand"
kill_gate = "KILL-SINEW-ROTOR"
fallback = "port and variant withdrawn"
milestone = "M6"
state = "queued"
adr = ""

[[moonshot_queue]]
id = "MQ-04"
order = 3
item = "Tactile hands: micro-patch contact pads"
where = ["§14.10", "§18.17"]
pilot = "A fingertip pad"
fallback = "One patch per pad"
milestone = "M6"
state = "queued"
adr = ""
"#;
        let load_err = ev_matrix::parse_str(moved_order, "moved_order.toml")
            .expect_err("order change without ADR must fail to load");
        assert_eq!(load_err.code, EvMatrixErrorCode::QueueUnrecordedChange);

        let mut ctx = super::minimal_clean_ctx();
        ctx.known_kill_gates.insert("KILL-SINEW-ROTOR".to_owned());
        let rep = lint_str(moved_order, "moved_order.toml", &ctx).expect("lint");
        assert!(
            rep.has_finding(EvFindingCode::QueueUnrecordedChange),
            "order change without ADR must emit ev.queue-unrecorded-change, got {:?}",
            rep.findings
        );

        // 2. State changed with empty `adr` also fails load + lint.
        let moved_state = r#"schema = "frob.evmatrix/1"

[[moonshot_queue]]
id = "MQ-01"
order = 1
item = "Fused per-world step kernel"
where = ["§21.18"]
pilot = "Fuse kinematics"
kill_gate = "KILL-MEGA"
fallback = "the staged step plan"
milestone = "M2"
state = "active"
adr = ""
"#;
        let state_err = ev_matrix::parse_str(moved_state, "moved_state.toml")
            .expect_err("state change without ADR must fail to load");
        assert_eq!(state_err.code, EvMatrixErrorCode::QueueUnrecordedChange);
        let rep_state = lint_str(moved_state, "moved_state.toml", &ctx).expect("lint");
        assert!(rep_state.has_finding(EvFindingCode::QueueUnrecordedChange));

        // 3. With a non-empty `adr`, both order and state changes load and pass lint cleanly.
        let with_adr = moved_order.replace("adr = \"\"", "adr = \"ADR-OPEN-PROG-5\"");
        ev_matrix::parse_str(&with_adr, "with_adr.toml")
            .expect("order change citing an ADR must load");
        let rep_ok = lint_str(&with_adr, "with_adr.toml", &ctx).expect("lint");
        assert!(
            !rep_ok.has_finding(EvFindingCode::QueueUnrecordedChange),
            "change with non-empty ADR must pass ev.queue-unrecorded-change, got {:?}",
            rep_ok.findings
        );
    }

    #[test]
    fn epic_mapping() {
        let queue = load_plan_time_queue();
        let expected: BTreeMap<&str, &str> = BTreeMap::from([
            ("MQ-01", "BD-441"),
            ("MQ-02", "BD-416"),
            ("MQ-03", "BD-419"),
            ("MQ-04", "BD-418"),
            ("MQ-05", "BD-417"),
            ("MQ-06", ""),
            ("MQ-07", ""),
            ("MQ-08", ""),
            ("MQ-09", "BD-425"),
            ("MQ-10", "BD-426"),
            ("MQ-11", ""),
            ("MQ-12", "BD-423"),
            ("MQ-13", "BD-438"),
            ("MQ-14", "BD-437"),
            ("MQ-15", ""),
            ("MQ-16", "BD-436"),
            ("MQ-17", "BD-436"),
            ("MQ-18", "BD-440"),
            ("MQ-19", "BD-439"),
            ("MQ-20", "BD-435"),
            ("MQ-21", ""),
        ]);
        assert_eq!(expected.values().filter(|e| !e.is_empty()).count(), 15);
        assert_eq!(expected.values().filter(|e| e.is_empty()).count(), 6);

        for q in &queue {
            let exp = expected
                .get(q.id.as_str())
                .copied()
                .expect("every MQ id in expected epic map");
            assert_eq!(q.epic, exp, "epic mismatch on {}", q.id);
        }
    }

    #[test]
    fn family_mapping() {
        let live = load_live_matrix();
        let expected: BTreeMap<&str, Vec<&str>> = BTreeMap::from([
            ("MQ-01", vec!["EV-F57"]),
            ("MQ-02", vec!["EV-F58"]),
            ("MQ-03", vec!["EV-F43"]),
            ("MQ-04", vec!["EV-F52"]),
            ("MQ-05", vec![]),
            ("MQ-06", vec![]),
            ("MQ-07", vec![]),
            ("MQ-08", vec![]),
            ("MQ-09", vec!["EV-F55"]),
            ("MQ-10", vec!["EV-F46"]),
            ("MQ-11", vec!["EV-F56"]),
            ("MQ-12", vec!["EV-F54"]),
            ("MQ-13", vec!["EV-F53"]),
            ("MQ-14", vec!["EV-F50"]),
            ("MQ-15", vec!["EV-F51"]),
            ("MQ-16", vec!["EV-F45"]),
            ("MQ-17", vec!["EV-F45"]),
            ("MQ-18", vec!["EV-F47"]),
            ("MQ-19", vec!["EV-F49"]),
            ("MQ-20", vec!["EV-F59"]),
            ("MQ-21", vec!["EV-P35"]),
        ]);

        let named_count = expected.values().filter(|v| !v.is_empty()).count();
        assert_eq!(named_count, 17);
        for q in &live.moonshot_queue {
            let actual: Vec<&str> = q.family.iter().map(String::as_str).collect();
            let exp = expected
                .get(q.id.as_str())
                .cloned()
                .expect("every MQ id in expected family map");
            assert_eq!(actual, exp, "family mismatch on {}", q.id);

            // Every EV-F row named must exist in the live matrix and list this queue item in its `queue`.
            for fam_id in &q.family {
                if fam_id.starts_with("EV-F") {
                    let row = live
                        .family_by_id(fam_id)
                        .unwrap_or_else(|| panic!("missing live family {fam_id} for {}", q.id));
                    assert!(
                        row.queue.iter().any(|m| m == &q.id),
                        "live family {fam_id} must list {} in `queue`",
                        q.id
                    );
                }
            }
        }

        // Round-4 note #1 verification: while parked table (NAB-20) has 0 rows, live lint records
        // ParkedTableNotLanded ONLY for MQ-21 -> EV-P35; once EV-P35 is present, 0 skips remain and
        // bidirectional `ev.queue-mismatch` catches breaks in either direction.
        let mut ctx = load_context_from_repo(&root()).expect("load repo context");
        ctx.base_matrix = None;
        let live_report = lint_matrix(&live, &ctx);
        assert!(
            live_report.is_clean(),
            "findings: {:?}",
            live_report.findings
        );
        if live.families_in_table(ev_matrix::EvTable::Parked).count() == 0 {
            assert!(live_report.has_skip(EvSkipKind::ParkedTableNotLanded));
        }

        let mut with_p35 = live.clone();
        with_p35.families.push(ev_matrix::FamilyRow {
            id: "EV-P35".to_owned(),
            table: ev_matrix::EvTable::Parked,
            family: "General Lean theorems on Lie groups (T-13)".to_owned(),
            where_refs: vec!["§12.3".to_owned()],
            impact: 3,
            confidence: 1,
            effort: 5,
            score: "0.6".to_owned(),
            decision: ev_matrix::EvDecision::Deferred,
            tiers: vec![ev_matrix::EvTier::M],
            decision_text: "Deferred while the proof library's modules are blocked (§12.1)"
                .to_owned(),
            kill_gates: vec![],
            gates: vec![],
            bets: vec![],
            killed_idea: vec![],
            reason: String::new(),
            reopen_on: "Proof library modules unblocked (§12.1)".to_owned(),
            needed_by: String::new(),
            carried: false,
            rescored_from: String::new(),
            queue: vec!["MQ-21".to_owned()],
            history: vec![],
        });
        let rep_complete = lint_matrix(&with_p35, &ctx);
        assert!(
            rep_complete.is_clean(),
            "complete matrix with EV-P35 must be clean, got {:?}",
            rep_complete.findings
        );
        assert!(
            !rep_complete.has_skip(EvSkipKind::ParkedTableNotLanded),
            "once EV-P35 is present, ParkedTableNotLanded skip must vanish"
        );

        // Direction 1: EV-P35 drops MQ-21 from its `queue` -> ev.queue-mismatch.
        let mut drop_row_side = with_p35.clone();
        drop_row_side
            .families
            .iter_mut()
            .find(|r| r.id == "EV-P35")
            .expect("EV-P35 present")
            .queue
            .clear();
        assert!(lint_matrix(&drop_row_side, &ctx).has_finding(EvFindingCode::QueueMismatch));

        // Direction 2: MQ-21 drops EV-P35 from its `family` -> ev.queue-mismatch.
        let mut drop_queue_side = with_p35.clone();
        drop_queue_side
            .moonshot_queue
            .iter_mut()
            .find(|q| q.id == "MQ-21")
            .expect("MQ-21 present")
            .family
            .clear();
        assert!(lint_matrix(&drop_queue_side, &ctx).has_finding(EvFindingCode::QueueMismatch));

        // Direction 3: parked table is non-empty (has another row) but EV-P35 is absent -> ev.queue-mismatch.
        let mut parked_without_p35 = with_p35;
        parked_without_p35
            .families
            .iter_mut()
            .find(|r| r.id == "EV-P35")
            .expect("EV-P35 present")
            .id = "EV-P01".to_owned();
        parked_without_p35
            .families
            .iter_mut()
            .find(|r| r.id == "EV-P01")
            .expect("EV-P01 present")
            .queue
            .clear();
        assert!(lint_matrix(&parked_without_p35, &ctx).has_finding(EvFindingCode::QueueMismatch));
    }

    #[test]
    fn lifecycle_reference_arithmetic() {
        let hours: u64 = 100;
        let seconds_per_hour: u64 = 3_600;
        let steps_per_second: u64 = 500; // 2 ms step = 1 / 500 s
        let total_steps = hours * seconds_per_hour * steps_per_second;
        assert_eq!(
            total_steps, 180_000_000,
            "100h at 2ms must equal 1.8 × 10⁸ steps"
        );

        let compression_factor: u64 = 50;
        assert_eq!(total_steps % compression_factor, 0);
        let max_macro_steps = total_steps / compression_factor;
        assert_eq!(
            max_macro_steps, 3_600_000,
            "at least 50-fold compression must mean at most 3.6 × 10⁶ macro-steps"
        );

        let queue = load_plan_time_queue();
        let mq12 = queue.iter().find(|q| q.id == "MQ-12").expect("MQ-12");
        assert!(mq12.pilot.contains("100-hour"));
        assert!(mq12.pilot.contains("1.8 × 10⁸"));
        assert!(mq12.pilot.contains("50-fold"));
        assert!(mq12.pilot.contains("5%"));
        assert_eq!(mq12.milestone, "M6");
        assert_eq!(mq12.register_milestone, "M6");
        assert_eq!(
            mq12.milestone_note,
            "Work lands with M6; the gate is recorded at M8"
        );
    }

    #[test]
    fn hover_pilot_formula_is_stored() {
        let queue = load_plan_time_queue();
        let mq03 = queue.iter().find(|q| q.id == "MQ-03").expect("MQ-03");
        assert!(
            mq03.pilot.contains("T^(3/2)/√(2·ρ·A)"),
            "MQ-03 pilot must store exact induced-power formula `T^(3/2)/√(2·ρ·A)`, got: {}",
            mq03.pilot
        );
    }

    #[test]
    fn second_copy_moonshots_toml_rejected() {
        let tmp = super::fresh_dir("second_queue_copy");
        fs::create_dir_all(tmp.join("registries")).expect("mkdir registries");
        fs::create_dir_all(tmp.join("crates/frob-conformance/registry"))
            .expect("mkdir frob-conformance/registry");

        fs::copy(
            root().join("registries/gates.toml"),
            tmp.join("registries/gates.toml"),
        )
        .expect("copy gates.toml");
        fs::copy(root().join(EV_MATRIX_REL), tmp.join(EV_MATRIX_REL)).expect("copy ev_matrix.toml");

        // Plant a second copy in registries/moonshots.toml AND crates/frob-conformance/registry/moonshots.toml.
        fs::write(
            tmp.join("registries/moonshots.toml"),
            "schema = \"frob.evmatrix/1\"\n",
        )
        .expect("write registries/moonshots.toml");
        fs::write(
            tmp.join("crates/frob-conformance/registry/moonshots.toml"),
            "schema = \"frob.evmatrix/1\"\n",
        )
        .expect("write frob-conformance/registry/moonshots.toml");

        let found = find_second_queue_copies(&tmp).expect("scan scratch");
        assert_eq!(
            found,
            vec![
                "crates/frob-conformance/registry/moonshots.toml".to_owned(),
                "registries/moonshots.toml".to_owned(),
            ]
        );

        let report = lint_repo(&tmp).expect("lint scratch repo");
        assert!(
            report.has_finding(EvFindingCode::QueueSecondCopy),
            "planted moonshots.toml must trigger ev.queue-second-copy, got {:?}",
            report.findings
        );
    }

    #[test]
    fn missing_kill_gate_and_fallback_rejected() {
        let bad = r#"schema = "frob.evmatrix/1"

[[moonshot_queue]]
id = "MQ-04"
order = 4
item = "Tactile hands: micro-patch contact pads"
where = ["§14.10", "§18.17"]
pilot = "A fingertip pad"
kill_gate = ""
fallback = ""
milestone = "M6"
state = "queued"
"#;
        let err = ev_matrix::parse_str(bad, "missing_fallback.toml")
            .expect_err("queue item with neither kill_gate nor fallback must fail to load");
        assert_eq!(err.code, EvMatrixErrorCode::QueueMissingFallback);

        let rep =
            lint_str(bad, "missing_fallback.toml", &super::minimal_clean_ctx()).expect("lint bad");
        assert!(
            rep.has_finding(EvFindingCode::QueueMissingFallback),
            "expected ev.queue-missing-fallback, got {:?}",
            rep.findings
        );
    }
}

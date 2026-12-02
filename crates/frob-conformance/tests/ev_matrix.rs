#![deny(unsafe_code)]

//! Unit and conformance tests for `registries/ev_matrix.toml` (`NAB-17`, Appendix C.1).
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

    let expected_all: BTreeSet<EvFindingCode> = EvFindingCode::ALL.into_iter().collect();
    assert_eq!(
        covered, expected_all,
        "planted_findings must exercise all 12 finding codes"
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

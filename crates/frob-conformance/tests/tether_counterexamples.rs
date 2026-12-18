#![deny(unsafe_code)]

//! Tether counterexample registry unit tests (`N32-CX`, Appendix N.29, §32.7–§32.24;
//! `CX-345..=CX-351` + late block `CX-575..=CX-577`).
//!
//! Operates strictly on real workspace registries, `frob_core::json`, `planning/fable/beads/INDEX.tsv`,
//! `fixtures/tether/counterexamples.json`, and isolated scratch copies (zero mocks, zero `unsafe`,
//! D0 deterministic, never mutates tracked files, never deletes files).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_ledger, validate_provisional_tags,
};
use frob_conformance::controls::{
    CONTROLS_PATH, ControlReason, check_registry, serialize_controls_file,
};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_FINDINGS_PATH, SEED_MAP_PATH, SeedFindingKind, SeedFindings, join_tree, seed_tree,
    validate_report as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_core::json::{Limits, admit};
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Control, ControlKind, ControlState, Controls, Counterexample,
    Counterexamples, KNOWN_ANSWERS_PATH,
};

const PLAN_TETHER_IDS: [&str; 7] = [
    "CX-345", "CX-346", "CX-347", "CX-348", "CX-349", "CX-350", "CX-351",
];

const LATE_TETHER_SLUGS: [&str; 3] = [
    "tether-packet-payload-budget",
    "tether-derived-budget-copy",
    "tether-leaderboard-arrival-order",
];

/// Compiled-in planting-bead ownership table for every Tether counterexample (`N32-CX`).
/// Tuple: `(cx_id_or_slug, first_planting_bead, expected_due_milestone)`.
const PLANTING_BEAD_TABLE: [(&str, &str, &str); 10] = [
    ("CX-345", "N32a-09", "M1"),
    ("CX-346", "N32a-10", "M1"),
    ("CX-347", "N32a-10", "M1"),
    ("CX-348", "N32a-07", "M1"),
    ("CX-349", "N32a-08", "M1"),
    ("CX-350", "N32a-08", "M1"),
    ("CX-351", "N32a-20", "M3"),
    ("tether-packet-payload-budget", "N32b-24", "M2"),
    ("tether-derived-budget-copy", "N32b-02", "M3"),
    ("tether-leaderboard-arrival-order", "N32b-03", "M3"),
];

const FIXTURE_PATH: &str = "fixtures/tether/counterexamples.json";
const BEAD_INDEX_PATH: &str = "planning/fable/beads/INDEX.tsv";

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn workspace_root() -> PathBuf {
    for var in ["FROB_N32_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn scratch_dir(tag: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n32-cx")
        .join(format!("{tag}-{}-{seq}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn stage_registry_tree(src: &Path, dst: &Path) {
    for rel in [
        "franken-stack.lock",
        "Cargo.toml",
        GATES_PATH,
        "registries/risks.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        ALLOCATIONS_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        "crates/frob-conformance/registry/relations.toml",
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "crates/frob-conformance/registry/carried_v02.toml",
        "crates/frob-conformance/registry/control_history.ndjson",
        "crates/frob-conformance/registry/control_reviews.toml",
    ] {
        let s = src.join(rel);
        if s.is_file() {
            let d = dst.join(rel);
            if let Some(p) = d.parent() {
                fs::create_dir_all(p).expect("mkdir parent");
            }
            fs::copy(&s, &d).expect("copy registry file");
        }
    }
    #[cfg(unix)]
    for dir_rel in ["docs", "receipts", "fixtures"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to).expect("symlink support dir");
        }
    }
}

fn late_tether_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N32-CX")
        .expect("N32-CX block in allocations.toml");
    let first = blk.first.expect("N32-CX first issued");
    let last = blk.last.expect("N32-CX last issued");
    assert_eq!(blk.count, 3);
    assert_eq!(last - first + 1, 3);
    (first..=last).map(|n| format!("CX-{n:03}")).collect()
}

fn all_tether_ids(root: &Path) -> Vec<String> {
    let mut ids: Vec<String> = PLAN_TETHER_IDS.iter().map(|s| (*s).to_owned()).collect();
    ids.extend(late_tether_ids(root));
    ids
}

fn resolve_entry<'a>(cxs: &'a Counterexamples, key: &str) -> &'a Counterexample {
    let found = cxs
        .get(key)
        .or_else(|| cxs.all().iter().find(|r| r.slug.as_deref() == Some(key)));
    assert!(found.is_some(), "missing Tether counterexample `{key}`");
    found.expect("checked Some above")
}

fn load_bead_milestones(root: &Path) -> BTreeMap<String, String> {
    let raw = fs::read_to_string(root.join(BEAD_INDEX_PATH))
        .expect("read planning/fable/beads/INDEX.tsv");
    let mut out = BTreeMap::new();
    for (idx, line) in raw.lines().enumerate() {
        if idx == 0 || line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() >= 4 {
            out.insert(cols[0].trim().to_owned(), cols[3].trim().to_owned());
        }
    }
    out
}

fn is_valid_u64str(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes == b"0" {
        return true;
    }
    if bytes.is_empty() || bytes.len() > 20 || !(b'1'..=b'9').contains(&bytes[0]) {
        return false;
    }
    bytes[1..].iter().all(u8::is_ascii_digit)
}

#[test]
fn tether_cx_registry_complete() {
    let root = workspace_root();
    let (cxs, found) = Counterexamples::load(&root).expect("load counterexamples.toml");
    assert!(found);

    // 7 plan-time rows contiguous and unique.
    for id in PLAN_TETHER_IDS {
        let row = cxs.get(id).unwrap_or_else(|| panic!("missing {id}"));
        assert!(!row.shortcut.trim().is_empty(), "{id}: empty shortcut");
        assert!(!row.case.trim().is_empty(), "{id}: empty case");
        assert!(!row.rule.trim().is_empty(), "{id}: empty rule");
        assert!(!row.plant.is_empty(), "{id}: missing plant");
        assert!(row.numeric, "{id}: expected numeric = true");
        assert!(
            row.rule_ids.iter().any(|r| r.starts_with("GATE-TETHER-")),
            "{id}: expected at least one GATE-TETHER-* in rule_ids, got {:?}",
            row.rule_ids
        );
    }

    // 3 late rows issued under N32-CX block of count 3, tags preserved in slug only.
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("allocations.toml valid");
    let late = late_tether_ids(&root);
    assert_eq!(late.len(), 3);
    for (id, expected_slug) in late.iter().zip(LATE_TETHER_SLUGS) {
        let row = cxs
            .get(id)
            .unwrap_or_else(|| panic!("missing late row {id}"));
        assert_eq!(row.slug.as_deref(), Some(expected_slug));
        assert!(!row.shortcut.trim().is_empty(), "{id}: empty shortcut");
        assert!(!row.case.trim().is_empty(), "{id}: empty case");
        assert!(!row.rule.trim().is_empty(), "{id}: empty rule");
        assert!(!row.plant.is_empty(), "{id}: missing plant");
        assert!(row.due.is_some(), "{id}: missing due milestone");
    }

    // Whole catalogue validation + chapter count = 7 + no provisional tag leaks at M1.
    let rep = validate_cx(&cxs, &CxValidationOptions::for_root(&root));
    assert!(
        rep.is_ok(),
        "counterexamples validation errors: {:?}",
        rep.errors
    );
    let ch = rep
        .chapters
        .iter()
        .find(|c| c.bead == "N32-CX")
        .expect("N32-CX chapter entry");
    assert_eq!(ch.present, 7);
    assert_eq!(ch.expected, 7);
    validate_provisional_tags(&root, &ledger, "M1", &[])
        .unwrap_or_else(|e| panic!("provisional tags past due: {e:?}"));

    // Every planting bead in the compiled-in table is live in planning/fable/beads/INDEX.tsv.
    let index = load_bead_milestones(&root);
    for (cx_key, bead, _) in PLANTING_BEAD_TABLE {
        assert!(
            index.contains_key(bead),
            "planting bead `{bead}` for `{cx_key}` missing from {BEAD_INDEX_PATH}"
        );
    }
}

#[test]
fn cx_348_double_rounding() {
    let over: u64 = 9_007_199_254_740_993; // 2^53 + 1
    let rounded: u64 = (over as f64) as u64;
    assert_eq!(rounded, 9_007_199_254_740_992);

    let max_exact: u64 = (1_u64 << 53) - 1; // 9,007,199,254,740,991
    assert_eq!(max_exact, 9_007_199_254_740_991);
    assert_eq!((max_exact as f64) as u64, max_exact);

    // u64str grammar `^(0|[1-9][0-9]{0,19})$` verified both directly and through real frob_core::json.
    assert!(is_valid_u64str("0"));
    assert!(is_valid_u64str("9007199254740993"));
    assert!(!is_valid_u64str("09"));
    assert!(!is_valid_u64str("-0"));
    assert!(!is_valid_u64str(""));

    let (ok_u64, _) = admit(br#""9007199254740993""#, &Limits::default())
        .expect("admit u64str")
        .into_parts();
    assert_eq!(ok_u64.as_u64str().expect("parse u64str"), over);

    let (bad_leading_zero, _) = admit(br#""09""#, &Limits::default())
        .expect("admit string 09")
        .into_parts();
    assert!(
        bad_leading_zero.as_u64str().is_err(),
        "\"09\" must fail u64str"
    );

    let (bad_neg_zero, _) = admit(br#""-0""#, &Limits::default())
        .expect("admit string -0")
        .into_parts();
    assert!(bad_neg_zero.as_u64str().is_err(), "\"-0\" must fail u64str");

    let (bare_over, _) = admit(b"9007199254740993", &Limits::default())
        .expect("admit bare number")
        .into_parts();
    assert!(bare_over.as_int53().is_err(), "2^53+1 must fail int53");

    let (bare_max, _) = admit(b"9007199254740991", &Limits::default())
        .expect("admit max int53")
        .into_parts();
    assert_eq!(bare_max.as_int53().expect("parse int53"), max_exact as i64);
}

#[test]
fn cx_351_mg1_table() {
    // First-principles M/G/1 mixture: 90% short (10 s), 10% long (1800 s).
    let p_short = 0.9_f64;
    let p_long = 0.1_f64;
    let s1 = 10.0_f64;
    let s2 = 1800.0_f64;

    let mean_s = p_short * s1 + p_long * s2;
    let mean_s2 = p_short * s1 * s1 + p_long * s2 * s2;
    assert!((mean_s - 189.0).abs() < 1e-12);
    assert!((mean_s2 - 324_090.0).abs() < 1e-9);

    let cases: [(f64, i64, i64, f64, f64); 4] = [
        (0.5, 857, 439, 0.12, 2.4),
        (0.7, 2001, 621, 0.17, 3.4),
        (0.8, 3430, 713, 0.20, 4.0),
        (0.9, 7716, 806, 0.22, 4.5),
    ];

    for (rho, exp_fcfs, exp_prio, exp_pr, exp_slowdown_pct) in cases {
        let lambda = rho / mean_s;
        let w0 = lambda * mean_s2 / 2.0;
        let rho1 = (p_short * s1) * lambda; // 9 * lambda
        assert!((rho1 - 9.0 * lambda).abs() < 1e-12);

        let w_fcfs = w0 / (1.0 - rho);
        let w_prio = w0 / (1.0 - rho1);
        let w0_short = (p_short * lambda) * (s1 * s1) / 2.0;
        let w_pr = w0_short / (1.0 - rho1);
        let slowdown_pct = (rho1 / (1.0 - rho1)) * 100.0;

        assert_eq!(w_fcfs.round() as i64, exp_fcfs, "FCFS at rho={rho}");
        assert_eq!(w_prio.round() as i64, exp_prio, "Priority at rho={rho}");
        assert!(
            ((w_pr * 100.0).round() / 100.0 - exp_pr).abs() < 1e-12,
            "Preempt-resume at rho={rho}: got {w_pr:.6}, expected {exp_pr}"
        );
        assert!(
            ((slowdown_pct * 10.0).round() / 10.0 - exp_slowdown_pct).abs() < 1e-12,
            "Slowdown at rho={rho}: got {slowdown_pct:.6}%, expected {exp_slowdown_pct}%"
        );

        if (rho - 0.7).abs() < 1e-12 {
            assert!(((w_fcfs * 10.0).round() / 10.0 - 2000.6).abs() < 1e-12);
            assert!(((w_prio * 10.0).round() / 10.0 - 620.9).abs() < 1e-12);
            assert!(((w_pr * 1000.0).round() / 1000.0 - 0.172).abs() < 1e-12);
        }
    }

    // Registry case text matches these digits (and catches a wrong-digit edit like 621 -> 612).
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let cx351 = cxs.get("CX-351").expect("CX-351");
    for token in [
        "189", "324,090", "2,001", "621", "0.17", "2,000.6", "620.9", "0.172",
    ] {
        assert!(
            cx351.case.contains(token),
            "CX-351 case text missing `{token}`"
        );
    }
}

#[test]
fn cx_346_case_data() {
    // Rows at t = 1, 2, 3, 4 with page size 2; append at t = 1.5 before page 2.
    let initial = vec![10_i64, 20, 30, 40]; // tenths of a second: 1.0, 2.0, 3.0, 4.0
    let page_size = 2usize;
    let page1 = &initial[..page_size];
    assert_eq!(page1, &[10, 20]);

    let mut after_commit = initial.clone();
    after_commit.push(15); // t = 1.5
    after_commit.sort_unstable();
    assert_eq!(after_commit, vec![10, 15, 20, 30, 40]);

    // Broken offset paginator repeats t = 2.0.
    let broken_page2 = &after_commit[page_size..page_size * 2];
    assert_eq!(broken_page2, &[20, 30]);
    assert!(
        page1.contains(&broken_page2[0]),
        "offset paginator must repeat row t=2"
    );

    // Frontier-pinned paginator (rows committed at frontier 1, strictly after last key 20).
    let frontier_page2: Vec<i64> = initial
        .into_iter()
        .filter(|&t| t > 20)
        .take(page_size)
        .collect();
    assert_eq!(frontier_page2, vec![30, 40]);
}

#[test]
fn cx_347_case_data() {
    // Two worlds w1, w2 each have a sample at t = 2; total-order key (t, world, channel, idx).
    let rows = vec![
        (2_u64, "w1", "ch0", 0_u64),
        (2_u64, "w2", "ch0", 0_u64),
        (3_u64, "w1", "ch0", 1_u64),
    ];
    let page1_last = rows[0];
    // Broken time-only cursor `t > last.t` skips (2, w2).
    let broken_page2: Vec<_> = rows
        .iter()
        .copied()
        .filter(|r| r.0 > page1_last.0)
        .collect();
    assert_eq!(broken_page2, vec![(3, "w1", "ch0", 1)]);
    // Total-order cursor `key > last_key` retains (2, w2).
    let exact_page2: Vec<_> = rows.iter().copied().filter(|&r| r > page1_last).collect();
    assert_eq!(exact_page2, vec![(2, "w2", "ch0", 0), (3, "w1", "ch0", 1)]);
}

#[test]
fn cx_349_case_data() {
    let chunk_size: u64 = 50;
    let chunks_for = |start: u64, end: u64| -> BTreeSet<u64> {
        let first = start / chunk_size;
        let last = (end - 1) / chunk_size;
        (first..=last).collect()
    };
    let a = chunks_for(0, 100);
    let b = chunks_for(50, 150);
    assert_eq!(a, BTreeSet::from([0, 1]));
    assert_eq!(b, BTreeSet::from([1, 2]));
    let shared: BTreeSet<u64> = a.intersection(&b).copied().collect();
    assert_eq!(shared, BTreeSet::from([1]));
}

#[test]
fn cx_350_case_data() {
    // Two episodes in the same world each have tick 0.
    let ep0 = ("world-0", 0_u64, 0_u64); // (world, episode, tick)
    let ep1 = ("world-0", 1_u64, 0_u64);
    // Keying by (world, tick) collides; keying by (world, episode, tick) keeps both distinct.
    assert_eq!((ep0.0, ep0.2), (ep1.0, ep1.2));
    assert_ne!(ep0, ep1);
}

#[test]
fn tether_packet_payload_budget() {
    let binary_bytes: u64 = 6_200_000;
    let cap_bytes: u64 = 8 * 1024 * 1024;
    assert_eq!(cap_bytes, 8_388_608);
    assert!(binary_bytes < cap_bytes, "raw binary sits below 8 MiB cap");

    // Base64 expansion: 4/3 exact + rounded integer bytes (ceil(n/3)*4 = 8,266,668; exact 4/3 = 8,266,666.67 -> printed 8,266,667).
    let b64_exact = (binary_bytes as f64) * 4.0 / 3.0;
    assert!((b64_exact - 8_266_666.666_666_667).abs() < 1e-6);
    let b64_printed = b64_exact.round() as u64;
    assert_eq!(b64_printed, 8_266_667);

    let html_page_bytes: u64 = 600_000;
    let total_bytes = b64_printed + html_page_bytes;
    assert_eq!(total_bytes, 8_866_667);
    assert!(total_bytes > cap_bytes);
}

#[test]
fn tether_derived_budget_copy_sum() {
    let parent_grant: u64 = 600;
    let children_count: u64 = 3;
    let undebited_spendable = parent_grant + children_count * parent_grant;
    assert_eq!(undebited_spendable, 2_400);
    assert!(undebited_spendable > parent_grant);
}

#[test]
fn tether_cx_join_past_due_fails() {
    // Negative control: a gate claiming pass at M1 with a due M1 control that has no caught
    // `last_seen` record MUST fail `controls::check_registry` with `UncaughtControl`.
    let gate_toml = r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-TETHER-05"
claim = "known-answer"
claim_id = "GATE-TETHER-05"
section = "32.21"
threshold = "Idempotency race check"
milestone = "M1"
tier = ["G4:host"]
controls = ["NC-9001"]

[[gate.part]]
milestone = "M1"
status = "pass"
measured = "1000/1000 races clean"
evidence = ["test:cx_345"]
recorded = { date = "2026-12-18", session = "s1", implemented_by = "N32a-09" }
"#;
    let ctrl_toml = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-9001"
seed = "CX-345"
gate = ["GATE-TETHER-05"]
kind = "mutation"
target = "N32a-09:idem-two-statement"
defect = "two-statement lookup then insert without unique index"
expect = "GATE-TETHER-05 observes two jobs or two budget charges"
feature = "idem-two-statement"
due = "M1"
"#;
    let gates = GateRegistry::parse_str(gate_toml, GATES_PATH).expect("parse scratch gates");
    let controls = Controls::parse_str(ctrl_toml, CONTROLS_PATH).expect("parse scratch controls");
    let report = check_registry(&gates, &controls);
    assert!(
        !report.is_ok(),
        "past-due M1 control with no caught last_seen must fail check_registry"
    );
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.reason == ControlReason::UncaughtControl && f.record == "GATE-TETHER-05"),
        "expected UncaughtControl for GATE-TETHER-05, got {:?}",
        report.findings
    );

    // Control with `due = "M3"` at an M1 gate part is deferred (`not yet due`), not `pass`.
    let not_run_gate = gate_toml.replace("status = \"pass\"", "status = \"not-run\"");
    let deferred_ctrl = ctrl_toml.replace("due = \"M1\"", "due = \"M3\"");
    let gates_m1 = GateRegistry::parse_str(&not_run_gate, GATES_PATH).expect("parse not-run gate");
    let ctrls_m3 = Controls::parse_str(&deferred_ctrl, CONTROLS_PATH).expect("parse m3 ctrl");
    let deferred_rep = check_registry(&gates_m1, &ctrls_m3);
    assert!(deferred_rep.is_ok());
    assert!(
        deferred_rep
            .not_eligible
            .iter()
            .any(|ne| ne.gate_id == "GATE-TETHER-05" && ne.reason.contains("due after M1")),
        "expected not-eligible deferred note, got {:?}",
        deferred_rep.not_eligible
    );
}

#[test]
fn one_control_row_per_mutant() {
    let root = workspace_root();
    let tmp = scratch_dir("one-control-per-mutant");
    stage_registry_tree(&root, &tmp);

    // Seed clean scratch copy first: CX-345 gets exactly 1 control row.
    seed_tree(&tmp, None).expect("seed_tree");
    let (controls, _) = Controls::load(&tmp).expect("load seeded controls.toml");
    let cx345_ctrls: Vec<&Control> = controls
        .all()
        .iter()
        .filter(|c| c.seed == "CX-345")
        .collect();
    assert_eq!(
        cx345_ctrls.len(),
        1,
        "CX-345 must seed exactly one control row"
    );

    // Single row bound by two test names (M1 unit test + M2 binary run) passes `nc_<nnnn>_` naming.
    let nc_digits = cx345_ctrls[0].id.strip_prefix("NC-").expect("NC-nnnn id");
    let m1_test = format!("nc_{nc_digits}_two_statement_variant_fails");
    let m2_test = format!("nc_{nc_digits}_cx_345_two_statement_double_charges");
    assert!(m1_test.starts_with(&format!("nc_{nc_digits}_")));
    assert!(m2_test.starts_with(&format!("nc_{nc_digits}_")));

    // Plant a second duplicate control row for CX-345 / same plant into scratch controls.toml.
    let mut dup_list = controls.all().to_vec();
    let mut dup = cx345_ctrls[0].clone();
    dup.id = "NC-9991".to_owned();
    dup_list.push(dup);
    let dup_parsed = Controls::parse_str(&serialize_controls_file(&dup_list), CONTROLS_PATH)
        .expect("parse scratch duplicate controls");

    let count_for_same_plant = dup_parsed
        .all()
        .iter()
        .filter(|c| c.seed == "CX-345" && c.target == cx345_ctrls[0].target)
        .count();
    assert_eq!(
        count_for_same_plant, 2,
        "planted duplicate must produce 2 rows for CX-345 / same plant"
    );
    // Enforcement invariant: any (seed, target) with > 1 control row is a violation.
    let mut by_seed_target: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for c in dup_parsed.all() {
        if !c.seed.is_empty() {
            *by_seed_target
                .entry((c.seed.as_str(), c.target.as_str()))
                .or_insert(0) += 1;
        }
    }
    let dups: Vec<_> = by_seed_target
        .into_iter()
        .filter(|&((seed, _), n)| seed == "CX-345" && n > 1)
        .collect();
    assert!(
        !dups.is_empty(),
        "duplicate control row for CX-345 must be flagged"
    );
}

#[test]
fn due_matches_planting_bead() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let milestones = load_bead_milestones(&root);

    let check_due = |rows: &Counterexamples| -> Result<(), String> {
        for (cx_key, bead, expected_due) in PLANTING_BEAD_TABLE {
            let row = resolve_entry(rows, cx_key);
            let index_m = milestones
                .get(bead)
                .ok_or_else(|| format!("missing `{bead}` in {BEAD_INDEX_PATH}"))?;
            if index_m != expected_due {
                return Err(format!(
                    "table milestone mismatch for `{bead}`: INDEX.tsv has `{index_m}`, table has `{expected_due}`"
                ));
            }
            let got_due = row.due.as_deref().unwrap_or("");
            if got_due != index_m {
                return Err(format!(
                    "`{}` ({cx_key}): due `{got_due}` != planting bead `{bead}` milestone `{index_m}`",
                    row.id
                ));
            }
        }
        Ok(())
    };

    check_due(&cxs).expect("live registry due milestones must match INDEX.tsv");

    // Negative control: planted `due = "M1"` on the M2 packet case must fail.
    let mut bad_rows = cxs.all().to_vec();
    let pkt = bad_rows
        .iter_mut()
        .find(|r| r.slug.as_deref() == Some("tether-packet-payload-budget"))
        .expect("packet case row");
    pkt.due = Some("M1".to_owned());
    let serialized = frob_conformance::counterexamples::serialize_counterexamples_file(&bad_rows);
    let bad_cxs = Counterexamples::parse_str(&serialized, COUNTEREXAMPLES_PATH)
        .expect("parse mutated counterexamples");
    let err = check_due(&bad_cxs).expect_err("planted due = M1 on packet case must fail");
    assert!(
        err.contains("tether-packet-payload-budget") && err.contains("M1") && err.contains("M2"),
        "unexpected error: {err}"
    );
}

#[test]
fn schema_fields_only() {
    let bad_toml = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-345"
shortcut = "Two-statement idempotency"
case = "A and B race"
numeric = true
plan_case = "numbers"
rule = "One transaction"
rule_ids = ["GATE-TETHER-05"]
defined_in = "§32.9"
label = "DESIGN"
control_kind = "mutation"
plant = "N32a-09:idem-two-statement"
owner_bead = "N32a-09"
"#;
    let err = Counterexamples::parse_str(bad_toml, COUNTEREXAMPLES_PATH)
        .expect_err("private field `owner_bead` must be rejected");
    assert!(
        err.to_string().contains("owner_bead") || err.to_string().contains("unknown"),
        "unexpected error: {err}"
    );
}

#[test]
fn design_additions_are_findings() {
    let root = workspace_root();
    let tmp = scratch_dir("design-additions");
    stage_registry_tree(&root, &tmp);

    let pass1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    let ctrl_b1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls.toml 1");
    let map_b1 = fs::read(tmp.join(SEED_MAP_PATH)).expect("read seed_map.toml 1");
    let find_b1 = fs::read(tmp.join(SEED_FINDINGS_PATH)).expect("read seed_findings.toml 1");

    let pass2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    assert!(pass2.is_noop(), "second seed_tree pass must be a no-op");
    assert_eq!(
        ctrl_b1,
        fs::read(tmp.join(CONTROLS_PATH)).expect("read controls.toml 2")
    );
    assert_eq!(
        map_b1,
        fs::read(tmp.join(SEED_MAP_PATH)).expect("read seed_map.toml 2")
    );
    assert_eq!(
        find_b1,
        fs::read(tmp.join(SEED_FINDINGS_PATH)).expect("read seed_findings.toml 2")
    );
    assert_eq!(pass1.controls.len(), pass2.controls.len());

    let (findings, _) = SeedFindings::load(&tmp).expect("load seed_findings.toml");
    let tether_ids: BTreeSet<String> = all_tether_ids(&tmp).into_iter().collect();
    let late = late_tether_ids(&tmp);
    let expected_finding_ids = BTreeSet::from([late[1].clone(), late[2].clone()]);

    let got_tether_findings: BTreeSet<String> = findings
        .findings
        .iter()
        .filter(|f| tether_ids.contains(&f.entry))
        .map(|f| {
            assert_eq!(f.reason, SeedFindingKind::RuleWithoutGate);
            assert!(
                f.dispositions.iter().any(|d| d == "gate-added")
                    && f.dispositions.iter().any(|d| d == "withdrawn"),
                "expected disposition options on finding {}",
                f.entry
            );
            f.entry.clone()
        })
        .collect();
    assert_eq!(
        got_tether_findings, expected_finding_ids,
        "only the two DESIGN additions (CX-576, CX-577) may appear in seed_findings.toml for Tether"
    );

    // The 8 gated Tether entries (CX-345..=CX-351 + CX-575) each have exactly 1 seeded control.
    let (controls, _) = Controls::load(&tmp).expect("load controls.toml");
    for id in tether_ids.difference(&expected_finding_ids) {
        let matched: Vec<_> = controls.all().iter().filter(|c| &c.seed == id).collect();
        assert_eq!(matched.len(), 1, "expected 1 seeded control for {id}");
        assert_eq!(matched[0].state, ControlState::Runnable);
    }

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join findings: {:?}", join.findings);
}

#[test]
fn tether_cx_fixture_matches_registry() {
    let root = workspace_root();
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let raw = fs::read(root.join(FIXTURE_PATH)).expect("read fixtures/tether/counterexamples.json");
    let (doc, _) = admit(&raw, &Limits::default())
        .expect("admit tether fixture JSON")
        .into_parts();

    assert_eq!(
        doc.value.get("schema").and_then(|v| v.value.as_str()),
        Some("frob.tether.counterexamples/1")
    );
    assert_eq!(
        doc.value.get("origin").and_then(|v| v.value.as_str()),
        Some("synthetic")
    );
    assert_eq!(
        doc.value.get("bead").and_then(|v| v.value.as_str()),
        Some("N32-CX")
    );

    let entries = doc
        .value
        .get("entries")
        .and_then(|v| v.value.as_array())
        .expect("entries array");
    let expected_ids = all_tether_ids(&root);
    assert_eq!(entries.len(), expected_ids.len());

    for (item, exp_id) in entries.iter().zip(&expected_ids) {
        let reg = cxs.get(exp_id).expect("registry entry");
        let id = item
            .value
            .get("id")
            .and_then(|v| v.value.as_str())
            .expect("entry id");
        assert_eq!(id, reg.id);
        assert_eq!(
            item.value
                .get("slug")
                .and_then(|v| v.value.as_str())
                .unwrap_or(""),
            reg.slug.as_deref().unwrap_or("")
        );
        assert_eq!(
            item.value.get("shortcut").and_then(|v| v.value.as_str()),
            Some(reg.shortcut.as_str())
        );
        assert_eq!(
            item.value.get("case").and_then(|v| v.value.as_str()),
            Some(reg.case.as_str())
        );
        assert_eq!(
            item.value.get("rule").and_then(|v| v.value.as_str()),
            Some(reg.rule.as_str())
        );
        assert_eq!(
            item.value.get("defined_in").and_then(|v| v.value.as_str()),
            Some(reg.defined_in.as_str())
        );
        assert_eq!(
            item.value.get("label").and_then(|v| v.value.as_str()),
            Some(reg.label.as_str())
        );
        assert_eq!(
            item.value.get("due").and_then(|v| v.value.as_str()),
            reg.due.as_deref()
        );
        assert_eq!(
            item.value.get("plant_id").and_then(|v| v.value.as_str()),
            Some(reg.plant[0].id.as_str())
        );
        assert_eq!(reg.control_kind, ControlKind::Mutation);
        let rule_ids: Vec<&str> = item
            .value
            .get("rule_ids")
            .and_then(|v| v.value.as_array())
            .expect("rule_ids")
            .iter()
            .map(|v| v.value.as_str().expect("rule_id str"))
            .collect();
        let reg_rule_ids: Vec<&str> = reg.rule_ids.iter().map(String::as_str).collect();
        assert_eq!(rule_ids, reg_rule_ids, "{exp_id}: rule_ids mismatch");
    }
}

#![deny(unsafe_code)]
#![allow(clippy::print_stdout)]

//! Integration tests and E2E driver for the gate-register side of the 37 bets (`N40-31`,
//! §40.5, §4, §43.12, `GATE-GAUNT-10`).
//!
//! Exercises:
//! - Full `ExitReport` `"Bets"` section rendering (Markdown + JSON) across `M0..=M8`,
//! - Synthetic unmeasured + synthetic decided registers including `BET-18` `GateFailedShort`
//!   (`open` before `docs/adr/bet-18-M2.md`, `failed-short` after),
//! - README bets table regeneration through `N00-28`'s single generator (`render_readme_bets_table`)
//!   and drift detection on hand edits,
//! - Negative controls `RC-46` (`bet-held-on-not-run`), `RC-47` (`bet-decider-not-listed`),
//!   and `RC-48` (`failed-bet-undecided`, verified as a blocking item of a regenerated M3 report).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::bets::{
    BETS_REGISTRY_PATH, BetRegister, EXPECTED_DUE_COUNTS, GATES_REGISTRY_PATH, GatePartRecord,
    GateSnapshot, GateStatus, Verdict, render_readme_bets_table, status_report, verdict_at,
};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::exit::{
    ExitQueryError, ExitQueryOptions, ExitVerdict, query_exit_in_memory, query_exit_tree,
    render_json, render_markdown, validate_exit_report_json,
};
use frob_conformance::register::bets::{
    BetDecisionContext, BetGateCitation, REASON_BET_DECIDER_NOT_LISTED, REASON_BET_HELD_ON_NOT_RUN,
    REASON_BET_README_DRIFT, REASON_FAILED_BET_UNDECIDED, audit_declared_bet_status, bet_status,
    build_reverse_index, check_all_identifiers_resolve, check_base_bet_invariants,
    check_bet_citation, check_no_bet_table_in_gates_toml, check_readme_bets_table,
    due_counts_by_milestone, evaluate_bets_for_exit, snapshot_from_register,
    snapshot_from_register_at,
};
use frob_conformance::register::milestones::MILESTONES_PATH;
use frob_conformance::register::row::Status;
use frob_conformance::register::validate::{Register, parse_register_bytes};
use frob_conformance::tiers::{
    ControlRunOutcome, GauntletReceipt, ReceiptControl, ReceiptCounts, ReceiptEntry, ReceiptGate,
    ReceiptMeasured, Site, Tier,
};
use frob_core::id::hash_blob;
use frob_core::testkit::registry::Controls;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("locate workspace root")
        .to_path_buf()
}

fn load_live() -> (BetRegister, Register, GateSnapshot, Vec<u8>) {
    let root = repo_root();
    let bets = BetRegister::from_path(&root.join(BETS_REGISTRY_PATH))
        .expect("load crates/frob-conformance/registry/bets.toml");
    let gates_bytes = fs::read(root.join(GATES_REGISTRY_PATH)).expect("read registries/gates.toml");
    let register = parse_register_bytes(&gates_bytes, GATES_REGISTRY_PATH).expect("parse Register");
    let snap = GateSnapshot::from_bytes(&gates_bytes).expect("parse GateSnapshot");
    (bets, register, snap, gates_bytes)
}

fn put_evidence(root: &Path, bytes: &[u8]) -> String {
    let dir = root.join("receipts/gates");
    fs::create_dir_all(&dir).unwrap();
    let hex = hash_blob(bytes).to_hex();
    fs::write(dir.join(format!("{hex}.json")), bytes).unwrap();
    hex
}

fn test_receipt(
    gate: &str,
    status: Status,
    readings: &[(&str, &str, &str, Option<&str>)],
) -> GauntletReceipt {
    let passing = status == Status::Pass;
    let entries: Vec<_> = readings
        .iter()
        .enumerate()
        .map(|(i, &(name, value, unit, class))| ReceiptEntry {
            id: format!("ka:test-{i}"),
            site: Site::Host,
            outcome: status.as_str().to_owned(),
            measured: Some(ReceiptMeasured {
                class: class.map(str::to_owned),
                parity: None,
                name: name.to_owned(),
                value: value.to_owned(),
                unit: unit.to_owned(),
                threshold: "recorded".to_owned(),
            }),
            first_diff: None,
            determinism: None,
            synthetic: false,
            reduced: None,
        })
        .collect();
    let n = entries.len() as u64;
    GauntletReceipt {
        schema: "frob.gauntlet.receipt/1".to_owned(),
        tier: Tier::G1KnownAnswers,
        filter: format!("gate:{gate}"),
        commit: "a".repeat(40),
        dirty: false,
        toolchain: "test".to_owned(),
        fingerprint: "test-host".to_owned(),
        seed: 42,
        profile: "dev".to_owned(),
        started: "2026-12-22T00:00:00Z".to_owned(),
        wall_ms: 12,
        entries,
        controls: vec![ReceiptControl {
            id: "NC-2598".to_owned(),
            gate: gate.to_owned(),
            outcome: ControlRunOutcome::Caught,
        }],
        gates: vec![ReceiptGate {
            id: gate.to_owned(),
            line: status.as_str().to_owned(),
            reduced: None,
        }],
        counts: ReceiptCounts {
            known_answers: None,
            pass: if passing { n } else { 0 },
            fail: if passing { 0 } else { n },
            refused: 0,
            skipped: 0,
            obligations: 0,
        },
        session: "session:reviewer".to_owned(),
        stack_receipt: frob_core::stack::BUILT_UNDER.receipt.to_string(),
        stack_dev: false,
        build_identity: "depgraph-receipt".to_owned(),
        planted: None,
    }
}

const BASELINE: &str = "baseline_traverse_fraction";
const REFLEX: &str = "GATE-REFLEX-02";

fn reflex_receipt(status: Status, value: &str) -> GauntletReceipt {
    test_receipt(
        REFLEX,
        status,
        &[(BASELINE, value, "fraction", Some("quadruped"))],
    )
}

fn failed_reflex(root: &Path, register: &mut Register) {
    let part = &mut register.get_mut(REFLEX).unwrap().parts[0];
    part.status = Status::Fail;
    part.measured = "0.72".to_owned();
    let rec = reflex_receipt(Status::Fail, "0.72");
    part.receipt = put_evidence(root, rec.to_canonical_bytes().unwrap().as_bytes());
}

#[test]
fn passing_gate_reads_each_class_from_disk_and_detects_changed_receipt() {
    let (bets, _, _, live) = load_live();
    let root = scratch_fixture_dir("bet-observations");
    let bet = bets.get("BET-06").unwrap();
    let rec = test_receipt(
        REFLEX,
        Status::Pass,
        &[
            (BASELINE, "0.79", "fraction", Some("quadruped")),
            (BASELINE, "4/5", "fraction", Some("biped")),
        ],
    );
    let hash = put_evidence(&root, rec.to_canonical_bytes().unwrap().as_bytes());
    let text = String::from_utf8(live).unwrap();
    let (head, tail) = text.split_once("id = \"GATE-REFLEX-02\"").unwrap();
    let tail = tail.replacen(
        "status = \"not-run\"\nmeasured = \"\"",
        &format!("status = \"pass\"\nmeasured = \"0.99 (display only)\"\nreceipt = \"{hash}\""),
        1,
    );
    let path = root.join(GATES_REGISTRY_PATH);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, format!("{head}id = \"GATE-REFLEX-02\"{tail}")).unwrap();
    let reg = parse_register_bytes(&fs::read(&path).unwrap(), GATES_REGISTRY_PATH).unwrap();
    let read = || snapshot_from_register_at(&reg, "M3", &root, Some(&bets));
    let mut direct = GateSnapshot::from_path_with_bets(&path, &root, &bets).unwrap();
    let result = verdict_at(bet, &read(), Some("M3"));
    assert_eq!(result, verdict_at(bet, &direct, Some("M3")));
    let Verdict::HeldInPart { classes } = result else {
        panic!("expected two classes")
    };
    assert!(
        matches!(&classes["quadruped"], Verdict::Falsified { clauses, .. }
        if clauses.len() == 1 && clauses[0].measured == "0.79" && clauses[0].threshold == "0.80")
    );
    assert!(classes["biped"].is_held());

    // Keep the replacement canonical and decisive, so only the hash check can catch it.
    let replacement = reflex_receipt(Status::Pass, "0.99")
        .to_canonical_bytes()
        .unwrap();
    fs::write(
        root.join(format!("receipts/gates/{hash}.json")),
        replacement.as_bytes(),
    )
    .unwrap();
    direct.resolve_receipts(&root, &bets);
    for snap in [direct, read()] {
        let v = verdict_at(bet, &snap, Some("M3"));
        assert!(
            matches!(&v, Verdict::Untested { reason } if reason.contains("receipt digest mismatch") && reason.contains(REFLEX)),
            "{v:?}"
        );
    }
}

#[test]
fn receipt_set_checks_all_members_units_scope_and_ambiguity() {
    use frob_conformance::register::record::ReceiptSet;
    let (bets, mut reg, _, _) = load_live();
    let root = scratch_fixture_dir("bet-set");
    let bet = bets.get("BET-06").unwrap();
    let mut read = |hash: String| {
        let part = &mut reg.get_mut(REFLEX).unwrap().parts[0];
        part.status = Status::Pass;
        part.receipt = hash;
        let snap = snapshot_from_register_at(&reg, "M3", &root, Some(&bets));
        verdict_at(bet, &snap, Some("M3"))
    };
    let put = |r: &GauntletReceipt| put_evidence(&root, r.to_canonical_bytes().unwrap().as_bytes());
    let first = put(&reflex_receipt(Status::Pass, "0.79"));
    let set = |member: String| {
        let set = ReceiptSet::new(REFLEX, "M3", vec![first.clone(), member]);
        put_evidence(&root, set.to_canonical_bytes().unwrap().as_bytes())
    };
    let mut second = reflex_receipt(Status::Pass, "0.79");
    second.tier = Tier::G3Metamorphic;
    assert!(read(set(put(&second))).is_falsified());
    second.entries[0].measured.as_mut().unwrap().value = "0.81".to_owned();
    let different = set(put(&second));
    second.entries[0].measured.as_mut().unwrap().unit = "percent".to_owned();
    let wrong_unit = put(&second);
    second.entries[0].measured.as_mut().unwrap().unit = "fraction".to_owned();
    second.entries[0].measured.as_mut().unwrap().class = None;
    let aggregate = put(&second);
    let unrelated = test_receipt(REFLEX, Status::Pass, &[("other", "0.99", "fraction", None)]);
    let mut control = reflex_receipt(Status::Pass, "0.80");
    assert!(read(put(&control)).is_held());
    control.controls[0].outcome = ControlRunOutcome::Missed;
    for r in [put(&control), {
        control.controls.clear();
        put(&control)
    }] {
        let result = read(r);
        assert!(
            matches!(&result, Verdict::HeldInPart { classes }
            if matches!(&classes["quadruped"], Verdict::Untested { reason } if reason.contains("without a caught control"))),
            "{result:?}"
        );
    }
    for (hash, issue) in [
        (different, "ambiguous baseline_traverse_fraction"),
        (wrong_unit, "unit mismatch"),
        (aggregate, "class scope"),
        (
            put(&unrelated),
            "baseline_traverse_fraction is not recorded at GATE-REFLEX-02",
        ),
        (set("f".repeat(64)), "missing receipt"),
        (set(first.clone()), "repeats a tier"),
        (String::new(), "missing receipt"),
        ("../outside".to_owned(), "invalid BLAKE3 digest"),
    ] {
        let v = read(hash);
        assert!(
            matches!(&v, Verdict::Untested { reason } if reason.contains(issue)),
            "{issue}: {v:?}"
        );
    }
}

#[test]
fn aggregate_receipt_checks_both_clauses_and_keeps_a_firing_reading() {
    let (bets, mut reg, _, _) = load_live();
    let root = scratch_fixture_dir("aggregate-bet");
    let bet = bets.get("BET-01").unwrap();
    let gate = "GATE-SPARK-03";
    let mut read = |slowdown: &str, defects: Option<&str>| {
        let mut readings = vec![(
            "derived_vs_hand_tuned_slowdown_upper95",
            slowdown,
            "ratio",
            None,
        )];
        if let Some(defects) = defects {
            readings.push(("typed_vs_untyped_defect_rate_ratio", defects, "ratio", None));
        }
        let mut receipt = test_receipt(gate, Status::Pass, &readings);
        let g = reg.get_mut(gate).unwrap();
        receipt.controls[0].id.clone_from(&g.controls[0]);
        let part = g.parts.iter_mut().find(|p| p.milestone == "M2").unwrap();
        part.status = Status::Pass;
        part.measured = "display only".to_owned();
        part.receipt = put_evidence(&root, receipt.to_canonical_bytes().unwrap().as_bytes());
        let snap = snapshot_from_register_at(&reg, "M2", &root, Some(&bets));
        verdict_at(bet, &snap, Some("M2"))
    };
    assert!(read("13/10", Some("0.999")).is_held());
    assert!(matches!(read("13/10", None), Verdict::Untested { reason }
        if reason.contains("typed_vs_untyped_defect_rate_ratio is not recorded at GATE-SPARK-03")));
    assert!(
        matches!(read("1.3001", None), Verdict::Falsified { clauses, .. }
        if clauses.len() == 1 && clauses[0].clause_id == "a" && clauses[0].measured == "1.3001")
    );
    assert!(
        matches!(read("13/10", Some("1")), Verdict::Falsified { clauses, .. }
        if clauses.len() == 1 && clauses[0].clause_id == "b")
    );
}

#[test]
fn schedule_receipts_distinguish_a_qualifying_delay_from_an_unrelated_slip() {
    let (bets, mut reg, _, _) = load_live();
    let root = scratch_fixture_dir("schedule-bet");
    let gate = "GATE-PROG-SCHEDULE";
    let mut read = |elapsed: &str, qualifying: &str, status: Status| {
        let rec = test_receipt(
            gate,
            status,
            &[
                ("qualifying_schedule_overrun_weeks", elapsed, "weeks", None),
                ("elapsed_weeks", elapsed, "weeks", None),
                ("qualifying_blocked_weeks", qualifying, "weeks", None),
                ("non_qualifying_blocked_weeks", "1", "weeks", None),
            ],
        );
        let part = &mut reg.get_mut(gate).unwrap().parts[0];
        part.status = status;
        part.receipt = put_evidence(&root, rec.to_canonical_bytes().unwrap().as_bytes());
        let snap = snapshot_from_register_at(&reg, "M1", &root, Some(&bets));
        let observation = snap.gates[gate].parts[0].schedule.as_ref().unwrap();
        assert_eq!(observation.qualifying_blocked_weeks, qualifying);
        verdict_at(bets.get("BET-12").unwrap(), &snap, Some("M1"))
    };
    assert!(read("21/2", "0", Status::Pass).is_held());
    assert!(read("12", "3/2", Status::Fail).is_falsified());
    assert!(
        matches!(read("12", "1", Status::Pass), Verdict::Held { through }
        if through.contains("recorded slip"))
    );
}

#[test]
fn display_text_and_inline_classes_cannot_substitute_for_a_citation() {
    let (bets, _, _, _) = load_live();
    let root = scratch_fixture_dir("uncited-measurement");
    let gates = root.join(GATES_REGISTRY_PATH);
    fs::create_dir_all(gates.parent().unwrap()).unwrap();
    fs::write(
        &gates,
        r#"schema = "frob.gates/1"
[[gate]]
id = "GATE-REFLEX-02"
milestone = "M3"
controls = ["NC-2598"]
[[gate.part]]
milestone = "M3"
status = "pass"
measured = "baseline_traverse_fraction=0.99"
classes = { quadruped = { measured_values = { baseline_traverse_fraction = "0.99" } } }
"#,
    )
    .unwrap();
    let bet = bets.get("BET-06").unwrap();
    let pure = GateSnapshot::from_bytes(&fs::read(&gates).unwrap()).unwrap();
    assert!(pure.gates[REFLEX].parts[0].measured_values.is_empty());
    assert!(
        verdict_at(bet, &pure, Some("M3")).is_held(),
        "positive inline fixture"
    );
    let disk = GateSnapshot::from_path_with_bets(&gates, &root, &bets).unwrap();
    let result = verdict_at(bet, &disk, Some("M3"));
    assert!(
        matches!(&result, Verdict::Untested { reason } if reason.contains("missing receipt")),
        "{result:?}"
    );
}

#[test]
fn tournament_requires_a_single_bound_report_and_explicit_unrun_strata() {
    use frob_conformance::tenfold::ids::StratumId;
    let (bets, mut reg, _, _) = load_live();
    let root = scratch_fixture_dir("tournament-reports");
    let bet = bets.get("BET-13").unwrap();
    let gate = "GATE-TENFOLD-07";
    let rec = test_receipt(gate, Status::Pass, &[("published", "1", "flag", None)]);
    let hash = put_evidence(&root, rec.to_canonical_bytes().unwrap().as_bytes());
    let rows: Vec<_> = StratumId::ALL.iter().map(|id| {
        let name = id.as_str();
        if name == "legged-quad" {
            format!(r#"{{"class":"{name}","fired_kill_gates":[],"quantities":[],"status":"pass","tenfold_verdict":"measured"}}"#)
        } else {
            format!(r#"{{"class":"{name}","fired_kill_gates":[],"quantities":[],"status":"not-run"}}"#)
        }
    }).collect();
    let table = |items: &[String]| {
        format!(
            r#"{{"classes":[{}],"gate":"{gate}","milestone":"M7","report_digest":"blake3:{}","schema":"frob.bet-observations/1"}}"#,
            items.join(","),
            "b".repeat(64)
        )
    };
    let token = |doc: &str| format!("report=blake3:{}", put_evidence(&root, doc.as_bytes()));
    let read = |reg: &mut Register, measured: &str| {
        let g = reg.get_mut(gate).unwrap();
        g.controls = vec!["NC-2598".to_owned()];
        let p = &mut g.parts[0];
        p.status = Status::Pass;
        p.receipt = hash.clone();
        p.measured = measured.to_owned();
        let snap = snapshot_from_register_at(reg, "M7", &root, Some(&bets));
        verdict_at(bet, &snap, Some("M7"))
    };
    let published = token(&table(&rows));
    let result = read(&mut reg, &published);
    let Verdict::Falsified { clauses, .. } = &result else {
        panic!("zero confirmed: {result:?}")
    };
    assert_eq!(clauses[0].measured, "0");
    assert_eq!(clauses[0].unrun_classes.len(), 10);
    assert!(clauses[0].unrun_classes.iter().any(|c| c == "facility"));
    let mut swapped = rows.clone();
    swapped.swap(0, 1);
    for (measured, issue) in [
        ("publication".to_owned(), "missing report="),
        (format!("{published}; {published}"), "duplicate report="),
        ("report=blake3:abc".to_owned(), "report digest"),
        (token(&table(&rows[1..])), "all eleven strata"),
        (token(&table(&swapped)), "out-of-order class"),
        (token(&table(&rows).replace("M7", "M3")), "milestone"),
        (
            token(&table(&rows).replace("measured", "unknown")),
            "invalid ten-fold verdict",
        ),
    ] {
        let v = read(&mut reg, &measured);
        assert!(
            matches!(&v, Verdict::Untested { reason } if reason.contains(issue)),
            "{issue}: {v:?}"
        );
    }
    let digest = published.strip_prefix("report=blake3:").unwrap();
    fs::write(
        root.join(format!("receipts/gates/{digest}.json")),
        table(&rows).replace("measured", "ten-fold"),
    )
    .unwrap();
    let v = read(&mut reg, &published);
    assert!(
        matches!(&v, Verdict::Untested { reason } if reason.contains("report digest mismatch")),
        "{v:?}"
    );
}

#[test]
fn rc46_bet_held_on_not_run() {
    let (bets, _, snap, _) = load_live();
    let bet09 = bets.get("BET-09").expect("BET-09");
    let ctx = BetDecisionContext::from_snapshot(&snap, None);
    let err = audit_declared_bet_status(bet09, "held", &snap, &ctx, "M2")
        .expect_err("declaring held on not-run deciding gate must fail RC-46");
    assert_eq!(err.reason, REASON_BET_HELD_ON_NOT_RUN);
    assert_eq!(err.bet_id, "BET-09");
    assert_eq!(err.gate_id.as_deref(), Some("GATE-SPARK-04"));
}

#[test]
fn rc47_bet_decider_not_listed() {
    let (bets, _, _, _) = load_live();
    let rev = build_reverse_index(&bets);
    let err = check_bet_citation(
        &rev,
        &BetGateCitation {
            source: "report:M2".to_owned(),
            bet_id: "BET-09".to_owned(),
            gate_id: "GATE-SPARK-01".to_owned(),
        },
    )
    .expect_err("unlisted deciding gate citation must fail RC-47");
    assert_eq!(err.reason, REASON_BET_DECIDER_NOT_LISTED);
    assert_eq!(err.bet_id, "BET-09");
    assert_eq!(err.gate_id.as_deref(), Some("GATE-SPARK-01"));
}

#[test]
fn rc48_failed_bet_undecided_blocks_m3_report() {
    let (bets, mut register, _, _) = load_live();
    // Mark GATE-REFLEX-02 (decider of BET-06, due at M3) as `fail` while KILL-BASELINE has no
    // kill decision on record.
    let root = scratch_fixture_dir("rc48");
    failed_reflex(&root, &mut register);

    let ctrls = Controls::default();
    let opts = ExitQueryOptions {
        root: Some(&root),
        bets: Some(&bets),
        check_bet_ledgers: true,
        ..ExitQueryOptions::default()
    };
    let rep = query_exit_in_memory("M3", &register, None, &ctrls, &[], None, &opts)
        .expect("query_exit_in_memory M3");
    assert_eq!(rep.verdict, ExitVerdict::NotReady);
    assert!(
        rep.blocking
            .iter()
            .any(|b| b.gate_id == "BET-06" && b.reason == REASON_FAILED_BET_UNDECIDED),
        "expected RC-48 blocking item for BET-06 in M3 report, got: {:?}",
        rep.blocking
    );
    let bets_sec = rep
        .bets
        .as_ref()
        .expect("Bets section present in M3 report");
    let b06 = bets_sec
        .due_bets
        .iter()
        .find(|b| b.bet_id == "BET-06")
        .expect("BET-06 in due_bets");
    assert_eq!(b06.exit_state.kind_str(), "open");
    assert!(b06.blocks);

    // JSON and Markdown rendering both validate cleanly and carry the Bets section.
    let json_text = render_json(&rep);
    validate_exit_report_json(&json_text).expect("valid exit report JSON with bets section");
    assert!(json_text.contains("\"bets\":"));
    assert!(json_text.contains("\"reverse_index\":"));
    let md = render_markdown(&rep);
    assert!(md.contains("## Bets\n"));
    assert!(md.contains("### Gate-to-Bet Reverse Index\n"));
    assert!(md.contains("`BET-06`"));
}

#[test]
fn m2_bet18_failed_short_open_then_resolved_in_exit_report() {
    let (bets, register, mut snap, _) = load_live();
    for (gid, ctrl, measured, mv) in [
        (
            "GATE-PHYLUM-02",
            "NC-0301",
            "0",
            vec![("mixed_cohort_digest_mismatches", "0")],
        ),
        (
            "GATE-SPARK-10",
            "NC-0302",
            "4",
            vec![("bucket_count_required", "4")],
        ),
    ] {
        let g = snap.gates.get_mut(gid).expect("gate present");
        g.controls = vec![ctrl.to_owned()];
        g.parts = vec![GatePartRecord {
            milestone: "M2".to_owned(),
            status: GateStatus::Pass,
            measured: measured.to_owned(),
            recorded_date: "2026-12-16".to_owned(),
            recorded_session: "session:verifier".to_owned(),
            implemented_by: "session:implementer".to_owned(),
            controls_caught: Some(true),
            measured_values: mv
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
            ..GatePartRecord::default()
        }];
    }
    let g3 = snap
        .gates
        .get_mut("GATE-PHYLUM-03")
        .expect("GATE-PHYLUM-03 present");
    g3.controls = vec!["NC-0303".to_owned()];
    g3.parts = vec![GatePartRecord {
        milestone: "M2".to_owned(),
        status: GateStatus::Fail,
        measured: "0.62".to_owned(),
        recorded_date: "2026-12-16".to_owned(),
        recorded_session: "session:verifier".to_owned(),
        implemented_by: "session:implementer".to_owned(),
        controls_caught: Some(true),
        measured_values: BTreeMap::from([
            (
                "incumbent_loss_both_metrics_flag".to_owned(),
                "0".to_owned(),
            ),
            ("mixed_batch_ratio".to_owned(), "0.62".to_owned()),
        ]),
        ..GatePartRecord::default()
    }];

    let mut ctx = BetDecisionContext::from_snapshot(&snap, None);
    ctx.set_kill_not_fired("KILL-PHYLUM");

    // Before docs/adr/bet-18-M2.md: open and blocking.
    let sec_before = evaluate_bets_for_exit(&bets, &register, &snap, &ctx, "M2", &[], None, true);
    let b18_before = sec_before
        .due_bets
        .iter()
        .find(|b| b.bet_id == "BET-18")
        .expect("BET-18 due at M2");
    assert_eq!(b18_before.exit_state.kind_str(), "open");
    assert!(b18_before.blocks);
    assert!(
        sec_before
            .findings
            .iter()
            .any(|f| f.bet_id == "BET-18" && f.reason == REASON_FAILED_BET_UNDECIDED)
    );

    // After docs/adr/bet-18-M2.md is on file: failed-short and non-blocking, README check passes.
    ctx.live_adrs = Some(BTreeSet::from(["docs/adr/bet-18-M2.md".to_owned()]));
    let sec_after = evaluate_bets_for_exit(&bets, &register, &snap, &ctx, "M2", &[], None, true);
    let b18_after = sec_after
        .due_bets
        .iter()
        .find(|b| b.bet_id == "BET-18")
        .expect("BET-18 due at M2");
    assert_eq!(b18_after.exit_state.kind_str(), "failed-short");
    assert!(!b18_after.blocks);
    assert!(sec_after.findings.is_empty());

    let status_rep = status_report(&bets, &snap, Some("M2"), Some(&sec_after.all_exit_states));
    let table = render_readme_bets_table(&status_rep, true);
    let readme = format!("# Scratch\n\n<!-- bets:begin -->\n{table}<!-- bets:end -->\n");
    check_readme_bets_table(
        &readme,
        &bets,
        &snap,
        "M2",
        &sec_after.all_exit_states,
        true,
    )
    .expect("regenerated README bets table matches generator");

    // Mutate BET-18's exit state by hand -> bet-readme-drift naming BET-18.
    let bad_readme = readme.replacen("failed-short:", "held (M2):", 1);
    let drift = check_readme_bets_table(
        &bad_readme,
        &bets,
        &snap,
        "M2",
        &sec_after.all_exit_states,
        true,
    )
    .expect_err("hand-edited README exit state must fail check (d)");
    assert!(
        drift
            .iter()
            .any(|f| f.bet_id == "BET-18" && f.reason == REASON_BET_README_DRIFT),
        "expected drift naming BET-18, got: {drift:?}"
    );
}

// ---------------------------------------------------------------------------
// E2E driver invoked by `scripts/e2e/bets_registry.sh`
// ---------------------------------------------------------------------------

#[test]
#[ignore = "invoked by scripts/e2e/bets_registry.sh"]
fn bets_registry_e2e_driver() {
    let (bets, mut register, mut snap, gates_bytes) = load_live();
    let plant = env::var("FROB_BETS_E2E_PLANT").ok();

    if let Some(ref p) = plant {
        match p.as_str() {
            "bet-held-on-not-run" => {
                let bet09 = bets.get("BET-09").expect("BET-09");
                let ctx = BetDecisionContext::from_snapshot(&snap, None);
                if let Err(f) = audit_declared_bet_status(bet09, "held", &snap, &ctx, "M2") {
                    panic!("{f}");
                }
                return;
            }
            "bet-decider-not-listed" => {
                let rev = build_reverse_index(&bets);
                if let Err(f) = check_bet_citation(
                    &rev,
                    &BetGateCitation {
                        source: "e2e:bets_registry".to_owned(),
                        bet_id: "BET-09".to_owned(),
                        gate_id: "GATE-SPARK-01".to_owned(),
                    },
                ) {
                    panic!("{f}");
                }
                return;
            }
            "failed-bet-undecided" => {
                let root = scratch_fixture_dir("rc48-plant");
                failed_reflex(&root, &mut register);
                let ctrls = Controls::default();
                let opts = ExitQueryOptions {
                    root: Some(&root),
                    bets: Some(&bets),
                    check_bet_ledgers: true,
                    ..ExitQueryOptions::default()
                };
                let rep = query_exit_in_memory("M3", &register, None, &ctrls, &[], None, &opts)
                    .expect("query M3");
                if let Some(blk) = rep
                    .blocking
                    .iter()
                    .find(|b| b.bet_id_matches("BET-06") && b.reason == REASON_FAILED_BET_UNDECIDED)
                {
                    panic!("reason={} {}: {}", blk.reason, blk.gate_id, blk.detail);
                }
                return;
            }
            other => panic!("unknown FROB_BETS_E2E_PLANT `{other}`"),
        }
    }

    // Positive path: verify invariants, no [[bet]] in gates.toml, all identifiers resolve, due
    // counts, unmeasured M0..M8 status vectors, synthetic decisions (including BET-18 0.62 open ->
    // failed-short), regenerated README bets table, and M1..M8 ExitReport Bets sections.
    check_base_bet_invariants(&bets).expect("base bet invariants");
    check_no_bet_table_in_gates_toml(&gates_bytes).expect("no [[bet]] in gates.toml");
    let id_findings = check_all_identifiers_resolve(&bets, &register, true);
    assert!(
        id_findings.is_empty(),
        "dangling identifiers: {id_findings:?}"
    );
    let counts = due_counts_by_milestone(&bets);
    assert_eq!(counts, [2, 3, 7, 20, 14, 3, 1, 2, 1]);

    let out_dir = env::var("FROB_BETS_E2E_OUT_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    if let Some(ref dir) = out_dir {
        fs::create_dir_all(dir).expect("create FROB_BETS_E2E_OUT_DIR");
    }

    // 1. Unmeasured M0..M8 exit status vectors.
    let ctrls = Controls::default();
    let base_ctx = BetDecisionContext::from_snapshot(&snap, None);
    for (idx, &(ms, expected_due)) in EXPECTED_DUE_COUNTS.iter().enumerate() {
        let sec = evaluate_bets_for_exit(&bets, &register, &snap, &base_ctx, ms, &[], None, true);
        assert_eq!(sec.due_counts[idx], expected_due);
        let opts = ExitQueryOptions {
            bets: Some(&bets),
            check_bet_ledgers: true,
            ..ExitQueryOptions::default()
        };
        let rep = query_exit_in_memory(ms, &register, None, &ctrls, &[], None, &opts)
            .unwrap_or_else(|e| panic!("query_exit_in_memory({ms}): {e}"));
        let md = render_markdown(&rep);
        let js = render_json(&rep);
        validate_exit_report_json(&js).expect("valid exit report json");
        assert!(md.contains("## Bets\n"));
        if let Some(ref dir) = out_dir {
            fs::write(dir.join(format!("exit_{ms}.md")), md.as_bytes()).expect("write md");
            fs::write(dir.join(format!("exit_{ms}.json")), js.as_bytes()).expect("write json");
        }
        println!(
            "exit_bets_unmeasured: milestone={ms} base_due={} listed_due={} open={}",
            sec.due_counts[idx],
            sec.due_bets.len(),
            sec.due_bets.iter().filter(|b| b.blocks).count()
        );
    }

    // 2. Synthetic decisions: BET-09 held, BET-29 partly-falsified, BET-15 untested under variant,
    //    BET-18 failed-short at 0.62 (open before ADR, failed-short after ADR).
    for (gid, ctrl, measured, mv) in [
        (
            "GATE-PHYLUM-02",
            "NC-0301",
            "0",
            vec![("mixed_cohort_digest_mismatches", "0")],
        ),
        (
            "GATE-SPARK-10",
            "NC-0302",
            "4",
            vec![("bucket_count_required", "4")],
        ),
    ] {
        let g = snap.gates.get_mut(gid).expect("gate");
        g.controls = vec![ctrl.to_owned()];
        g.parts = vec![GatePartRecord {
            milestone: "M2".to_owned(),
            status: GateStatus::Pass,
            measured: measured.to_owned(),
            recorded_date: "2026-12-16".to_owned(),
            recorded_session: "session:verifier".to_owned(),
            implemented_by: "session:implementer".to_owned(),
            controls_caught: Some(true),
            measured_values: mv
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
            ..GatePartRecord::default()
        }];
    }
    let g3 = snap
        .gates
        .get_mut("GATE-PHYLUM-03")
        .expect("GATE-PHYLUM-03");
    g3.controls = vec!["NC-0303".to_owned()];
    g3.parts = vec![GatePartRecord {
        milestone: "M2".to_owned(),
        status: GateStatus::Fail,
        measured: "0.62".to_owned(),
        recorded_date: "2026-12-16".to_owned(),
        recorded_session: "session:verifier".to_owned(),
        implemented_by: "session:implementer".to_owned(),
        controls_caught: Some(true),
        measured_values: BTreeMap::from([
            (
                "incumbent_loss_both_metrics_flag".to_owned(),
                "0".to_owned(),
            ),
            ("mixed_batch_ratio".to_owned(), "0.62".to_owned()),
        ]),
        ..GatePartRecord::default()
    }];
    let bet18 = bets.get("BET-18").expect("BET-18");
    let mut syn_ctx = BetDecisionContext::from_snapshot(&snap, None);
    syn_ctx.set_kill_not_fired("KILL-PHYLUM");
    let before = bet_status(bet18, &snap, &syn_ctx, "M2");
    assert_eq!(before.exit_state.kind_str(), "open");
    assert!(before.blocks);
    syn_ctx.live_adrs = Some(BTreeSet::from(["docs/adr/bet-18-M2.md".to_owned()]));
    let after = bet_status(bet18, &snap, &syn_ctx, "M2");
    assert_eq!(after.exit_state.kind_str(), "failed-short");
    assert!(!after.blocks);

    let sec_m2 = evaluate_bets_for_exit(&bets, &register, &snap, &syn_ctx, "M2", &[], None, true);
    let rep_m2 = status_report(&bets, &snap, Some("M2"), Some(&sec_m2.all_exit_states));
    let readme_tbl = render_readme_bets_table(&rep_m2, true);
    let readme_doc =
        format!("# Bets Table\n\n<!-- bets:begin -->\n{readme_tbl}<!-- bets:end -->\n");
    check_readme_bets_table(
        &readme_doc,
        &bets,
        &snap,
        "M2",
        &sec_m2.all_exit_states,
        true,
    )
    .expect("README bets table round-trip");
    if let Some(ref dir) = out_dir {
        fs::write(dir.join("readme_bets_M2.md"), readme_doc.as_bytes()).expect("write readme");
    }

    let digest = bets.canonical_digest().expect("bets canonical digest");
    println!("BET_REGISTER_DIGEST={digest}");
    println!("BET18_BEFORE={}", before.exit_state.kind_str());
    println!("BET18_AFTER={}", after.exit_state.kind_str());
    println!(
        "DUE_COUNTS={},{},{},{},{},{},{},{},{}",
        counts[0],
        counts[1],
        counts[2],
        counts[3],
        counts[4],
        counts[5],
        counts[6],
        counts[7],
        counts[8]
    );
    println!("BETS_REGISTRY_E2E_OK=1");
}

trait BlockingBetExt {
    fn bet_id_matches(&self, bet_id: &str) -> bool;
}

impl BlockingBetExt for frob_conformance::exit::BlockingItem {
    fn bet_id_matches(&self, bet_id: &str) -> bool {
        self.gate_id == bet_id
    }
}

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_fixture_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-bets-register-tests")
        .join(format!("{label}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create isolated fixture dir");
    dir
}

fn copy_live_exit_registries(src_root: &Path, dst_root: &Path) {
    for rel in [
        GATES_REGISTRY_PATH,
        MILESTONES_PATH,
        CONTROLS_PATH,
        BETS_REGISTRY_PATH,
    ] {
        let dst = dst_root.join(rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).expect("create fixture parent dir");
        }
        fs::copy(src_root.join(rel), &dst).expect("copy live registry into isolated fixture");
    }
}

#[test]
fn query_exit_tree_readme_check_good_malformed_and_missing() {
    let root = repo_root();
    let (bets, register, snap, _) = load_live();

    // 1. Isolated fixture with live registries and generated valid M1 README table.
    let tmp = scratch_fixture_dir("readme_wiring");
    copy_live_exit_registries(&root, &tmp);

    let gates_snap = snapshot_from_register(&register, "M1");
    let ctx = BetDecisionContext::from_register(&register, "M1", Some(&tmp), None, BTreeMap::new());
    let sec = evaluate_bets_for_exit(&bets, &register, &gates_snap, &ctx, "M1", &[], None, true);
    let rep_m1 = status_report(&bets, &gates_snap, Some("M1"), Some(&sec.all_exit_states));
    let table_md = render_readme_bets_table(&rep_m1, true);
    let rep_m1_disk = status_report(&bets, &snap, Some("M1"), Some(&sec.all_exit_states));
    assert_eq!(
        table_md,
        render_readme_bets_table(&rep_m1_disk, true),
        "snapshot_from_register and GateSnapshot::from_bytes must produce identical README tables"
    );

    let valid_readme =
        format!("# Isolated Fixture README\n\n<!-- bets:begin -->\n{table_md}<!-- bets:end -->\n");
    fs::write(tmp.join("README.md"), valid_readme.as_bytes()).expect("write valid README.md");

    let rep_good = query_exit_tree(&tmp, "M1", &ExitQueryOptions::default())
        .expect("query_exit_tree M1 with valid generated README");
    let good_bets = rep_good
        .bets
        .as_ref()
        .expect("Bets section loaded from live bets.toml");
    assert!(
        !good_bets
            .findings
            .iter()
            .any(|f| f.reason == REASON_BET_README_DRIFT),
        "valid generated README must have zero bet-readme-drift findings, got: {:?}",
        good_bets.findings
    );
    assert!(
        !rep_good.has_blocking_reason(REASON_BET_README_DRIFT),
        "valid generated README must not block with bet-readme-drift, got: {:?}",
        rep_good.blocking
    );

    // 2. Edit ONLY the opening delimiter (`<!-- bets:begin -->` -> `<!-- bets:begn -->`):
    //    query_exit_tree with default options MUST still pass the malformed README to check (d)
    //    and block with `bet-readme-drift` rather than silently skipping the check.
    let malformed_readme = valid_readme.replacen("<!-- bets:begin -->", "<!-- bets:begn -->", 1);
    assert_ne!(malformed_readme, valid_readme);
    fs::write(tmp.join("README.md"), malformed_readme.as_bytes())
        .expect("write malformed opening-delimiter README.md");

    let rep_malformed = query_exit_tree(&tmp, "M1", &ExitQueryOptions::default())
        .expect("query_exit_tree M1 with malformed README returns blocking ExitReport");
    assert_eq!(rep_malformed.verdict, ExitVerdict::NotReady);
    let malformed_bets = rep_malformed
        .bets
        .as_ref()
        .expect("Bets section present on malformed README run");
    assert!(
        malformed_bets
            .findings
            .iter()
            .any(|f| f.bet_id == "README.md" && f.reason == REASON_BET_README_DRIFT),
        "malformed opening delimiter must emit bet-readme-drift in bets.findings, got: {:?}",
        malformed_bets.findings
    );
    assert!(
        rep_malformed
            .blocking
            .iter()
            .any(|b| b.gate_id == "README.md" && b.reason == REASON_BET_README_DRIFT),
        "malformed opening delimiter must block exit with bet-readme-drift, got: {:?}",
        rep_malformed.blocking
    );

    // 3. README with no bets markers at all must likewise block with `bet-readme-drift`.
    fs::write(tmp.join("README.md"), "# Fixture without bets block\n")
        .expect("write markerless README.md");
    let rep_no_markers = query_exit_tree(&tmp, "M1", &ExitQueryOptions::default())
        .expect("query_exit_tree M1 with markerless README returns blocking ExitReport");
    assert_eq!(rep_no_markers.verdict, ExitVerdict::NotReady);
    assert!(
        rep_no_markers
            .blocking
            .iter()
            .any(|b| b.gate_id == "README.md" && b.reason == REASON_BET_README_DRIFT),
        "markerless README must block exit with bet-readme-drift, got: {:?}",
        rep_no_markers.blocking
    );

    // 4. Isolated fixture with live bets.toml and unavailable README.md must fail explicitly at M1+.
    let tmp_missing = scratch_fixture_dir("readme_missing");
    copy_live_exit_registries(&root, &tmp_missing);
    let err = query_exit_tree(&tmp_missing, "M1", &ExitQueryOptions::default())
        .expect_err("query_exit_tree M1 with live bets.toml and missing README.md must fail");
    assert!(
        matches!(err, ExitQueryError::Io(ref msg) if msg.contains("README.md")),
        "missing README.md with live bets.toml must return ExitQueryError::Io naming README.md, got: {err:?}"
    );
}

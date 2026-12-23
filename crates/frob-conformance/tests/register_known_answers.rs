#![deny(unsafe_code)]
#![allow(clippy::print_stdout)]

//! Unit and conformance suite for `N40-KA`: the 32 known answers of the gate register and
//! milestone layer (`KA-850..=KA-881`, `GATE-GAUNT-02`, `GATE-GAUNT-10`, §40, §42.4, §43).
//!
//! Run: `FROB_TEST_SEED=0 cargo test -p frob-conformance register_known_answers`
//! Honors `FROB_N40_KA_ROOT` (workspace override for planted scratch copies) and
//! `FROB_MILESTONE` (milestone filter, default `M0`).

#[path = "support/register_known_answers.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_ka_rows, validate_ledger,
    validate_provisional_tags,
};
use frob_conformance::control_runner::{
    ControlEval, ControlRunnerConfig, ControlStatus, run_controls_for_gate_default,
};
use frob_conformance::controls::serialize_controls_file;
use frob_conformance::exit::open::OPEN_PATH;
use frob_conformance::exit::query::{
    EXPECTED_ADMISSION_LOAD, EXPECTED_CONVERGENCE_LOAD, EXPECTED_CONVERGENCE_PRINTED_TABLE,
    EXPECTED_EXIT_REREAD_COUNTS, EXPECTED_KILL_LOAD, compute_load_table,
};
use frob_conformance::exit::review::{Disposition, EXIT_PROCEDURE_STEPS, EXIT_REQUIREMENTS};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::known_answers::coverage::{
    CoveragePlanTime, check_changes_are_dated, load_plan_time_seed,
};
use frob_conformance::known_answers::{
    Eligibility, ValidationOptions, check_printouts_match, load_and_validate, pending_ka_ranges,
    validate_ids_and_history,
};
use frob_conformance::reasons::HarnessReason;
use frob_conformance::register::kill::{KillDecision, KillOutcome, ScopeKind};
use frob_conformance::register::late::{
    NEXAR_CONVERGENCE_IDS, late_counts, late_kills_by_exit, late_parts_by_exit,
};
use frob_conformance::register::ledger::{
    body as ledger_body, foundations as ledger_foundations, late as ledger_late,
    mind1 as ledger_mind1, mind2 as ledger_mind2, record as ledger_record,
    tenfold as ledger_tenfold,
};
use frob_conformance::register::milestones::{MILESTONES_PATH, MilestoneId, MilestoneRegistry};
use frob_conformance::register::row::{Claim, parse_milestone_ord};
use frob_conformance::register::validate::{ValidationContext, parse_register_bytes, validate};
use frob_conformance::status_accounting::{self, evaluate_nc_0561};
use frob_conformance::tiers::{Ctx, Milestone, Outcome, Site, Tier, builtins};
use frob_core::registry::ev_matrix::EV_MATRIX_REL;
use frob_core::testkit::registry::{
    CONTROLS_PATH, Controls, KNOWN_ANSWERS_PATH, KnownAnswers, Row,
};

use support::{
    COMPILED_CONVERGENCE_TABLES, ELEVEN_SCOPE_KINDS, N40_KA_COUNT, N40_KA_FIRST, N40_KA_LAST,
    PLAN_INTRODUCED_KILLS, REGISTER_KA_BINDINGS, RowEval, active_milestone, active_root,
    compiled_convergence_rows, eval_ka_853, eval_ka_863_checked, eval_ka_863_with_protocol,
    eval_ka_868_checked, eval_ka_869_checked, eval_ka_878_checked, load_register,
    stated_ka_854_convergence_sum,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n40-ka")
        .join(format!("{label}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn copy_rel(src_root: &Path, dst_root: &Path, rel: &str) {
    let dst = dst_root.join(rel);
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).expect("mkdir parent");
    }
    let res = fs::copy(src_root.join(rel), &dst);
    assert!(res.is_ok(), "copy `{rel}` into scratch: {res:?}");
}

/// Copy the top-level `docs/adr/*.md` files: a scratch root with `registries/open.toml` needs
/// them, because open.toml's rule 4 requires each closed row's decision ADR under the root
/// (OPEN-SUITE-2 closed with one).
fn copy_adrs(src_root: &Path, dst_root: &Path) {
    for entry in fs::read_dir(src_root.join("docs/adr")).expect("read docs/adr") {
        let path = entry.expect("docs/adr entry").path();
        if path.is_file() {
            let name = path
                .file_name()
                .expect("file name")
                .to_string_lossy()
                .into_owned();
            copy_rel(src_root, dst_root, &format!("docs/adr/{name}"));
        }
    }
}

fn n40_rows(ka: &KnownAnswers) -> Vec<&Row> {
    ka.all()
        .iter()
        .filter(|r| {
            r.id.strip_prefix("KA-")
                .and_then(|s| s.parse::<u64>().ok())
                .is_some_and(|n| (N40_KA_FIRST..=N40_KA_LAST).contains(&n))
        })
        .collect()
}

fn build_g0_table() -> frob_conformance::tiers::TierTable {
    builtins::g0_table()
        .and_then(status_accounting::extend_g0_table)
        .and_then(support::extend)
        .expect("build G0 TierTable with register_known_answers bindings")
}

#[test]
fn schedule_gate_selects_the_live_threshold_and_catches_the_relaxed_estimate() {
    use frob_conformance::tiers::{RunOptions, select_entries};

    const GATE: &str = "GATE-PROG-SCHEDULE";
    let opts = RunOptions {
        filter: Some(GATE.to_owned()),
        milestone: Milestone::M1,
        ..RunOptions::from_env()
    };
    let selected = select_entries(&build_g0_table(), &opts).expect("schedule gate filter");
    let row = selected
        .entries
        .iter()
        .find(|entry| entry.id == "ka:KA-873@host")
        .expect("KA-873 must run for the schedule gate");
    assert!(row.controls.contains(&"NC-0645"));
    let root = active_root();
    let (controls, _) = Controls::load(&root).expect("load controls");
    let mut cfg = ControlRunnerConfig::new(root, Milestone::M1);
    cfg.evidence_dir = None;
    let result = run_controls_for_gate_default(GATE, true, &controls, &cfg);
    let line = result
        .lines
        .iter()
        .find(|line| line.id == "NC-0645")
        .expect("schedule control missing");
    assert_eq!(line.status, ControlStatus::Caught, "{line:?}");
    assert_eq!(
        line.observed,
        "KA-873 schedule threshold 12.0 instead of expected 10.5"
    );
}

// ============================================================================
// Core registry, binding, control, append-only, due, and allocation tests
// ============================================================================

#[test]
fn all_rows_pinned() {
    let root = active_root();
    let ms = active_milestone();
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let mut opts = ValidationOptions::for_root(&root);
    opts.controls = Some(&controls);
    let (ka, report) = load_and_validate(&root, &opts).expect("load & validate known_answers.toml");

    let rows = n40_rows(&ka);
    assert_eq!(rows.len(), N40_KA_COUNT, "expected 32 N40-KA rows");

    let g0 = build_g0_table();
    let bound_ids: BTreeSet<&str> = g0.entries().iter().map(|e| e.id).collect();
    let mut due_passed = 0usize;
    let mut due_unbound: Vec<&'static str> = Vec::new();
    let mut not_yet_due = 0usize;

    for (idx, spec) in REGISTER_KA_BINDINGS.iter().enumerate() {
        let row = rows[idx];
        assert_eq!(row.id, spec.id, "table order mismatch at index {idx}");
        assert_eq!(row.owner, "GATE-GAUNT-10");
        assert_eq!(row.fixture, "gate-register");
        assert_eq!(row.tier, "G0");
        assert_eq!(row.sites, vec!["host".to_owned()]);
        assert_eq!(row.derivation, "docs/derivations/gate-register.md");
        assert!(row.printed.is_empty());
        let row_ncs: Vec<&str> = row.control.nc.iter().map(String::as_str).collect();
        assert_eq!(
            row_ncs.as_slice(),
            spec.controls,
            "{} control.nc in known_answers.toml must match dedicated N40-KA control(s)",
            spec.id
        );

        let rr = report.row(spec.id).expect("row report present");
        assert!(
            rr.is_eligible(),
            "{} must load as `eligible`, got: {} (states: {:?})",
            spec.id,
            rr.eligibility,
            rr.states
        );

        let row_due = Milestone::parse(row.due.trim()).expect("valid due milestone");
        assert_eq!(row_due, spec.due, "due milestone mismatch on {}", spec.id);

        if row_due <= ms {
            assert!(
                bound_ids.contains(spec.binding_id),
                "due row {} ({}) is unbound: missing `{}` in G0 TierTable",
                spec.id,
                row.due,
                spec.binding_id
            );
            match spec.eval_checked(&root) {
                RowEval::Pass(recomputed) => {
                    println!(
                        "row={} slug={} due={} status=pass bead={} observed={recomputed}",
                        spec.id, row.slug, row.due, spec.pinning_bead
                    );
                    due_passed += 1;
                }
                RowEval::Unbound { bead, detail } => {
                    println!(
                        "row={} slug={} due={} status=unbound bead={bead} reason={detail}",
                        spec.id, row.slug, row.due
                    );
                    due_unbound.push(spec.id);
                }
                RowEval::Fail(e) => {
                    panic!("pinning check failed for {}: {e}", spec.id);
                }
            }
        } else {
            println!(
                "row={} slug={} due={} status=not-yet-due bead={}",
                spec.id, row.slug, row.due, spec.pinning_bead
            );
            not_yet_due += 1;
        }
    }

    let (expected_due, expected_unbound): (usize, &[&str]) = match ms {
        Milestone::M0 => (23, &["KA-878"]),
        Milestone::M1 => (29, &["KA-873", "KA-878"]),
        Milestone::M2 | Milestone::M3 => (31, &["KA-868", "KA-869", "KA-873", "KA-878"]),
        _ => (32, &["KA-868", "KA-869", "KA-873", "KA-878"]),
    };
    assert_eq!(
        due_unbound.as_slice(),
        expected_unbound,
        "at {}, only rows whose pinning beads are still open may be unbound; got: {due_unbound:?}",
        ms.as_str()
    );
    assert_eq!(
        due_passed + due_unbound.len(),
        expected_due,
        "at {}, expected {expected_due} due rows accounted ({} passed + {} unbound)",
        ms.as_str(),
        due_passed,
        due_unbound.len()
    );
    assert_eq!(due_passed + due_unbound.len() + not_yet_due, N40_KA_COUNT);

    // Verify `ka:KA-863@host` (N40-05, now bound) and `ka:KA-866@host` (N40-07, now bound)
    // return Outcome::Pass, while still-open M0 row `KA-878` (N40-35) returns Outcome::Obligation.
    let mut ctx = Ctx {
        seed: 0,
        tier: Tier::G0Laws,
        site: Site::Host,
        milestone: ms,
        workspace_root: root,
        requested_count: None,
        target_count: None,
    };
    for (entry_id, exp_ctrl) in [("ka:KA-863@host", "NC-0622"), ("ka:KA-866@host", "NC-0638")] {
        let entry = g0
            .entries()
            .iter()
            .find(|e| e.id == entry_id)
            .unwrap_or_else(|| panic!("{entry_id} entry present"));
        assert_eq!(entry.controls, &[exp_ctrl]);
        assert!(
            matches!((entry.run)(&mut ctx), Outcome::Pass { .. }),
            "{entry_id} must pass once its pinning bead is bound"
        );
    }
    let (entry_id, exp_ctrl, exp_bead) = ("ka:KA-878@host", "NC-0650", "N40-35");
    let entry = g0
        .entries()
        .iter()
        .find(|e| e.id == entry_id)
        .unwrap_or_else(|| panic!("{entry_id} entry present"));
    assert_eq!(entry.controls, &[exp_ctrl]);
    match (entry.run)(&mut ctx) {
        Outcome::Obligation { reason } => {
            assert!(
                reason.contains("unbound") && reason.contains(exp_bead),
                "expected unbound {exp_bead} obligation for {entry_id}, got: {reason}"
            );
        }
        other => {
            panic!(
                "{entry_id} must report unbound Obligation while {exp_bead} is absent, got: {other:?}"
            )
        }
    }
}

#[test]
fn all_controls_bite() {
    let root = active_root();
    let reg = load_register(&root).expect("load registries/gates.toml");

    // 1. Registered controls in controls.toml resolve for all 32 rows, match each row's dedicated
    //    control binding (zero unrelated NC-0561/NC-0562 reuse), and every one of the 32 row
    //    controls (NC-0622..=NC-0653) + NC-0561/NC-0562 is `ControlStatus::Caught` through the
    //    real default control runner.
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let (ka, _) = load_and_validate(&root, &ValidationOptions::for_root(&root))
        .expect("load known_answers.toml");
    let mut n40_control_subset = Vec::new();
    let mut seen_ncs = BTreeSet::new();
    for (row, spec) in n40_rows(&ka).into_iter().zip(REGISTER_KA_BINDINGS.iter()) {
        assert_eq!(row.id, spec.id);
        let row_ncs: Vec<&str> = row.control.nc.iter().map(String::as_str).collect();
        assert_eq!(
            row_ncs.as_slice(),
            spec.controls,
            "{} must bind to its own dedicated control(s)",
            row.id
        );
        // Only KA-853 (CX-438..CX-443, which includes CX-440 self-cert and CX-443 hand-edit)
        // may cite NC-0561 or NC-0562.
        if row.id != "KA-853" {
            assert!(
                !row_ncs.contains(&"NC-0561") && !row_ncs.contains(&"NC-0562"),
                "{} must not reuse unrelated NC-0561/NC-0562",
                row.id
            );
        }
        let mut has_own_seed = false;
        for &nc in spec.controls {
            let c = controls
                .get(nc)
                .unwrap_or_else(|| panic!("{} cites unknown control `{nc}`", row.id));
            if c.seed == row.id {
                has_own_seed = true;
            }
            if seen_ncs.insert(nc) {
                n40_control_subset.push(c.clone());
            }
        }
        assert!(
            has_own_seed,
            "{} must have a dedicated control with seed == `{}`",
            row.id, row.id
        );
    }
    n40_control_subset.sort_by_key(|c| {
        c.id.strip_prefix("NC-")
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or(u64::MAX)
    });
    let subset_all =
        Controls::parse_str(&serialize_controls_file(&n40_control_subset), CONTROLS_PATH)
            .expect("serialize all N40-KA controls");
    let mut cfg_all = ControlRunnerConfig::new(root.clone(), Milestone::M4);
    cfg_all.evidence_dir = None;
    let verdict_all = run_controls_for_gate_default("GATE-GAUNT-10", true, &subset_all, &cfg_all);
    assert_eq!(verdict_all.lines.len(), n40_control_subset.len());
    for line in &verdict_all.lines {
        assert_eq!(
            line.status,
            ControlStatus::Caught,
            "N40-KA control `{}` must be Caught through default control runner: {line:?}",
            line.id
        );
    }
    assert_eq!(verdict_all.missed_count(), 0);
    assert_eq!(verdict_all.stale_count(), 0);

    // 2. Plant KA-858 control: row carrying reserved identifier `INT-FSIM-12` must be rejected.
    let mut reg_int12 = reg.clone();
    let mut cloned = reg_int12
        .get("INT-FSIM-11")
        .expect("INT-FSIM-11 present")
        .clone();
    cloned.id = "INT-FSIM-12".to_owned();
    reg_int12.gates.push(cloned);
    let ctx = ValidationContext {
        retired_ids: reg_int12.retired_ids.iter().cloned().collect(),
        ..ValidationContext::default()
    };
    let v_int12 = validate(&reg_int12, &ctx);
    assert!(
        v_int12
            .iter()
            .any(|v| v.gate_id.as_deref() == Some("INT-FSIM-12") && v.reason == "reused-id"),
        "planted INT-FSIM-12 must fail with reused-id: {v_int12:?}"
    );

    // 3. Plant KA-880 control: KILL-POOL entered with `reread = []` shifts re-read counts from
    //    [0,0,0,3,1,0,2,0,0] to [0,0,0,2,1,0,2,0,0].
    let mut reg_pool = reg.clone();
    let pool = reg_pool
        .gates
        .iter_mut()
        .find(|g| g.id == "KILL-POOL")
        .expect("KILL-POOL present");
    pool.kill.reread.clear();
    let lt_pool = compute_load_table(&reg_pool);
    assert_eq!(
        lt_pool.kill_exit_reread,
        [0, 0, 0, 2, 1, 0, 2, 0, 0],
        "clearing KILL-POOL reread must change M3 re-read count from 3 to 2"
    );
    assert_ne!(lt_pool.kill_exit_reread, EXPECTED_EXIT_REREAD_COUNTS);

    // 4. Plant KA-881 control: `scope = "family:cuda"` on a `backend` kill row fails
    //    `decision-scope-invalid`.
    let mut reg_scope = reg.clone();
    let backend_kill = reg_scope
        .gates
        .iter_mut()
        .find(|g| g.is_kill() && g.kill.scope_kind == Some(ScopeKind::Backend))
        .expect("backend-scoped kill row");
    backend_kill.kill.decisions.push(KillDecision {
        outcome: KillOutcome::NotFired,
        adr: "docs/adr/ADR-TEST.md".to_owned(),
        date: "2026-12-16".to_owned(),
        session: "session:verifier".to_owned(),
        receipts: Vec::new(),
        exit: Some("M2".to_owned()),
        scope: Some("family:cuda".to_owned()),
        reading: None,
        deferred_to: None,
        reason: None,
        fallback_form: None,
    });
    let v_scope = validate(&reg_scope, &ValidationContext::default());
    assert!(
        v_scope.iter().any(|v| v.reason == "decision-scope-invalid"),
        "planted scope=family:cuda on backend row must fail decision-scope-invalid: {v_scope:?}"
    );

    // 5. Plant KA-853 failing bindings (real N40-01 write-time refusal + N38b-19 record_gate NC-0561):
    //    (a) Live NC-0561 evaluator runs real `record_gate` and refuses self-certified submission.
    let gaunt10_fx = fs::read_to_string(root.join("fixtures/gauntlet/own_gaunt10_status.toml"))
        .expect("read own_gaunt10_status.toml");
    assert!(
        matches!(
            evaluate_nc_0561(&gaunt10_fx),
            ControlEval::Failed { ref observed } if observed.contains("self-certified")
        ),
        "NC-0561 real record_gate check must refuse self-certified submission"
    );
    //    (b) Planting a self-certified PASS part on GATE-GAUNT-10 in a scratch copy of
    //        registries/gates.toml makes `eval_ka_853` fail citing `self-certified`.
    let tmp_853_self = scratch_dir("ka853-self-certified");
    copy_rel(
        &root,
        &tmp_853_self,
        "fixtures/gauntlet/own_gaunt10_status.toml",
    );
    let raw_gates_live = fs::read_to_string(root.join(GATES_PATH)).expect("read gates.toml");
    let g10_pos = raw_gates_live
        .find("id = \"GATE-GAUNT-10\"")
        .expect("GATE-GAUNT-10 in gates.toml");
    let g10_next = raw_gates_live[g10_pos..]
        .find("\n[[gate]]")
        .map(|o| g10_pos + o)
        .unwrap_or(raw_gates_live.len());
    let g10_block = &raw_gates_live[g10_pos..g10_next];
    let g10_mutated = g10_block
        .replacen("status = \"not-run\"", "status = \"pass\"", 1)
        .replacen("measured = \"\"", "measured = \"views_equal = true\"", 1)
        .replacen(
            "recorded = { date = \"\", session = \"\", implemented_by = \"\" }",
            "recorded = { date = \"2026-12-16\", session = \"s1\", implemented_by = \"s1\" }\ncommit = \"0123456789abcdef0123456789abcdef01234567\"\ncommand = \"cargo test -p frob-conformance --test g0_laws -- GATE-GAUNT-10\"\nreceipt = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\nfingerprint = \"fp:host-0001\"\nseed = \"0\"",
            1,
        );
    assert_ne!(g10_mutated, g10_block, "must mutate GATE-GAUNT-10 part");
    let mut gates_self_cert = String::with_capacity(raw_gates_live.len() + 256);
    gates_self_cert.push_str(&raw_gates_live[..g10_pos]);
    gates_self_cert.push_str(&g10_mutated);
    gates_self_cert.push_str(&raw_gates_live[g10_next..]);
    fs::create_dir_all(tmp_853_self.join("registries")).expect("mkdir registries");
    fs::write(tmp_853_self.join(GATES_PATH), gates_self_cert.as_bytes())
        .expect("write self-cert gates.toml");
    let err_853_self = eval_ka_853(&tmp_853_self)
        .expect_err("planted self-certified GATE-GAUNT-10 pass must fail eval_ka_853");
    assert!(
        err_853_self.contains("self-certified") && err_853_self.contains("GATE-GAUNT-10"),
        "expected self-certified on GATE-GAUNT-10, got: {err_853_self}"
    );
    //    (c) Planting empty controls on the same PASS part makes `eval_ka_853` fail with
    //        `pass-without-control`.
    let tmp_853_noctrl = scratch_dir("ka853-no-control");
    copy_rel(
        &root,
        &tmp_853_noctrl,
        "fixtures/gauntlet/own_gaunt10_status.toml",
    );
    let g10_noctrl_block = {
        let mut rebuilt = String::with_capacity(g10_mutated.len());
        let mut replaced_controls = false;
        for line in g10_mutated.lines() {
            if !replaced_controls && line.starts_with("controls = [") {
                rebuilt.push_str("controls = []\n");
                replaced_controls = true;
            } else {
                rebuilt.push_str(line);
                rebuilt.push('\n');
            }
        }
        rebuilt.replace(
            "session = \"s1\", implemented_by = \"s1\"",
            "session = \"s2\", implemented_by = \"s1\"",
        )
    };
    assert!(
        g10_noctrl_block.contains("controls = []"),
        "must clear GATE-GAUNT-10 controls list for pass-without-control plant"
    );
    let mut gates_noctrl = String::with_capacity(raw_gates_live.len() + 256);
    gates_noctrl.push_str(&raw_gates_live[..g10_pos]);
    gates_noctrl.push_str(&g10_noctrl_block);
    gates_noctrl.push_str(&raw_gates_live[g10_next..]);
    fs::create_dir_all(tmp_853_noctrl.join("registries")).expect("mkdir registries");
    fs::write(tmp_853_noctrl.join(GATES_PATH), gates_noctrl.as_bytes())
        .expect("write noctrl gates.toml");
    let err_853_noctrl = eval_ka_853(&tmp_853_noctrl)
        .expect_err("planted pass-without-control on GATE-GAUNT-10 must fail eval_ka_853");
    assert!(
        err_853_noctrl.contains("pass-without-control"),
        "expected pass-without-control, got: {err_853_noctrl}"
    );

    // 6. Plant KA-863 failing binding (real D-6 Moonshot cap + NC-0622 + bound N40-05 exit protocol):
    //    (a) Clean root passes live with 5 requirements, 12 steps, 6 dispositions, cap 4.
    match eval_ka_863_checked(&root) {
        RowEval::Pass(obs) => {
            assert!(
                obs.contains("5 requirements, 12 steps, 6 dispositions, cap 4"),
                "unexpected KA-863 observation: {obs}"
            );
        }
        other => panic!("clean KA-863 must pass once N40-05 is bound, got: {other:?}"),
    }
    //    (b) Planting a 5th active Moonshot in a scratch copy of registries/ev_matrix.toml
    //        (with non-empty `adr` so the loader's queue-change check passes and D-6's cap check
    //        fires) makes `eval_ka_863_checked` FAIL with D-6 CapExceeded (not Unbound / Pass).
    let tmp_863_five = scratch_dir("ka863-five-moonshots");
    let raw_ev = fs::read_to_string(root.join(EV_MATRIX_REL)).expect("read ev_matrix.toml");
    let mut mut_ev = String::with_capacity(raw_ev.len() + 128);
    let mut flipped = 0usize;
    let mut need_adr = false;
    for line in raw_ev.lines() {
        if flipped < 5 && line == "state = \"queued\"" {
            mut_ev.push_str("state = \"active\"\n");
            flipped += 1;
            need_adr = true;
        } else if need_adr && line == "adr = \"\"" {
            mut_ev.push_str("adr = \"ADR-TEST-D6-CAP\"\n");
            need_adr = false;
        } else {
            mut_ev.push_str(line);
            mut_ev.push('\n');
        }
    }
    assert_eq!(
        flipped, 5,
        "expected at least 5 queued Moonshot items in ev_matrix.toml"
    );
    assert!(
        !need_adr,
        "every flipped Moonshot queue item must have its `adr` field populated"
    );
    fs::create_dir_all(tmp_863_five.join("registries")).expect("mkdir registries");
    fs::write(tmp_863_five.join(EV_MATRIX_REL), mut_ev.as_bytes())
        .expect("write 5-active ev_matrix.toml");
    match eval_ka_863_checked(&tmp_863_five) {
        RowEval::Fail(msg) => {
            assert!(
                msg.contains("moonshot cap exceeded: 5 active item(s) exceed cap of 4"),
                "expected D-6 5-active CapExceeded diagnostic, got: {msg}"
            );
        }
        other => panic!("5 active Moonshots MUST fail KA-863 with RowEval::Fail, got: {other:?}"),
    }
    //    (c) Registered control NC-0622 runs through the real control runner and is caught.
    let nc0622 = controls
        .get("NC-0622")
        .expect("NC-0622 registered in controls.toml")
        .clone();
    assert_eq!(nc0622.seed, "KA-863");
    let subset_622 = Controls::parse_str(&serialize_controls_file(&[nc0622]), CONTROLS_PATH)
        .expect("serialize NC-0622");
    let mut cfg_622 = ControlRunnerConfig::new(root.clone(), Milestone::M0);
    cfg_622.evidence_dir = None;
    let verdict_622 = run_controls_for_gate_default("GATE-GAUNT-10", true, &subset_622, &cfg_622);
    assert_eq!(verdict_622.lines.len(), 1);
    assert_eq!(
        verdict_622.lines[0].status,
        ControlStatus::Caught,
        "NC-0622 must be caught through default control runner: {verdict_622:?}"
    );
    assert_eq!(verdict_622.caught_count(), 1);
    assert_eq!(verdict_622.missed_count(), 0);
    //    (d) Negative control on real protocol tables: dropping one entry from EXIT_REQUIREMENTS,
    //        EXIT_PROCEDURE_STEPS, or Disposition::ALL MUST fail KA-863.
    match eval_ka_863_with_protocol(
        &root,
        &EXIT_REQUIREMENTS[..4],
        &EXIT_PROCEDURE_STEPS,
        &Disposition::ALL,
    ) {
        RowEval::Fail(msg) => assert!(msg.contains("requirements"), "got: {msg}"),
        other => panic!("dropping one exit requirement must fail KA-863, got: {other:?}"),
    }
    match eval_ka_863_with_protocol(
        &root,
        &EXIT_REQUIREMENTS,
        &EXIT_PROCEDURE_STEPS[..11],
        &Disposition::ALL,
    ) {
        RowEval::Fail(msg) => assert!(msg.contains("steps"), "got: {msg}"),
        other => panic!("dropping one exit step must fail KA-863, got: {other:?}"),
    }
    match eval_ka_863_with_protocol(
        &root,
        &EXIT_REQUIREMENTS,
        &EXIT_PROCEDURE_STEPS,
        &Disposition::ALL[..5],
    ) {
        RowEval::Fail(msg) => assert!(msg.contains("dispositions"), "got: {msg}"),
        other => panic!("dropping one disposition kind must fail KA-863, got: {other:?}"),
    }

    // 7. Plant KA-878 unchanged-count shifted-date control (TealCastle audit):
    //    (a) Clean root reports honest `Unbound(N40-35)` after validating live open.toml.
    assert!(
        matches!(
            eval_ka_878_checked(&root),
            RowEval::Unbound { bead: "N40-35", .. }
        ),
        "clean KA-878 must report Unbound(N40-35) while N40-35 is open"
    );
    //    (b) Shifting OPEN-PROG-4's deadline from M1 to M2 in a scratch registries/open.toml
    //        leaves the 6-question count unchanged at 6 and MUST fail KA-878 (`RowEval::Fail`).
    let tmp_878_shift = scratch_dir("ka878-shifted-date");
    let raw_open = fs::read_to_string(root.join(OPEN_PATH)).expect("read registries/open.toml");
    let p4_pos = raw_open
        .find("id = \"OPEN-PROG-4\"")
        .expect("OPEN-PROG-4 in registries/open.toml");
    let p4_next = raw_open[p4_pos..]
        .find("\n[[open]]")
        .map(|o| p4_pos + o)
        .unwrap_or(raw_open.len());
    let p4_block = &raw_open[p4_pos..p4_next];
    let p4_shifted = p4_block
        .replacen("deadline = \"M1\"", "deadline = \"M2\"", 1)
        .replacen("asked_at = \"M0\"", "asked_at = \"M1\"", 1);
    assert_ne!(p4_shifted, p4_block, "must shift OPEN-PROG-4 M1 -> M2");
    let mut open_shifted = String::with_capacity(raw_open.len() + 16);
    open_shifted.push_str(&raw_open[..p4_pos]);
    open_shifted.push_str(&p4_shifted);
    open_shifted.push_str(&raw_open[p4_next..]);
    fs::create_dir_all(tmp_878_shift.join("registries")).expect("mkdir registries");
    fs::write(tmp_878_shift.join(OPEN_PATH), open_shifted.as_bytes())
        .expect("write shifted open.toml");
    copy_adrs(&root, &tmp_878_shift);
    match eval_ka_878_checked(&tmp_878_shift) {
        RowEval::Fail(msg) => {
            assert!(
                msg.contains("OPEN-PROG-4") && msg.contains("M2") && msg.contains("M1"),
                "expected OPEN-PROG-4 shifted-date diagnostic, got: {msg}"
            );
        }
        other => panic!(
            "unchanged-count shifted due date on OPEN-PROG-4 MUST fail KA-878, got: {other:?}"
        ),
    }

    // 8. Plant KA-868 split-group and KA-869 loosened-pair controls on scratch gates.toml:
    //    Clean root reports honest `Unbound(N40-08)`; planted split [5,3,2,2,1] and loosened pair
    //    each MUST return `RowEval::Fail`.
    assert!(matches!(
        eval_ka_868_checked(&root),
        RowEval::Unbound { bead: "N40-08", .. }
    ));
    assert!(matches!(
        eval_ka_869_checked(&root),
        RowEval::Unbound { bead: "N40-08", .. }
    ));
    let tmp_868_split = scratch_dir("ka868-split-group");
    fs::create_dir_all(tmp_868_split.join("registries")).expect("mkdir registries");
    fs::write(
        tmp_868_split.join(GATES_PATH),
        "schema = \"frob.gates/1\"\n\
         [[shared_fixture]]\nfixture = \"a\"\ngates = [\"G1\",\"G2\",\"G3\",\"G4\",\"G5\"]\n\
         [[shared_fixture]]\nfixture = \"b\"\ngates = [\"G6\"]\n\
         [[shared_fixture]]\nfixture = \"c\"\ngates = [\"H1\",\"H2\",\"H3\"]\n\
         [[shared_fixture]]\nfixture = \"d\"\ngates = [\"I1\",\"I2\"]\n\
         [[shared_fixture]]\nfixture = \"e\"\ngates = [\"J1\",\"J2\"]\n",
    )
    .expect("write split shared_fixture gates.toml");
    assert!(
        matches!(eval_ka_868_checked(&tmp_868_split), RowEval::Fail(ref m) if m.contains("[5, 3, 2, 2, 1]")),
        "split shared_fixture group must fail KA-868"
    );
    let tmp_869_inv = scratch_dir("ka869-loosened-pair");
    fs::create_dir_all(tmp_869_inv.join("registries")).expect("mkdir registries");
    let mut rt_toml = String::from("schema = \"frob.gates/1\"\n");
    for i in 0..10 {
        let (t, l) = if i == 3 {
            ("1e-3", "1e-3")
        } else {
            ("1e-4", "1e-3")
        };
        rt_toml.push_str(&format!(
            "\n[[related_threshold]]\nid = \"RT-{i:02}\"\ntighter = \"{t}\"\nlooser = \"{l}\"\n"
        ));
    }
    fs::write(tmp_869_inv.join(GATES_PATH), rt_toml.as_bytes())
        .expect("write loosened related_threshold gates.toml");
    assert!(
        matches!(eval_ka_869_checked(&tmp_869_inv), RowEval::Fail(ref m) if m.contains("pair violation")),
        "loosened related_threshold pair must fail KA-869"
    );

    // 9. Plant a registries/gates.toml count change (dropping GATE-LEMMA-06) in a scratch tree
    //    and confirm the EXACT WHOLE affected set of all 32 rows (`["KA-854", "KA-855",
    //    "KA-860", "KA-871"]`) fails while every other bound row passes and only the six open
    //    pinning beads remain honestly unbound.
    let tmp = scratch_dir("gates-drop-one");
    copy_rel(&root, &tmp, KNOWN_ANSWERS_PATH);
    copy_rel(&root, &tmp, ALLOCATIONS_PATH);
    copy_rel(&root, &tmp, CONTROLS_PATH);
    copy_rel(&root, &tmp, "docs/derivations/gate-register.md");
    copy_rel(&root, &tmp, MILESTONES_PATH);
    copy_rel(&root, &tmp, "franken-stack.lock");
    copy_rel(&root, &tmp, EV_MATRIX_REL);
    copy_rel(&root, &tmp, OPEN_PATH);
    copy_rel(&root, &tmp, "scripts/exit/review.sh");
    copy_rel(&root, &tmp, "scripts/exit/checks.toml");
    copy_adrs(&root, &tmp);
    copy_rel(&root, &tmp, "fixtures/gauntlet/own_gaunt10_status.toml");
    copy_rel(&root, &tmp, frob_conformance::bets::BETS_REGISTRY_PATH);
    copy_rel(
        &root,
        &tmp,
        "crates/frob-conformance/registry/resolved_discrepancies.toml",
    );
    let raw_gates = fs::read_to_string(root.join(GATES_PATH)).expect("read gates.toml");
    let drop_start = raw_gates
        .find("\n[[gate]]\nid = \"GATE-LEMMA-06\"")
        .expect("find GATE-LEMMA-06 block");
    let after = &raw_gates[drop_start + 1..];
    let next_block = after[1..]
        .find("\n[[gate]]")
        .map(|o| drop_start + 1 + 1 + o)
        .unwrap_or(raw_gates.len());
    let mut mutated_gates = String::with_capacity(raw_gates.len());
    mutated_gates.push_str(&raw_gates[..drop_start]);
    mutated_gates.push_str(&raw_gates[next_block..]);
    fs::create_dir_all(tmp.join("registries")).expect("mkdir registries");
    fs::write(tmp.join(GATES_PATH), mutated_gates.as_bytes()).expect("write mutated gates.toml");

    let mut failed_ids = Vec::new();
    let mut unbound_ids = Vec::new();
    let mut passed_ids = Vec::new();
    for spec in REGISTER_KA_BINDINGS {
        match spec.eval_checked(&tmp) {
            RowEval::Fail(_) => failed_ids.push(spec.id),
            RowEval::Unbound { .. } => unbound_ids.push(spec.id),
            RowEval::Pass(_) => passed_ids.push(spec.id),
        }
    }
    assert_eq!(
        failed_ids,
        vec!["KA-854", "KA-855", "KA-860", "KA-871"],
        "dropping GATE-LEMMA-06 must fail the EXACT whole affected set (and zero other rows)"
    );
    assert_eq!(
        unbound_ids,
        vec!["KA-868", "KA-869", "KA-873", "KA-878"],
        "only the four remaining open pinning beads (N40-08/11/35) may be unbound on the GATE-LEMMA-06 drop scratch tree"
    );
    assert_eq!(
        failed_ids.len() + unbound_ids.len() + passed_ids.len(),
        N40_KA_COUNT
    );

    // 10. Plant off-by-one truth (278 instead of 279 in KA-854) in a scratch tree -> eval_ka_854 fails.
    let tmp_off = scratch_dir("off-by-one-278");
    copy_rel(&root, &tmp_off, GATES_PATH);
    copy_rel(&root, &tmp_off, ALLOCATIONS_PATH);
    copy_rel(&root, &tmp_off, "docs/derivations/gate-register.md");
    let ka_raw = fs::read_to_string(root.join(KNOWN_ANSWERS_PATH)).expect("read known_answers");
    let mutated_ka = ka_raw.replacen(
        "(sum 279 convergence rows)",
        "(sum 278 convergence rows)",
        1,
    );
    assert_ne!(mutated_ka, ka_raw, "expected 279 marker in KA-854");
    fs::create_dir_all(tmp_off.join("crates/frob-conformance/registry")).expect("mkdir reg");
    fs::write(tmp_off.join(KNOWN_ANSWERS_PATH), mutated_ka.as_bytes()).expect("write mutated ka");
    let off_err = support::eval_ka_854(&tmp_off)
        .expect_err("off-by-one 278 convergence row in KA-854 must fail");
    assert!(
        off_err.contains("278") && off_err.contains("279"),
        "expected error citing 278 vs 279, got: {off_err}"
    );
}

#[test]
fn ids_append_only() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    let base = ka.all();
    validate_ids_and_history(Some(base), base, KNOWN_ANSWERS_PATH, false)
        .expect("identical history must pass append-only check");
    let pending = pending_ka_ranges(base);
    validate_ka_rows(&ledger, base, KNOWN_ANSWERS_PATH, true, Some(&pending))
        .expect("identical history must pass contiguity check outside pending chapter ranges");

    // 1. Renumbering KA-850 -> KA-9999 must fail with `removed`.
    let mut renumbered = base.to_vec();
    let target = renumbered
        .iter_mut()
        .find(|r| r.id == "KA-850")
        .expect("KA-850 present");
    target.id = "KA-9999".to_owned();
    let err_renum = validate_ids_and_history(Some(base), &renumbered, KNOWN_ANSWERS_PATH, false)
        .expect_err("renumbering KA-850 must fail");
    assert_eq!(err_renum.reason, Some(HarnessReason::Removed));

    // 2. Reusing KA-850 with a different case must fail with `renumbered`.
    let mut reused = base.to_vec();
    let target2 = reused
        .iter_mut()
        .find(|r| r.id == "KA-850")
        .expect("KA-850 present");
    target2.case = "Mutated case text".to_owned();
    let err_reuse = validate_ids_and_history(Some(base), &reused, KNOWN_ANSWERS_PATH, false)
        .expect_err("mutating KA-850 case must fail");
    assert_eq!(err_reuse.reason, Some(HarnessReason::Renumbered));
}

#[test]
fn due_counts() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let rows = n40_rows(&ka);

    let mut by_due: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &rows {
        *by_due.entry(r.due.as_str()).or_insert(0) += 1;
    }
    assert_eq!(by_due.get("M0").copied().unwrap_or(0), 23);
    assert_eq!(by_due.get("M1").copied().unwrap_or(0), 6);
    assert_eq!(by_due.get("M2").copied().unwrap_or(0), 2);
    assert_eq!(by_due.get("M4").copied().unwrap_or(0), 1);
    assert_eq!(by_due.len(), 4, "unexpected due milestones: {by_due:?}");

    // Cumulative due checks: 23 at M0, 29 at M1, 31 at M2/M3, 32 from M4.
    let count_due = |ms: Milestone| -> usize {
        rows.iter()
            .filter(|r| Milestone::parse(r.due.trim()).is_some_and(|d| d <= ms))
            .count()
    };
    assert_eq!(count_due(Milestone::M0), 23);
    assert_eq!(count_due(Milestone::M1), 29);
    assert_eq!(count_due(Milestone::M2), 31);
    assert_eq!(count_due(Milestone::M3), 31);
    assert_eq!(count_due(Milestone::M4), 32);

    // Planted unbound row due at M0 vs due at M1:
    let g0 = build_g0_table();
    let bound_ids: BTreeSet<&str> = g0.entries().iter().map(|e| e.id).collect();
    let classify_binding = |id: &str, due: Milestone, at: Milestone| -> &'static str {
        if due > at {
            "not yet due"
        } else if bound_ids.contains(format!("ka:{id}@host").as_str()) {
            "bound"
        } else {
            "unbound"
        }
    };
    assert_eq!(
        classify_binding("KA-9999", Milestone::M0, Milestone::M0),
        "unbound"
    );
    assert_eq!(
        classify_binding("KA-9999", Milestone::M1, Milestone::M0),
        "not yet due"
    );
    assert_eq!(
        classify_binding("KA-850", Milestone::M0, Milestone::M0),
        "bound"
    );
}

#[test]
fn block_and_tags() {
    let root = active_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("allocations.toml must validate");

    let n40_blocks: Vec<_> = ledger
        .blocks
        .iter()
        .filter(|b| b.registry == RegistryKind::Ka && b.owner == "N40-KA")
        .collect();
    assert_eq!(n40_blocks.len(), 1, "expected exactly one N40-KA block");
    let blk = n40_blocks[0];
    assert_eq!(blk.first, Some(N40_KA_FIRST));
    assert_eq!(blk.last, Some(N40_KA_LAST));
    assert_eq!(blk.count, N40_KA_COUNT as u64);
    assert_eq!(blk.section, "§40, §42.4, §43");

    let expected_tags: Vec<String> = (1..=N40_KA_COUNT).map(|i| format!("R-{i:02}")).collect();
    assert_eq!(blk.tags, expected_tags);

    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let pending = pending_ka_ranges(ka.all());
    validate_ka_rows(&ledger, ka.all(), KNOWN_ANSWERS_PATH, true, Some(&pending))
        .expect("KA rows must validate against allocations.toml");

    let rows = n40_rows(&ka);
    for (idx, row) in rows.iter().enumerate() {
        let exp_id = format!("KA-{}", N40_KA_FIRST + idx as u64);
        assert_eq!(row.id, exp_id);
        assert_eq!(row.slug, expected_tags[idx]);
        // Zero provisional tags in any non-slug field of any N40-KA row.
        for tag in &expected_tags {
            assert!(
                !frob_conformance::alloc::contains_token(&row.case, tag),
                "{}.case leaks provisional tag `{tag}`",
                row.id
            );
            assert!(
                !frob_conformance::alloc::contains_token(
                    row.truth.value.as_str().unwrap_or(""),
                    tag
                ),
                "{}.truth leaks provisional tag `{tag}`",
                row.id
            );
            assert!(
                !frob_conformance::alloc::contains_token(&row.control.text, tag),
                "{}.control.text leaks provisional tag `{tag}`",
                row.id
            );
        }
    }

    // Live workspace passes Rule 5 (`provisional-tag-past-due`) at M0 with all 32 tags in `slug`.
    validate_provisional_tags(&root, &ledger, "M0", &[])
        .expect("live workspace must pass Rule 5 with tags only in numbered row slugs");

    // Negative control 1: tag cited in a test function name fails `provisional-tag-past-due`.
    let tmp_fn = scratch_dir("tag-in-test-fn");
    copy_rel(&root, &tmp_fn, ALLOCATIONS_PATH);
    fs::create_dir_all(tmp_fn.join("tests")).expect("mkdir tests");
    let leak_tag = format!("r_{:02}", 1);
    fs::write(
        tmp_fn.join("tests/leaked.rs"),
        format!("#[test]\nfn check_{leak_tag}_leaked() {{}}\n"),
    )
    .expect("write leaked test");
    let fn_errs = validate_provisional_tags(&tmp_fn, &ledger, "M0", &[])
        .expect_err("provisional tag in test name must fail Rule 5");
    assert!(
        fn_errs
            .iter()
            .any(|v| v.reason == HarnessReason::ProvisionalTagPastDue && v.tag == expected_tags[0]),
        "expected provisional-tag-past-due naming {}, got: {fn_errs:?}",
        expected_tags[0]
    );

    // Negative control 2: tag cited in a row's `case` field is caught as `provisional-tag-past-due`.
    let leaked_case = format!("Statuses of a gate part ({})", expected_tags[0]);
    assert!(
        frob_conformance::alloc::contains_token(&leaked_case, &expected_tags[0]),
        "provisional tag in row `case` must be detected"
    );
    // Negative control 3: tag cited in derivation file body fails `provisional-tag-past-due`.
    let tmp_deriv = scratch_dir("tag-in-deriv");
    copy_rel(&root, &tmp_deriv, ALLOCATIONS_PATH);
    fs::create_dir_all(tmp_deriv.join("docs/derivations")).expect("mkdir deriv");
    fs::write(
        tmp_deriv.join("docs/derivations/gate-register.md"),
        format!("# Leaked {}\n", expected_tags[11]),
    )
    .expect("write leaked deriv");
    let deriv_errs = validate_provisional_tags(&tmp_deriv, &ledger, "M0", &[])
        .expect_err("provisional tag in derivation body must fail Rule 5");
    assert!(
        deriv_errs
            .iter()
            .any(|v| v.reason == HarnessReason::ProvisionalTagPastDue && v.tag == expected_tags[11]),
        "expected provisional-tag-past-due for {}, got: {deriv_errs:?}",
        expected_tags[11]
    );
}

// ============================================================================
// Arithmetic and derived-row tests required by N40-KA Test Plan
// ============================================================================

#[test]
fn sum_279() {
    let root = active_root();
    let table_sum: usize = COMPILED_CONVERGENCE_TABLES.iter().map(|t| t.2).sum();
    assert_eq!(table_sum, 279);
    let reg = load_register(&root).expect("load registries/gates.toml");
    let live_conv = compiled_convergence_rows(&reg);
    assert_eq!(live_conv.len(), 279);
    let stated = stated_ka_854_convergence_sum(&root).expect("read KA-854 stated sum");
    assert_eq!(
        stated, 279,
        "KA-854 stated convergence sum {stated} disagrees with 279"
    );
    support::eval_ka_854(&root).expect("eval_ka_854 must pass");
}

#[test]
fn claims_sum_279() {
    let root = active_root();
    let arithmetic_sum: usize = 197 + 34 + 16 + 13 + 10 + 7 + 2;
    assert_eq!(arithmetic_sum, 279);
    let reg = load_register(&root).expect("load registries/gates.toml");
    let conv = compiled_convergence_rows(&reg);
    let mut by_claim: BTreeMap<Claim, usize> = BTreeMap::new();
    for g in conv {
        *by_claim.entry(g.claim.expect("claim set")).or_insert(0) += 1;
    }
    assert_eq!(by_claim.get(&Claim::KnownAnswer).copied().unwrap_or(0), 197);
    assert_eq!(
        by_claim.get(&Claim::DesignComparison).copied().unwrap_or(0),
        34
    );
    assert_eq!(by_claim.get(&Claim::Performance).copied().unwrap_or(0), 16);
    assert_eq!(by_claim.get(&Claim::Fidelity).copied().unwrap_or(0), 13);
    assert_eq!(by_claim.get(&Claim::Parity).copied().unwrap_or(0), 10);
    assert_eq!(by_claim.get(&Claim::Proof).copied().unwrap_or(0), 7);
    assert_eq!(by_claim.get(&Claim::Reality).copied().unwrap_or(0), 2);
}

#[test]
fn kills_sum_112() {
    let compiled = ledger_foundations::SEEDS.len()
        + ledger_body::SEEDS.len()
        + (ledger_mind1::SEEDS.len() + ledger_mind2::SEEDS.len())
        + ledger_record::SEEDS.len();
    assert_eq!(ledger_foundations::SEEDS.len(), 13);
    assert_eq!(ledger_body::SEEDS.len(), 35);
    assert_eq!(ledger_mind1::SEEDS.len() + ledger_mind2::SEEDS.len(), 45);
    assert_eq!(ledger_record::SEEDS.len(), 19);
    assert_eq!(compiled, 112);

    let total_144 = compiled + ledger_tenfold::SEEDS.len() + ledger_late::SEEDS.len();
    assert_eq!(ledger_tenfold::SEEDS.len(), 7);
    assert_eq!(ledger_late::SEEDS.len(), 25);
    assert_eq!(total_144, 144);
}

#[test]
fn load_sums() {
    let root = active_root();
    let reg = load_register(&root).expect("load registries/gates.toml");
    let lt = compute_load_table(&reg);

    assert_eq!(lt.admission, EXPECTED_ADMISSION_LOAD);
    assert_eq!(lt.admission.iter().sum::<usize>(), 41);

    // Per round-4 review note slice F-U40: convergence parts sum to 325 (printed table 315 + 10
    // step-5 later parts: +1 M1, +1 M2, +4 M3, +2 M4, +1 M5, +1 M8).
    assert_eq!(lt.convergence, EXPECTED_CONVERGENCE_LOAD);
    assert_eq!(lt.convergence.iter().sum::<usize>(), 325);
    assert_eq!(
        lt.convergence_printed_table,
        EXPECTED_CONVERGENCE_PRINTED_TABLE
    );
    assert_eq!(lt.convergence_printed_table.iter().sum::<usize>(), 315);

    assert_eq!(lt.kill_plan, EXPECTED_KILL_LOAD);
    assert_eq!(lt.kill_plan.iter().sum::<usize>(), 113);
}

#[test]
fn late_sums() {
    let root = active_root();
    let reg = load_register(&root).expect("load registries/gates.toml");
    let parts = late_parts_by_exit(&reg);
    let kills = late_kills_by_exit(&reg);
    assert_eq!(parts, [8, 12, 23, 21, 16, 3, 4, 0, 3]);
    assert_eq!(parts.iter().sum::<usize>(), 90);
    assert_eq!(kills, [0, 1, 4, 6, 9, 0, 4, 0, 2]);
    assert_eq!(kills.iter().sum::<usize>(), 26);
}

#[test]
fn total_550() {
    let root = active_root();
    let reg = load_register(&root).expect("load registries/gates.toml");
    let lc = late_counts(&reg);
    let plan_conv = lc.convergence_total - NEXAR_CONVERGENCE_IDS.len();
    assert_eq!(lc.admission_total, 37);
    assert_eq!(plan_conv, 355);
    assert_eq!(lc.program_total, 14); // 13 ten-fold + 1 schedule
    assert_eq!(lc.seeded_kill_total, 144);
    assert_eq!(37 + 355 + 13 + 1 + 144, 550);
    assert_eq!(
        lc.admission_total + plan_conv + lc.program_total + lc.seeded_kill_total,
        550
    );
}

#[test]
fn weeks_33_7_10_5() {
    let root = active_root();
    let ms = MilestoneRegistry::load(&root.join(MILESTONES_PATH))
        .expect("load registries/milestones.toml");
    let cp = ms.critical_path();
    assert_eq!(
        cp,
        vec![
            MilestoneId::M0,
            MilestoneId::M1,
            MilestoneId::M2,
            MilestoneId::M3,
            MilestoneId::M4,
            MilestoneId::M7,
        ]
    );
    assert_eq!(ms.estimate_sum(&cp).expect("cp sum"), 33);
    assert_eq!(
        ms.estimate_sum(&[MilestoneId::M0, MilestoneId::M1])
            .expect("M0+M1"),
        7
    );
    assert_eq!(
        ms.schedule_threshold_weeks()
            .expect("schedule threshold")
            .format_decimal(),
        "10.5"
    );
}

#[test]
fn reread_and_introduced() {
    let root = active_root();
    let reg = load_register(&root).expect("load registries/gates.toml");
    let lt = compute_load_table(&reg);
    assert_eq!(lt.kill_exit_reread, [0, 0, 0, 3, 1, 0, 2, 0, 0]);
    assert_eq!(lt.kill_exit_reread.iter().sum::<usize>(), 6);

    // Per round-4 review note slice F-U40: 13 plan-time introduced rows (1 at M3, 3 at M4, 8 at
    // M6, 1 at M8 = 13).
    let mut per_ms = [0usize; 9];
    for &(kid, exp_ms) in PLAN_INTRODUCED_KILLS {
        let g = reg
            .get(kid)
            .unwrap_or_else(|| panic!("introduced kill `{kid}` missing"));
        let dec = g
            .kill
            .decided
            .as_deref()
            .or(g.kill.milestone.as_deref())
            .expect("decided milestone present");
        assert_eq!(dec, exp_ms, "decided mismatch on {kid}");
        let ord = parse_milestone_ord(dec).expect("valid milestone");
        per_ms[ord as usize] += 1;
    }
    assert_eq!(per_ms, [0, 0, 0, 1, 3, 0, 8, 0, 1]);
    assert_eq!(per_ms.iter().sum::<usize>(), 13);

    // Neither re-read entries nor introduced rows alter load_sums, late_sums, 144, or 550.
    assert_eq!(lt.admission.iter().sum::<usize>(), 41);
    assert_eq!(lt.convergence.iter().sum::<usize>(), 325);
    assert_eq!(lt.kill_plan.iter().sum::<usize>(), 113);
    assert_eq!(late_parts_by_exit(&reg).iter().sum::<usize>(), 90);
    assert_eq!(late_kills_by_exit(&reg).iter().sum::<usize>(), 26);
    let lc = late_counts(&reg);
    assert_eq!(lc.seeded_kill_total, 144);
    assert_eq!(
        lc.admission_total
            + (lc.convergence_total - NEXAR_CONVERGENCE_IDS.len())
            + lc.program_total
            + lc.seeded_kill_total,
        550
    );
}

#[test]
fn scope_kinds_eleven() {
    let root = active_root();
    let reg = load_register(&root).expect("load registries/gates.toml");
    assert_eq!(ELEVEN_SCOPE_KINDS.len(), 11);
    assert_eq!(
        &ScopeKind::ALL[..ELEVEN_SCOPE_KINDS.len()],
        ELEVEN_SCOPE_KINDS,
        "ScopeKind::ALL must preserve N40-03 eleven-kind order"
    );
    for &sk in ELEVEN_SCOPE_KINDS {
        let count = reg
            .gates
            .iter()
            .filter(|g| g.is_kill() && g.kill.scope_kind == Some(sk))
            .count();
        assert!(
            count >= 1,
            "scope kind `{}` must name at least one kill row in registries/gates.toml",
            sk.as_str()
        );
    }
    support::eval_ka_881(&root).expect("eval_ka_881 must pass");
}

#[test]
fn printouts_and_coverage_clean() {
    let root = active_root();
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let mut opts = ValidationOptions::for_root(&root);
    opts.controls = Some(&controls);
    let (ka, report) = load_and_validate(&root, &opts).expect("load & validate known_answers");

    check_printouts_match(&root, ka.all(), &report)
        .expect("docs/gauntlet/known_answers*.md must match generated printouts byte-for-byte");

    let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    let pt = load_plan_time_seed(&root).expect("load plan_time_835.toml");
    check_changes_are_dated(&exp, pt.all(), ka.all())
        .expect("coverage_plan_time.toml dated [[change]] must cover KA-850..=KA-881");

    // Verify all 32 N40-KA rows are Eligible and register_bytes parses cleanly.
    let raw = fs::read(root.join(GATES_PATH)).expect("read gates.toml");
    parse_register_bytes(&raw, GATES_PATH).expect("parse gates.toml");
    for spec in REGISTER_KA_BINDINGS {
        let rr = report.row(spec.id).expect("row report");
        assert_eq!(
            rr.eligibility,
            Eligibility::Eligible,
            "{} eligibility",
            spec.id
        );
    }
}

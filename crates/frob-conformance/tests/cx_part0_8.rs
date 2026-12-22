#![deny(unsafe_code)]

//! Counterexample catalogue entries `CX-001` to `CX-015` seeded as negative controls
//! (`N00-CX`, Appendix N.1–N.5, N.35, §0.7, §38.11, `GATE-GAUNT-01`, `INV-GAUNT-02`,
//! `INV-GAUNT-07`, `PO-GAUNT-03`).
//!
//! Operates strictly on the real workspace registries and isolated scratch copies
//! (zero mocks, zero `unsafe`, D0 deterministic arithmetic, never deletes files per
//! `AGENTS.md` Rule 6).
//!
//! Named unit tests (`N00-CX` test plan):
//! - `catalogue_has_cx_001_to_015`
//! - `every_registered_cx_has_a_control`
//! - `cx012_resolves_when_instance_loads`
//! - `cx012_plant_matches_instance`
//! - `cx012_fixture_arithmetic`
//! - `midpoint_arithmetic`
//! - `late_packet_prefix_is_inconsistent`
//! - `pruning_times_speedup_is_20_not_50`
//! - `cx003_cx008_carry_tenfold_03`
//! - `control_without_gate_is_a_finding`

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{ALLOCATIONS_PATH, AllocationLedger, BlockStatus};
use frob_conformance::catalogue;
use frob_conformance::controls::{
    CONTROLS_PATH, ControlReason, check_registry, load_and_validate, serialize_controls_file,
};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_FINDINGS_PATH, SEED_MAP_PATH, SeedFindingKind, SeedFindings, THESIS_FIXTURES,
    extract_pilot_ids, is_cx_obligation, join_tree, seed_tree, serialize_counterexamples_file,
    validate as validate_cx,
};
use frob_conformance::doctrine::DoctrineReason;
use frob_conformance::doctrine::d10::{SpeedFactor, check_factor_work_sets};
use frob_conformance::e2e::json;
use frob_conformance::exit::close_audit::{
    CloseAuditOptions, ReceiptControlOutcome, ReceiptRecord, TestCatalog, audit_export_str,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::harness::{check_gate_lemma_06_weakest_input, issue_tested_leaf};
use frob_conformance::pilots::{
    PilotRegister, RerunStatus, load_register as load_pilots, rerun_status_in,
};
use frob_conformance::reasons::HarnessReason;
use frob_conformance::thesis::calc::{
    CODE_CLAIM_EXCEEDS_CEILING, CODE_COMPOSE_REMOVED_WORK, Lever, MissionTime, RmtOutcome, Speedup,
    check_speed_claim, completion_cap, compose, compute_per_decision, cycle_ratio,
    format_decimal_rounded, general_bound, max_trained_fraction, pruning_cap, q_int, q_ratio,
    residual_ceiling, restricted_mean, restricted_mean_ratio, step_share_ceiling, turn_cap,
};
use frob_core::evidence::{
    ClaimKind, ClaimProduct, ConditionFlag, DetClass, EvidenceClass, FastTier, FlagSet, InputRef,
    QuantifierBinder, QuantifierPrefix, RealityScope, Scope, ScopeDomain, TierMeet,
};
use frob_core::id::hash_blob;
use frob_core::refusal::RefusalCode;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, ControlState, Controls, Counterexample, Counterexamples,
    KNOWN_ANSWERS_PATH, PlanCase,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const IDMAP_PATH: &str = "planning/fable/beads/integration/load_state/main/idmap.json";
const CX012_PLANT_ID: &str = "N22c-27:list_untimely_assumption_as_monitored";
const CX012_INTERSAMPLE_PLANT_ID: &str = "N22c-27:drop_intersample_term";

const PART0_8_IDS: [&str; 15] = [
    "CX-001", "CX-002", "CX-003", "CX-004", "CX-005", "CX-006", "CX-007", "CX-008", "CX-009",
    "CX-010", "CX-011", "CX-012", "CX-013", "CX-014", "CX-015",
];

fn expected_fact_rerun(row: &Counterexample, pilots: &PilotRegister, root: &Path) -> bool {
    let pilot_ids = extract_pilot_ids(&row.label);
    assert!(
        !pilot_ids.is_empty(),
        "FACT row {} must cite at least one PILOT-… identifier in label `{}`",
        row.id,
        row.label
    );
    pilot_ids.iter().all(|pid| {
        rerun_status_in(pilots, pid, Some(root), None).unwrap_or(RerunStatus::NotRun)
            == RerunStatus::Reproduced
    })
}

fn expected_control_state(
    row: &Counterexample,
    pilots: &PilotRegister,
    root: &Path,
) -> ControlState {
    if row.id == "CX-012" {
        if !row.numeric && row.case_supplied_by.trim().is_empty() {
            return ControlState::Obligation;
        }
        return ControlState::Runnable;
    }
    if matches!(row.id.as_str(), "CX-001" | "CX-003" | "CX-013") {
        if expected_fact_rerun(row, pilots, root) {
            return ControlState::Runnable;
        }
        return ControlState::Obligation;
    }
    ControlState::Runnable
}

fn real_workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("locate workspace root")
}

fn active_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_CX_PART0_8_ROOT")
        && !ov.is_empty()
    {
        return PathBuf::from(ov);
    }
    real_workspace_root()
}

fn scratch_dir(tag: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("CARGO_TARGET_TMPDIR"))
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n00-cx")
        .join(format!("{tag}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

#[cfg(not(unix))]
fn copy_dir_all(src: &Path, dst: &Path) {
    if !src.is_dir() {
        return;
    }
    fs::create_dir_all(dst).expect("mkdir dst");
    let mut entries: Vec<PathBuf> = fs::read_dir(src)
        .expect("read_dir src")
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().expect("file_name");
        let target = dst.join(name);
        if p.is_dir() {
            copy_dir_all(&p, &target);
        } else if p.is_file() {
            fs::copy(&p, &target).expect("copy file");
        }
    }
}

fn copy_registry_tree(src: &Path, dst: &Path, include_allocations: bool) {
    let files = [
        "franken-stack.lock",
        "Cargo.toml",
        GATES_PATH,
        "registries/risks.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        "crates/frob-conformance/registry/relations.toml",
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/certifiers.toml",
        "crates/frob-conformance/registry/safety.toml",
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "crates/frob-conformance/registry/carried_v02.toml",
        "crates/frob-conformance/registry/control_history.ndjson",
        "crates/frob-conformance/registry/control_reviews.toml",
    ];
    for rel in files {
        let s = src.join(rel);
        if s.is_file() {
            let d = dst.join(rel);
            if let Some(parent) = d.parent() {
                fs::create_dir_all(parent).expect("mkdir parent");
            }
            fs::copy(&s, &d).expect("copy registry file");
        }
    }
    if include_allocations {
        let s = src.join(ALLOCATIONS_PATH);
        if s.is_file() {
            let d = dst.join(ALLOCATIONS_PATH);
            if let Some(parent) = d.parent() {
                fs::create_dir_all(parent).expect("mkdir parent");
            }
            fs::copy(&s, &d).expect("copy allocations.toml");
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
    #[cfg(not(unix))]
    for dir_rel in ["docs/pilots", "receipts/pilots"] {
        copy_dir_all(&src.join(dir_rel), &dst.join(dir_rel));
    }
}

fn subset_allocations(root: &Path) -> AllocationLedger {
    let mut ledger = AllocationLedger::load(root).expect("load allocations.toml");
    for block in &mut ledger.blocks {
        if matches!(block.status, BlockStatus::Filled | BlockStatus::Closed) {
            block.status = BlockStatus::Reserved;
        }
    }
    ledger
}

fn part0_8_rows(cxs: &Counterexamples) -> Vec<Counterexample> {
    PART0_8_IDS
        .iter()
        .map(|id| {
            cxs.get(id)
                .expect("missing CX-001..CX-015 entry in counterexamples.toml")
                .clone()
        })
        .collect()
}

fn r(num: i64, den: i64) -> frob_conformance::thesis::Q {
    q_ratio(num, den).expect("valid rational")
}

fn q_add(
    a: &frob_conformance::thesis::Q,
    b: &frob_conformance::thesis::Q,
) -> frob_conformance::thesis::Q {
    a.add(b).expect("exact rational add")
}

fn q_sub(
    a: &frob_conformance::thesis::Q,
    b: &frob_conformance::thesis::Q,
) -> frob_conformance::thesis::Q {
    a.sub(b).expect("exact rational sub")
}

fn q_mul(
    a: &frob_conformance::thesis::Q,
    b: &frob_conformance::thesis::Q,
) -> frob_conformance::thesis::Q {
    a.mul(b).expect("exact rational mul")
}

fn q_div(
    a: &frob_conformance::thesis::Q,
    b: &frob_conformance::thesis::Q,
) -> frob_conformance::thesis::Q {
    a.div(b).expect("exact rational div")
}

/// Verify that whenever an entry with slug `reflex-untimely` is present in `cxs`,
/// its plant ID equals `CX-012`'s plant ID; on mismatch returns an error naming both.
fn verify_cx012_instance_plant(cxs: &Counterexamples) -> Result<(), String> {
    let cx012 = cxs
        .get("CX-012")
        .ok_or_else(|| "missing `CX-012` in catalogue".to_owned())?;
    let expected_plant = cx012
        .plant
        .first()
        .map(|p| p.id.as_str())
        .ok_or_else(|| "CX-012 is missing its required plant identifier".to_owned())?;
    if expected_plant != CX012_PLANT_ID {
        return Err(format!(
            "CX-012 plant `{expected_plant}` differs from required `{CX012_PLANT_ID}`"
        ));
    }
    if let Some(inst) = cxs
        .all()
        .iter()
        .find(|row| row.slug.as_deref().map(str::trim) == Some("reflex-untimely"))
    {
        let inst_plants: Vec<&str> = inst.plant.iter().map(|p| p.id.as_str()).collect();
        if inst_plants != vec![expected_plant] {
            return Err(format!(
                "reflex-untimely ({}) plant `{}` does not match CX-012 plant `{expected_plant}`",
                inst.id,
                inst_plants.join(", ")
            ));
        }
    }
    Ok(())
}

/// Check that reused plan-time entries `CX-003` and `CX-008` both carry `GATE-TENFOLD-03`
/// in `rule_ids` (matching `N39-CX::reused_entries_reported`).
fn check_tenfold_03_carried(cxs: &Counterexamples) -> Result<(), String> {
    for id in ["CX-003", "CX-008"] {
        let row = cxs
            .get(id)
            .ok_or_else(|| format!("missing reused entry `{id}`"))?;
        if !row.rule_ids.iter().any(|g| g == "GATE-TENFOLD-03") {
            return Err(format!(
                "gate-missing: reused entry `{id}` must list `GATE-TENFOLD-03` in `rule_ids`"
            ));
        }
    }
    Ok(())
}

fn json_str(s: &str) -> String {
    let mut out = String::new();
    json::write_escaped_string(s, &mut out);
    out
}

fn build_cx002_burst_export() -> String {
    let shared_reason = "pass: cargo test -p frob-conformance standin_ok; receipt deadbeef";
    let mut lines = Vec::with_capacity(87);
    for i in 0..87u32 {
        let sec = i % 12;
        let ts = format!("2026-03-10T12:00:{sec:02}Z");
        let id = format!("BD-ADV-{:03}", i + 1);
        lines.push(format!(
            "{{\"id\":{},\"origin\":\"synthetic\",\"title\":{},\"status\":\"closed\",\"close_reason\":{},\"closed_at\":{},\"closed_by\":\"session:reviewer\",\"implemented_by\":\"session:author\",\"test_plan\":\"standin_ok\",\"labels\":[\"synthetic\"]}}",
            json_str(&id),
            json_str(&format!("[{id}] synthetic adversarial bead")),
            json_str(shared_reason),
            json_str(&ts),
        ));
    }
    lines.join("\n")
}

fn build_cx002_clean_export() -> (String, CloseAuditOptions<'static>) {
    let mut catalog = TestCatalog {
        enforce_existence: true,
        ..TestCatalog::default()
    };
    let mut receipts = Vec::new();
    let mut lines = Vec::new();
    let cases = [
        (
            "BD-CLEAN-01",
            "energy_ledger_residual_passes",
            "cafe0001",
            "NC-0001",
            "2026-03-10T12:05:00Z",
        ),
        (
            "BD-CLEAN-02",
            "contact_impulse_cone_passes",
            "cafe0002",
            "NC-0002",
            "2026-03-10T12:10:00Z",
        ),
        (
            "BD-CLEAN-03",
            "rigid_cayley_map_derivative_passes",
            "cafe0003",
            "NC-0003",
            "2026-03-10T12:15:00Z",
        ),
    ];
    for (id, test_fn, rcpt_id, nc_id, ts) in cases {
        catalog.insert(test_fn, None::<String>);
        receipts.push(ReceiptRecord {
            id: rcpt_id.to_owned(),
            aliases: Vec::new(),
            beads: vec![id.to_owned()],
            commit: Some("aaaa1111".to_owned()),
            verdict: Some("pass".to_owned()),
            recorded_by: Some("session:reviewer".to_owned()),
            implemented_by: Vec::new(),
            controls: vec![ReceiptControlOutcome {
                id: nc_id.to_owned(),
                caught: true,
            }],
        });
        let reason = format!("pass: cargo test -p frob-conformance {test_fn}; receipt {rcpt_id}");
        lines.push(format!(
            "{{\"id\":{},\"origin\":\"synthetic\",\"title\":{},\"status\":\"closed\",\"close_reason\":{},\"closed_at\":{},\"closed_by\":\"session:reviewer\",\"implemented_by\":\"session:author\",\"test_plan\":{},\"labels\":[\"synthetic\"]}}",
            json_str(id),
            json_str(&format!("[{id}] synthetic clean bead")),
            json_str(&reason),
            json_str(ts),
            json_str(test_fn),
        ));
    }
    let opts = CloseAuditOptions {
        test_catalog: Some(catalog),
        in_memory_receipts: receipts,
        ..CloseAuditOptions::default()
    };
    (lines.join("\n"), opts)
}

fn build_cx007_nested_factors() -> Vec<SpeedFactor> {
    vec![
        SpeedFactor {
            name: "pruning".to_owned(),
            work_set: "all-100-candidates".to_owned(),
            subset_of: None,
            prunes_work: true,
            pruned_to: Some("10-survivors".to_owned()),
            ratio: q_int(10),
        },
        SpeedFactor {
            name: "gpu-full-set".to_owned(),
            work_set: "all-100-candidates".to_owned(),
            subset_of: None,
            prunes_work: false,
            pruned_to: None,
            ratio: q_int(5),
        },
    ]
}

fn build_cx007_disjoint_factors() -> Vec<SpeedFactor> {
    vec![
        SpeedFactor {
            name: "pruning".to_owned(),
            work_set: "candidate-filter-stage".to_owned(),
            subset_of: None,
            prunes_work: true,
            pruned_to: Some("survivor-queue".to_owned()),
            ratio: q_int(10),
        },
        SpeedFactor {
            name: "survivor-eval".to_owned(),
            work_set: "survivor-eval-stage".to_owned(),
            subset_of: None,
            prunes_work: false,
            pruned_to: None,
            ratio: q_int(2),
        },
    ]
}

// ============================================================================
// 1. Named Unit Tests from N00-CX Test Plan
// ============================================================================

#[test]
fn catalogue_has_cx_001_to_015() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load live counterexamples.toml");
    let ledger = AllocationLedger::load(&ws).expect("load live allocations.toml");
    let mut opts = CxValidationOptions::for_root(&ws);
    opts.allocations = Some(&ledger);
    let report = validate_cx(&cxs, &opts).expect("live counterexamples.toml validates cleanly");

    // All 4 Part 0–8 chapters are present and non-pending with exact plan-time counts (2+7+4+2 = 15).
    for (name, expected) in [
        ("Document control", 2usize),
        ("Ten-fold thesis", 7usize),
        ("Bets", 4usize),
        ("Seven claims", 2usize),
    ] {
        let ch = report
            .chapters
            .iter()
            .find(|c| c.chapter == name)
            .unwrap_or_else(|| panic!("missing chapter `{name}`"));
        assert!(!ch.pending, "chapter `{name}` must no longer be pending");
        assert_eq!(ch.present, expected, "chapter `{name}` count");
        assert_eq!(ch.bead, "N00-CX");
    }
    assert!(
        !report.pending_beads.iter().any(|b| b == "N00-CX"),
        "N00-CX must not remain pending"
    );

    // Every entry CX-001..CX-015 exists in order with plan_case = "numbers" and valid planting beads.
    let idmap = fs::read_to_string(ws.join(IDMAP_PATH)).expect("read idmap.json");
    let pilots = load_pilots(&ws).expect("load live pilots.toml");
    let rows = part0_8_rows(&cxs);
    assert_eq!(rows.len(), 15);
    for (idx, row) in rows.iter().enumerate() {
        assert_eq!(row.id, PART0_8_IDS[idx]);
        assert_eq!(row.plan_case, PlanCase::Numbers, "{} plan_case", row.id);
        assert!(row.same_as.is_empty(), "{} same_as", row.id);
        assert!(
            !row.plant.is_empty(),
            "{} must declare at least one plant",
            row.id
        );
        for p in &row.plant {
            let (bead, suffix) =
                p.id.split_once(':')
                    .unwrap_or_else(|| panic!("{} plant `{}` missing `:`", row.id, p.id));
            assert!(!suffix.is_empty(), "{} plant suffix empty", row.id);
            let key = format!("\"{bead}\":");
            assert!(
                idmap.lines().any(|line| line.trim().starts_with(&key)),
                "{} planting bead `{bead}` missing from {IDMAP_PATH}",
                row.id
            );
        }
        if row.id == "CX-012" {
            assert!(!row.numeric, "CX-012 must have numeric = false");
            assert!(row.case_supplied_by.is_empty());
        } else {
            assert!(row.numeric, "{} must have numeric = true", row.id);
        }
        if matches!(row.id.as_str(), "CX-001" | "CX-003" | "CX-013") {
            assert!(row.label.starts_with("FACT "), "{} must be FACT", row.id);
            let exp_rerun = expected_fact_rerun(row, &pilots, &ws);
            assert_eq!(
                row.rerun,
                Some(exp_rerun),
                "{} rerun must agree with pilots.toml (expected {exp_rerun})",
                row.id
            );
            assert_eq!(
                !row.rerun_receipt.trim().is_empty(),
                exp_rerun,
                "{} rerun_receipt presence must match rerun={exp_rerun}",
                row.id
            );
        } else {
            assert_eq!(row.label, "DESIGN", "{} must be DESIGN", row.id);
            assert_eq!(row.rerun, None, "{} DESIGN must not set rerun", row.id);
        }
    }

    // All five thesis fixtures are present by name.
    assert_eq!(THESIS_FIXTURES.len(), 5);
    for &(cx_id, fixture_name) in THESIS_FIXTURES {
        let row = cxs
            .get(cx_id)
            .unwrap_or_else(|| panic!("missing thesis fixture {cx_id}"));
        assert!(
            row.shortcut
                .to_ascii_lowercase()
                .contains(&fixture_name.to_ascii_lowercase()),
            "{cx_id} shortcut `{}` must name `{fixture_name}`",
            row.shortcut
        );
    }

    // Committed docs/registers/COUNTEREXAMPLES.md matches catalogue::print byte-for-byte.
    let raw = fs::read(ws.join(COUNTEREXAMPLES_PATH)).expect("read counterexamples.toml");
    let rendered = catalogue::print(&raw).expect("catalogue::print");
    let committed = fs::read_to_string(ws.join(catalogue::COUNTEREXAMPLES_PRINTOUT_PATH))
        .expect("read docs/registers/COUNTEREXAMPLES.md");
    assert_eq!(
        committed, rendered,
        "docs/registers/COUNTEREXAMPLES.md must match catalogue::print byte-for-byte"
    );

    // Append-only negative checks: reusing or renumbering a catalogue number fails load/validation.
    let allocs = subset_allocations(&ws);
    let sub_opts = CxValidationOptions {
        allocations: Some(&allocs),
        ..CxValidationOptions::for_root(&ws)
    };
    let mut dup_rows = rows.clone();
    dup_rows[1].id = "CX-001".to_owned();
    let dup_raw = serialize_counterexamples_file(&dup_rows);
    let dup_err = Counterexamples::parse_str(&dup_raw, COUNTEREXAMPLES_PATH)
        .expect_err("reused CX-001 id must fail load");
    assert!(
        dup_err.to_string().contains("duplicate id"),
        "expected duplicate id error, got {dup_err}"
    );

    let mut ooo_rows = rows.clone();
    ooo_rows[1].id = "CX-099".to_owned();
    let ooo_raw = serialize_counterexamples_file(&ooo_rows);
    let ooo_err = Counterexamples::parse_str(&ooo_raw, COUNTEREXAMPLES_PATH)
        .expect_err("out-of-order renumbered CX-002 -> CX-099 must fail load");
    assert!(
        ooo_err.to_string().contains("out-of-order"),
        "expected out-of-order error, got {ooo_err}"
    );

    let mut renum_rows = rows;
    let mut moved = renum_rows.remove(1);
    moved.id = "CX-099".to_owned();
    renum_rows.push(moved);
    let renum_raw = serialize_counterexamples_file(&renum_rows);
    let renum_cxs = Counterexamples::parse_str(&renum_raw, COUNTEREXAMPLES_PATH)
        .expect("parse sorted renumbered rows");
    let renum_errs =
        validate_cx(&renum_cxs, &sub_opts).expect_err("renumbered CX-002 -> CX-099 must fail");
    assert!(
        renum_errs
            .iter()
            .any(|e| e.reason == HarnessReason::CxCountMismatch),
        "expected cx-count-mismatch on renumbering, got {renum_errs:?}"
    );
}

#[test]
fn every_registered_cx_has_a_control() {
    let ws = real_workspace_root();
    let tmp = scratch_dir("every_registered_cx");
    copy_registry_tree(&ws, &tmp, true);

    let out1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    assert!(out1.validation.is_ok(), "{:?}", out1.validation.errors);
    let ctrl_bytes_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls");
    let map_bytes_1 = fs::read(tmp.join(SEED_MAP_PATH)).expect("read seeded map");

    // Second seeding pass is a strict byte-for-byte no-op.
    let out2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    assert!(out2.is_noop(), "second seeding pass must be a no-op");
    assert_eq!(
        fs::read(tmp.join(CONTROLS_PATH)).expect("re-read controls"),
        ctrl_bytes_1
    );
    assert_eq!(
        fs::read(tmp.join(SEED_MAP_PATH)).expect("re-read seed_map"),
        map_bytes_1
    );

    // PO-GAUNT-03 join passes with zero errors, and none of CX-001..CX-015 is in seed_findings.toml.
    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join findings: {:?}", join.findings);
    let (findings, _) = SeedFindings::load(&tmp).expect("load seed_findings.toml");
    for id in PART0_8_IDS {
        assert!(
            !findings.findings.iter().any(|f| f.entry == id),
            "{id} must not appear in seed_findings.toml"
        );
    }

    // BD-025 validator accepts the entire seeded controls.toml with zero findings.
    let gates = GateRegistry::load(&tmp).expect("load gates.toml");
    let ctrl_raw = fs::read_to_string(tmp.join(CONTROLS_PATH)).expect("read controls.toml");
    let validated = load_and_validate(&ctrl_raw, CONTROLS_PATH, None, &gates, &ws)
        .unwrap_or_else(|errs| panic!("BD-025 rejected seeded controls: {errs:?}"));

    // Every one of CX-001..CX-015 has at least one seeded control (16 total; CX-007 has 2 plants).
    // Reload counterexamples from the seeded scratch tree so Step 1.5 resolution of CX-012
    // (once N22-CX supplies `reflex-untimely`) matches the seeded control states in `tmp`.
    let (seeded_cxs, _) = Counterexamples::load(&tmp).expect("load seeded counterexamples.toml");
    let pilots = load_pilots(&ws).expect("load live pilots.toml");
    let mut total_part0_8_controls = 0usize;
    let mut cx012_ctrl = None;
    for id in PART0_8_IDS {
        let row = seeded_cxs.get(id).expect("Part 0-8 row present");
        let exp_state = expected_control_state(row, &pilots, &ws);
        assert_eq!(
            is_cx_obligation(row),
            exp_state == ControlState::Obligation,
            "{id} obligation predicate must agree with pilots.toml"
        );
        let matched: Vec<_> = validated.all().iter().filter(|c| c.seed == id).collect();
        let expected_count = if id == "CX-007" { 2 } else { 1 };
        assert_eq!(matched.len(), expected_count, "{id} seeded control count");
        total_part0_8_controls += matched.len();
        for c in &matched {
            assert!(
                !c.gate.is_empty(),
                "{id} ({}) must name at least one gate",
                c.id
            );
            for gid in &c.gate {
                assert!(gates.get(gid).is_some(), "{id} unknown gate `{gid}`");
            }
            assert_eq!(
                c.state, exp_state,
                "{id} ({}) seeded control state must match pilots.toml",
                c.id
            );
        }
        if id == "CX-012" {
            cx012_ctrl = Some(matched[0].clone());
        }
    }
    assert_eq!(total_part0_8_controls, 16);

    // CX-012 in obligation state must make GATE-SHIELD-06 NOT eligible (cannot PASS on an obligation).
    let c012 = cx012_ctrl.expect("CX-012 control present");
    assert_eq!(
        c012.gate,
        vec![
            "GATE-SHIELD-01".to_owned(),
            "GATE-SHIELD-03".to_owned(),
            "GATE-SHIELD-06".to_owned()
        ]
    );
    let mut c012_obl = c012;
    if c012_obl.state == ControlState::Runnable {
        let cx012_seeded = seeded_cxs.get("CX-012").expect("CX-012 seeded row");
        assert!(
            !cx012_seeded.case_supplied_by.trim().is_empty(),
            "CX-012 runnable state requires case_supplied_by filled by reflex-untimely"
        );
        c012_obl.state = ControlState::Obligation;
    }
    let synth_gate = format!(
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-SHIELD-06"
claim = "known-answer"
claim_id = "GATE-SHIELD-06"
section = "22.21"
threshold = "pre-slip aliasing shield check"
milestone = "M4"
tier = ["G1:host"]
controls = ["{}"]

[[gate.part]]
milestone = "M4"
status = "pass"
measured = "attempted pass on obligation"
evidence = []
recorded = {{ date = "2026-12-16", session = "synthetic", implemented_by = "" }}
"#,
        c012_obl.id
    );
    let synth_gates = GateRegistry::parse_str(&synth_gate, GATES_PATH).expect("parse synth gate");
    let synth_ctrls = Controls::parse_str(&serialize_controls_file(&[c012_obl]), CONTROLS_PATH)
        .expect("parse ctrl");
    let reg_report = check_registry(&synth_gates, &synth_ctrls);
    assert!(
        reg_report
            .findings
            .iter()
            .any(|f| f.record == "GATE-SHIELD-06" && f.reason == ControlReason::NoControl),
        "CX-012 obligation must not make GATE-SHIELD-06 eligible to pass: {reg_report:?}"
    );
}

#[test]
fn cx012_resolves_when_instance_loads() {
    let ws = real_workspace_root();
    let (live_cxs, _) = Counterexamples::load(&ws).expect("load live counterexamples");
    let rows = part0_8_rows(&live_cxs);

    let tmp = scratch_dir("cx012_resolves");
    copy_registry_tree(&ws, &tmp, false);
    // Use only CX-001..CX-015 and empty KA/controls/seed_map so synthetic CX-385/CX-386 test
    // seeding transitions cleanly against the real gates.toml and rule_gates.toml.
    let base_cx = serialize_counterexamples_file(&rows);
    fs::write(tmp.join(COUNTEREXAMPLES_PATH), &base_cx).expect("write base cx");
    fs::write(
        tmp.join(KNOWN_ANSWERS_PATH),
        "schema = \"frob.gauntlet.known-answers/1\"\n",
    )
    .expect("write empty ka");
    fs::write(
        tmp.join(CONTROLS_PATH),
        "schema = \"frob.gauntlet.controls/1\"\n",
    )
    .expect("write empty controls");
    fs::write(
        tmp.join(SEED_MAP_PATH),
        "schema = \"frob.gauntlet.seed-map/1\"\n",
    )
    .expect("write empty seed_map");

    // 1. Without reflex-untimely, CX-012's control stays an obligation with empty case_supplied_by.
    let r1 = seed_tree(&tmp, None).expect("seed base CX-001..CX-015");
    let nc_012 = r1
        .seed_map
        .get("CX-012", CX012_PLANT_ID)
        .expect("CX-012 mapped in seed_map")
        .to_owned();
    let c012_r1 = r1
        .controls
        .iter()
        .find(|c| c.id == nc_012)
        .expect("c012 r1");
    assert_eq!(c012_r1.state, ControlState::Obligation);
    assert!(c012_r1.gate.iter().any(|g| g == "GATE-SHIELD-06"));
    assert!(!r1.counterexamples_changed);

    // 2. Append reflex-intersample (`same_as = "CX-012"`, `numeric = true`, OTHER plant):
    //    must get its own control AND must NOT supply CX-012's case.
    let with_intersample = format!(
        "{base_cx}\n[[cx]]\nid = \"CX-385\"\nshortcut = \"drop intersample term in energy shield\"\ncase = \"intersample excursion breaches safety margin by 0.05 m\"\nnumeric = true\nplan_case = \"numbers\"\ncase_supplied_by = \"\"\nrule = \"GATE-SHIELD-06\"\nrule_ids = [\"GATE-SHIELD-06\"]\ndefined_in = \"§22.21\"\nsame_as = \"CX-012\"\nlabel = \"DESIGN\"\ncontrol_kind = \"mutation\"\nplant = \"{CX012_INTERSAMPLE_PLANT_ID}\"\nslug = \"reflex-intersample\"\n"
    );
    fs::write(tmp.join(COUNTEREXAMPLES_PATH), &with_intersample).expect("write with intersample");
    let r2 = seed_tree(&tmp, None).expect("seed with reflex-intersample");
    assert!(!r2.counterexamples_changed);
    let c012_r2 = r2
        .controls
        .iter()
        .find(|c| c.id == nc_012)
        .expect("c012 r2");
    assert_eq!(
        c012_r2.state,
        ControlState::Obligation,
        "reflex-intersample alone must not supply CX-012"
    );
    let nc_inter = r2
        .seed_map
        .get("CX-385", CX012_INTERSAMPLE_PLANT_ID)
        .expect("reflex-intersample has its own control");
    assert_ne!(nc_inter, nc_012);

    // 3. Append reflex-untimely (`same_as = "CX-012"`, `numeric = true`, SAME plant):
    //    seeding fills CX-012's case_supplied_by = "CX-386", makes CX-012 runnable under
    //    the exact same NC identifier with GATE-SHIELD-06 among its gates, and gives
    //    reflex-untimely its own distinct NC control.
    let with_untimely = format!(
        "{with_intersample}\n[[cx]]\nid = \"CX-386\"\nshortcut = \"list untimely friction assumption as monitored\"\ncase = \"cart at 2.0 m/s braking at 5.0 m/s^2 from 0.45 m crosses at 1.162 m/s and stops 0.2296 m beyond under mu = 0.3\"\nnumeric = true\nplan_case = \"numbers\"\ncase_supplied_by = \"\"\nrule = \"GATE-SHIELD-06\"\nrule_ids = [\"GATE-SHIELD-06\"]\ndefined_in = \"§22.21\"\nsame_as = \"CX-012\"\nlabel = \"DESIGN\"\ncontrol_kind = \"mutation\"\nplant = \"{CX012_PLANT_ID}\"\nslug = \"reflex-untimely\"\n"
    );
    fs::write(tmp.join(COUNTEREXAMPLES_PATH), &with_untimely).expect("write with untimely");
    let r3 = seed_tree(&tmp, None).expect("seed with reflex-untimely");
    assert!(
        r3.counterexamples_changed,
        "seeding must fill CX-012 case_supplied_by"
    );

    let (reloaded, _) = Counterexamples::load(&tmp).expect("reload counterexamples");
    let cx012 = reloaded.get("CX-012").expect("CX-012");
    assert_eq!(cx012.case_supplied_by, "CX-386");
    assert!(!cx012.numeric, "CX-012 numeric stays false");

    let c012_r3 = r3
        .controls
        .iter()
        .find(|c| c.id == nc_012)
        .expect("c012 r3");
    assert_eq!(c012_r3.state, ControlState::Runnable);
    assert_eq!(
        c012_r3.gate,
        vec![
            "GATE-SHIELD-01".to_owned(),
            "GATE-SHIELD-03".to_owned(),
            "GATE-SHIELD-06".to_owned()
        ]
    );
    let nc_untimely = r3
        .seed_map
        .get("CX-386", CX012_PLANT_ID)
        .expect("reflex-untimely keeps its own control");
    assert_ne!(nc_untimely, nc_012, "two rules, two controls");

    // 4. Subsequent seeding is a strict no-op.
    let r4 = seed_tree(&tmp, None).expect("re-seed idempotent");
    assert!(r4.is_noop());
}

#[test]
fn cx012_plant_matches_instance() {
    let ws = real_workspace_root();
    let (live_cxs, _) = Counterexamples::load(&ws).expect("load live counterexamples");
    verify_cx012_instance_plant(&live_cxs).expect("live CX-012 plant matches spec");

    let base_cx = serialize_counterexamples_file(&part0_8_rows(&live_cxs));

    // Matching reflex-untimely plant passes.
    let good_toml = format!(
        "{base_cx}\n[[cx]]\nid = \"CX-386\"\nshortcut = \"list untimely assumption as monitored\"\ncase = \"cart crosses at 1.162 m/s and stops 0.2296 m beyond\"\nnumeric = true\nplan_case = \"numbers\"\ncase_supplied_by = \"\"\nrule = \"GATE-SHIELD-06\"\nrule_ids = [\"GATE-SHIELD-06\"]\ndefined_in = \"§22.21\"\nsame_as = \"CX-012\"\nlabel = \"DESIGN\"\ncontrol_kind = \"mutation\"\nplant = \"{CX012_PLANT_ID}\"\nslug = \"reflex-untimely\"\n"
    );
    let good_cxs =
        Counterexamples::parse_str(&good_toml, COUNTEREXAMPLES_PATH).expect("parse good");
    verify_cx012_instance_plant(&good_cxs).expect("matching reflex-untimely plant must pass");

    // Mismatched reflex-untimely plant fails naming BOTH plant identifiers.
    let wrong_plant = "N22c-27:different_plant_name";
    let bad_toml = good_toml.replace(
        &format!("plant = \"{CX012_PLANT_ID}\"\nslug = \"reflex-untimely\""),
        &format!("plant = \"{wrong_plant}\"\nslug = \"reflex-untimely\""),
    );
    assert_ne!(bad_toml, good_toml);
    let bad_cxs = Counterexamples::parse_str(&bad_toml, COUNTEREXAMPLES_PATH).expect("parse bad");
    let err = verify_cx012_instance_plant(&bad_cxs)
        .expect_err("mismatched reflex-untimely plant must fail");
    assert!(
        err.contains(CX012_PLANT_ID) && err.contains(wrong_plant),
        "mismatch error must name both plants, got: {err}"
    );
}

#[test]
fn cx012_fixture_arithmetic() {
    // Exact rational verification of N22c-27 pre-slip aliasing kinematics:
    // v0 = 2.0 m/s, a_cmd = 5.0 m/s^2, s_line = 0.45 m, g = 9.81 m/s^2.
    let v0 = q_int(2);
    let v0_sq = q_mul(&v0, &v0); // 4
    let a_cmd = q_int(5);
    let s_line = r(9, 20); // 0.45 m
    let g = r(981, 100); // 9.81 m/s^2
    let two = q_int(2);

    // High-friction world: mu = 0.8 => mu*g = 7.848 >= a_cmd = 5.0, so braking decel is 5.0 m/s^2.
    let mu_hi = r(4, 5);
    let mu_hi_g = q_mul(&mu_hi, &g); // 1962/250 = 7.848
    assert!(mu_hi_g >= a_cmd);
    let s_stop_hi = q_div(&v0_sq, &q_mul(&two, &a_cmd));
    assert_eq!(s_stop_hi, r(2, 5)); // 0.40 m exactly
    assert!(
        s_stop_hi < s_line,
        "at mu=0.8 cart stops in 0.40 m < 0.45 m"
    );

    // Low-friction world: mu = 0.3 => a_lo = 0.3 * 9.81 = 2943/1000 = 2.943 m/s^2 < 5.0.
    let mu_lo = r(3, 10);
    let a_lo = q_mul(&mu_lo, &g); // 2943/1000
    assert_eq!(a_lo, r(2943, 1000));
    assert!(a_lo < a_cmd);

    // Speed squared at the line s = 0.45 m: v_line^2 = 4 - 2 * 2.943 * 0.45 = 13513/10000.
    let two_a_lo = q_mul(&two, &a_lo);
    let v_line_sq = q_sub(&v0_sq, &q_mul(&two_a_lo, &s_line));
    assert_eq!(v_line_sq, r(13_513, 10_000));

    // Remaining stopping distance beyond the line: v_line^2 / (2 * a_lo) = 13513 / 58860 m.
    let s_beyond = q_div(&v_line_sq, &two_a_lo);
    assert_eq!(s_beyond, r(13_513, 58_860));
    assert_eq!(format_decimal_rounded(&s_beyond, 4), "0.2296");

    // Total low-friction stopping distance = s_line + s_beyond = 4 / 5.886 = 2000/2943 m.
    let s_total_lo = q_div(&v0_sq, &two_a_lo);
    assert_eq!(q_add(&s_line, &s_beyond), s_total_lo);

    // Floating-point square root confirms speed at the line matches printed 1.162 m/s.
    let v_line = (13_513.0_f64 / 10_000.0_f64).sqrt();
    assert!(
        (v_line - 1.162).abs() < 5e-4,
        "expected v_line ~ 1.162 m/s, got {v_line}"
    );
    let s_beyond_f64 = 13_513.0_f64 / 58_860.0_f64;
    assert!(
        (s_beyond_f64 - 0.2296).abs() < 5e-5,
        "expected s_beyond ~ 0.2296 m, got {s_beyond_f64}"
    );
}

#[test]
fn midpoint_arithmetic() {
    // Positive-x foot pair carries F_pos(e, W) = W * (1 + e) / 2 against a 1 N cap.
    let demand = |e: &frob_conformance::thesis::Q, w: &frob_conformance::thesis::Q| {
        q_div(&q_mul(w, &q_add(&q_int(1), e)), &q_int(2))
    };
    let cap = q_int(1);

    let e_a = q_int(0);
    let w_a = r(19, 10); // 1.9 N
    let f_a = demand(&e_a, &w_a);
    assert_eq!(f_a, r(19, 20)); // 0.95 N
    assert!(f_a <= cap);

    let e_b = r(9, 10); // 0.9
    let w_b = q_int(1); // 1.0 N
    let f_b = demand(&e_b, &w_b);
    assert_eq!(f_b, r(19, 20)); // 0.95 N
    assert!(f_b <= cap);

    let e_mid = q_div(&q_add(&e_a, &e_b), &q_int(2)); // 9/20 = 0.45
    let w_mid = q_div(&q_add(&w_a, &w_b), &q_int(2)); // 29/20 = 1.45
    assert_eq!(e_mid, r(9, 20));
    assert_eq!(w_mid, r(29, 20));

    let f_mid = demand(&e_mid, &w_mid);
    assert_eq!(f_mid, r(841, 800));
    assert_eq!(format_decimal_rounded(&f_mid, 5), "1.05125");
    assert!(f_mid > cap, "midpoint demand {f_mid} must exceed 1 N cap");
}

#[test]
fn late_packet_prefix_is_inconsistent() {
    // 3-tick scalar docking: x_{k+1} = x_k + v_k, v_{k+1} = v_k + g * u_k, x_0 = v_0 = 0.
    // Rest at tick 3: v_3 = g*(u1 + u2 + u3) = 0 => u3 = -(u1 + u2).
    // Position at tick 3: x_3 = g*(2*u1 + u2) = 1.
    let dock_terminal = |g: i64, u: [frob_conformance::thesis::Q; 3]| {
        let gq = q_int(g);
        let mut x = q_int(0);
        let mut v = q_int(0);
        for uk in &u {
            x = q_add(&x, &v);
            v = q_add(&v, &q_mul(&gq, uk));
        }
        (x, v)
    };

    // On-time packet (forall g, exists u): both gains dock exactly within |u_k| <= 3/4.
    let (x1, v1) = dock_terminal(1, [r(1, 4), r(1, 2), r(-3, 4)]);
    let (x2, v2) = dock_terminal(2, [r(1, 4), q_int(0), r(-1, 4)]);
    assert_eq!((x1, v1), (q_int(1), q_int(0)));
    assert_eq!((x2, v2), (q_int(1), q_int(0)));

    // Late packet (common prefix (u1, u2) chosen before gain g in {1, 2} arrives):
    // g = 1 demands 2*u1 + u2 = 1; g = 2 demands 2*u1 + u2 = 1/2.
    let req_g1 = q_int(1);
    let req_g2 = r(1, 2);
    let gap = q_sub(&req_g1, &req_g2);
    assert_eq!(gap, r(1, 2));
    assert_ne!(req_g1, req_g2);

    // Exhaustive rational grid check: for any common prefix (u1, u2), at least one gain fails
    // by >= 1/2 in its linear prefix invariant 2*u1 + u2.
    for num1 in -4..=4i64 {
        for num2 in -4..=4i64 {
            let prefix = q_add(&q_mul(&q_int(2), &r(num1, 4)), &r(num2, 4));
            let err1 = q_sub(&prefix, &req_g1).abs();
            let err2 = q_sub(&prefix, &req_g2).abs();
            assert!(
                q_add(&err1, &err2) >= gap,
                "triangle inequality forbids satisfying both g=1 and g=2 simultaneously"
            );
        }
    }

    // Live BD-005 ClaimProduct::combine rejects mismatched quantifier prefixes with FROB-REF-881.
    let scope_easy = Scope {
        design_family: ScopeDomain::Named("docking".into()),
        world_family: ScopeDomain::Named("gains-1-2".into()),
        quantifiers: QuantifierPrefix(vec![
            QuantifierBinder::for_all("world"),
            QuantifierBinder::exists("controller"),
        ]),
        horizon_steps: Some(3),
        validity_region: ScopeDomain::Unrestricted,
    };
    let scope_robust = Scope {
        quantifiers: QuantifierPrefix(vec![
            QuantifierBinder::exists("controller"),
            QuantifierBinder::for_all("world"),
        ]),
        ..scope_easy.clone()
    };
    let leaf_easy = ClaimProduct::estimated(
        ClaimKind::DesignComparison,
        InputRef::new(hash_blob(b"cx015-easy"), "/cx015/easy"),
        scope_easy,
        TierMeet::Static,
        DetClass::D0Exact,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let leaf_robust = ClaimProduct::estimated(
        ClaimKind::DesignComparison,
        InputRef::new(hash_blob(b"cx015-robust"), "/cx015/robust"),
        scope_robust,
        TierMeet::Static,
        DetClass::D0Exact,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let refusal = ClaimProduct::combine(ClaimKind::DesignComparison, &[leaf_easy, leaf_robust])
        .expect_err("reordered quantifiers must be refused");
    assert_eq!(refusal.code, RefusalCode::FrobRef881);
}

#[test]
fn pruning_times_speedup_is_20_not_50() {
    // 100 candidates of 10 s each = 1,000 s baseline.
    // Pruning removes 90 -> 10 survivors; survivors accelerate by 2x -> 10 * (10 / 2) = 50 s.
    let baseline_s = q_mul(&q_int(100), &q_int(10));
    assert_eq!(baseline_s, q_int(1000));
    let survivor_s = q_mul(&q_int(10), &q_div(&q_int(10), &q_int(2)));
    assert_eq!(survivor_s, q_int(50));
    let true_composed = q_div(&baseline_s, &survivor_s);
    let naive_product = q_mul(&q_int(10), &q_int(5));
    assert_eq!(true_composed, q_int(20));
    assert_eq!(naive_product, q_int(50));
    assert_ne!(true_composed, naive_product);

    // General bound figures from CX-007: f=0.97, r=40, h=0.02 -> 4000/297 ~ 13.47;
    // f=0.85, r=inf, h=0 -> 20/3 < 10.
    let gb1 = general_bound(&r(97, 100), &Speedup::Finite(q_int(40)), &r(1, 50))
        .expect("general bound 1");
    assert_eq!(gb1.ceiling, r(4000, 297));
    assert_eq!(format_decimal_rounded(&gb1.ceiling, 1), "13.5");
    let gb2 = general_bound(&r(85, 100), &Speedup::Infinite, &q_int(0)).expect("general bound 2");
    assert_eq!(gb2.ceiling, r(20, 3));
    assert!(gb2.tenfold_unreachable_in_this_stage);

    // Live N00-17 compose() refuses multiplying a speedup measured on already-removed work.
    let bad_compose = compose(&[
        Lever {
            name: "pruning".to_owned(),
            fraction_of_remaining: q_int(1),
            speedup: Speedup::Finite(q_int(10)),
            removes_work: true,
            measured_on_removed_work: false,
        },
        Lever {
            name: "gpu-on-full-set".to_owned(),
            fraction_of_remaining: q_int(1),
            speedup: Speedup::Finite(q_int(5)),
            removes_work: false,
            measured_on_removed_work: true,
        },
    ])
    .expect_err("multiplying speedup measured on removed work must be refused");
    assert_eq!(bad_compose.code, CODE_COMPOSE_REMOVED_WORK);

    // Clean sequential composition on remaining survivors gives exact 20x.
    let good_compose = compose(&[
        Lever {
            name: "pruning".to_owned(),
            fraction_of_remaining: q_int(1),
            speedup: Speedup::Finite(q_int(10)),
            removes_work: true,
            measured_on_removed_work: false,
        },
        Lever {
            name: "gpu-on-survivors".to_owned(),
            fraction_of_remaining: q_int(1),
            speedup: Speedup::Finite(q_int(2)),
            removes_work: false,
            measured_on_removed_work: false,
        },
    ])
    .expect("valid composition");
    assert_eq!(good_compose, q_int(20));

    // Live N10a-02 D-10 check catches nested/overlapping pruned work sets and passes disjoint ones.
    let d10_bad = check_factor_work_sets("CX-007-bad", &build_cx007_nested_factors());
    assert!(
        d10_bad
            .iter()
            .any(|f| f.reason == DoctrineReason::D10NestedFactorWorkSets),
        "expected D10NestedFactorWorkSets, got {d10_bad:?}"
    );
    let d10_good = check_factor_work_sets("CX-007-good", &build_cx007_disjoint_factors());
    assert!(
        d10_good.is_empty(),
        "disjoint factors must pass: {d10_good:?}"
    );
}

#[test]
fn cx003_cx008_carry_tenfold_03() {
    let ws = real_workspace_root();
    let (live_cxs, _) = Counterexamples::load(&ws).expect("load live counterexamples.toml");

    // 1. Live catalogue carries GATE-TENFOLD-03 in rule_ids for both CX-003 and CX-008.
    check_tenfold_03_carried(&live_cxs).expect("CX-003 and CX-008 must carry GATE-TENFOLD-03");

    // 2. After seeding, both CX-003 and CX-008 controls list GATE-TENFOLD-03 in `gate`.
    let tmp = scratch_dir("tenfold_03_carried");
    copy_registry_tree(&ws, &tmp, true);
    let seeded = seed_tree(&tmp, None).expect("seed scratch");
    for id in ["CX-003", "CX-008"] {
        let ctrl = seeded
            .controls
            .iter()
            .find(|c| c.seed == id)
            .unwrap_or_else(|| panic!("missing seeded control for {id}"));
        assert!(
            ctrl.gate.iter().any(|g| g == "GATE-TENFOLD-03"),
            "seeded control {} ({id}) must list GATE-TENFOLD-03, got {:?}",
            ctrl.id,
            ctrl.gate
        );
    }

    // 3. Negative check: stripping GATE-TENFOLD-03 from CX-003 or CX-008 reports gate-missing.
    for strip_id in ["CX-003", "CX-008"] {
        let mut rows = part0_8_rows(&live_cxs);
        let target = rows
            .iter_mut()
            .find(|r| r.id == strip_id)
            .expect("target row");
        target.rule_ids.retain(|g| g != "GATE-TENFOLD-03");
        let mutated_raw = serialize_counterexamples_file(&rows);
        let mutated =
            Counterexamples::parse_str(&mutated_raw, COUNTEREXAMPLES_PATH).expect("parse mutated");
        let err =
            check_tenfold_03_carried(&mutated).expect_err("stripping GATE-TENFOLD-03 must fail");
        assert!(
            err.contains("gate-missing") && err.contains(strip_id),
            "expected gate-missing naming {strip_id}, got: {err}"
        );
    }
}

#[test]
fn control_without_gate_is_a_finding() {
    let ws = real_workspace_root();
    let tmp = scratch_dir("cx007_no_gate");
    copy_registry_tree(&ws, &tmp, true);

    // Strip all resolvable gate / rule_gates identifiers from CX-007 in the scratch copy,
    // leaving only unmapped bead keys `["N00-17", "BD-354"]`.
    let (live_cxs, _) = Counterexamples::load(&tmp).expect("load scratch counterexamples");
    let mut rows = live_cxs.all().to_vec();
    let cx007 = rows
        .iter_mut()
        .find(|r| r.id == "CX-007")
        .expect("CX-007 present");
    cx007.rule_ids = vec!["N00-17".to_owned(), "BD-354".to_owned()];
    fs::write(
        tmp.join(COUNTEREXAMPLES_PATH),
        serialize_counterexamples_file(&rows),
    )
    .expect("write mutated CX-007");

    let out = seed_tree(&tmp, None).expect("seeding records finding instead of silently dropping");

    // 1. CX-007 must NOT be silently attached to any unrelated gate.
    assert!(
        !out.controls.iter().any(|c| c.seed == "CX-007"),
        "CX-007 without a gate must never be silently attached to an unrelated gate"
    );

    // 2. Both plants of CX-007 must be recorded as `rule-without-gate` findings with PO-GAUNT-03 dispositions.
    let cx007_findings: Vec<_> = out
        .findings
        .findings
        .iter()
        .filter(|f| f.entry == "CX-007" && f.reason == SeedFindingKind::RuleWithoutGate)
        .collect();
    assert_eq!(
        cx007_findings.len(),
        2,
        "expected 2 rule-without-gate findings for CX-007's 2 plants, got {:?}",
        out.findings.findings
    );
    for f in &cx007_findings {
        assert_eq!(
            f.dispositions,
            vec!["gate-added".to_owned(), "withdrawn".to_owned()],
            "PO-GAUNT-03 requires gate-added or withdrawn dispositions"
        );
    }

    // 3. Removing the recorded finding causes PO-GAUNT-03 join to fail `unmatched-seed` for CX-007.
    let (disk_findings, _) = SeedFindings::load(&tmp).expect("reload findings");
    assert_eq!(disk_findings, out.findings);
    let mut stripped_findings = disk_findings;
    stripped_findings.findings.retain(|f| f.entry != "CX-007");
    fs::write(
        tmp.join(SEED_FINDINGS_PATH),
        stripped_findings.to_canonical_toml(),
    )
    .expect("write stripped findings");
    let join_rep = join_tree(&tmp, JoinOptions::default()).expect("join without CX-007 finding");
    assert!(
        join_rep
            .findings
            .iter()
            .any(|f| f.reason == HarnessReason::UnmatchedSeed && f.record.starts_with("CX-007:")),
        "dropping CX-007 finding must fail unmatched-seed in PO-GAUNT-03 join: {join_rep:?}"
    );
}

// ============================================================================
// 2. Per-Row Registry Bindings (`std_test_lint`: `cx_001_*` .. `cx_015_*`)
// ============================================================================

#[test]
fn cx_001_shared_work_ceiling_and_pilot_obligation() {
    let ceil = residual_ceiling(&r(8428, 10), &r(5757, 10)).expect("842.8 / 575.7");
    assert_eq!(ceil, r(8428, 5757));
    assert_eq!(format_decimal_rounded(&ceil, 2), "1.46");
    let err = check_speed_claim(&q_int(10), &ceil).expect_err("claim 10 > 1.464 must refuse");
    assert_eq!(err.code, CODE_CLAIM_EXCEEDS_CEILING);
    check_speed_claim(&r(1345, 1000), &ceil).expect("1.345 <= 1.464 allowed");

    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let pilots = load_pilots(&ws).expect("load pilots");
    let row = cxs.get("CX-001").expect("CX-001");
    let exp_rerun = expected_fact_rerun(row, &pilots, &ws);
    assert_eq!(row.rerun, Some(exp_rerun));
    assert_eq!(!row.rerun_receipt.trim().is_empty(), exp_rerun);
    assert!(row.rule_ids.iter().any(|r| r == "GATE-TENFOLD-09"));
    assert!(row.rule_ids.iter().any(|r| r == "FROB-REF-866"));
}

#[test]
fn cx_002_tracker_hygiene_catches_87_closures_in_12s() {
    let bad_export = build_cx002_burst_export();
    let rep_bad = audit_export_str(
        &bad_export,
        "synthetic:cx002-burst",
        &CloseAuditOptions::default(),
    )
    .expect("audit burst");
    assert!(
        !rep_bad.is_ok(),
        "87 shared-reason closures inside 12 s must fail"
    );
    assert_eq!(rep_bad.count(HarnessReason::SharedReason), 87);
    assert_eq!(rep_bad.bursts.len(), 1);

    let (clean_export, clean_opts) = build_cx002_clean_export();
    let rep_clean =
        audit_export_str(&clean_export, "synthetic:cx002-clean", &clean_opts).expect("audit clean");
    assert!(
        rep_clean.is_ok(),
        "clean typed closures must pass: {:?}",
        rep_clean.findings
    );
}

#[test]
fn cx_003_draft_rule_power_and_tenfold_03() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let pilots = load_pilots(&ws).expect("load pilots");
    let row = cxs.get("CX-003").expect("CX-003");
    let exp_rerun = expected_fact_rerun(row, &pilots, &ws);
    assert_eq!(row.rerun, Some(exp_rerun));
    assert_eq!(!row.rerun_receipt.trim().is_empty(), exp_rerun);
    assert!(row.label.contains("PILOT-PT-14"));
    assert!(row.rule_ids.iter().any(|r| r == "BET-13"));
    assert!(row.rule_ids.iter().any(|r| r == "GATE-TENFOLD-03"));
    assert!(
        r(18, 100) < r(80, 100),
        "18% power is far below 80% pre-analysis threshold"
    );
}

#[test]
fn cx_004_step_share_ceiling_refuses_tenfold() {
    let hum = step_share_ceiling(&r(87, 100)).expect("s=0.87");
    assert_eq!(hum, r(100, 13));
    assert_eq!(format_decimal_rounded(&hum, 1), "7.7");
    let err = check_speed_claim(&q_int(10), &hum).expect_err("10x exceeds 7.69x ceiling");
    assert_eq!(err.code, CODE_CLAIM_EXCEEDS_CEILING);
    assert_eq!(
        format_decimal_rounded(&step_share_ceiling(&r(85, 100)).expect("hand"), 1),
        "6.7"
    );
    assert_eq!(
        format_decimal_rounded(&step_share_ceiling(&r(46, 100)).expect("cart"), 1),
        "1.9"
    );
    assert_eq!(
        format_decimal_rounded(&step_share_ceiling(&r(29, 100)).expect("phys"), 1),
        "1.4"
    );
}

#[test]
fn cx_005_single_turn_cycle_ceiling_refuses_tenfold() {
    let cap_60 = turn_cap(&q_int(300), &q_int(60)).expect("300,60");
    let cap_120 = turn_cap(&q_int(300), &q_int(120)).expect("300,120");
    assert_eq!(cap_60, q_int(6));
    assert_eq!(cap_120, r(7, 2));
    assert_eq!(
        check_speed_claim(&q_int(10), &cap_60)
            .expect_err("10x exceeds 6x ceiling")
            .code,
        CODE_CLAIM_EXCEEDS_CEILING
    );
    assert_eq!(
        format_decimal_rounded(&turn_cap(&q_int(410), &q_int(60)).expect("410,60"), 1),
        "7.8"
    );
    assert_eq!(
        format_decimal_rounded(&turn_cap(&q_int(410), &q_int(120)).expect("410,120"), 1),
        "4.4"
    );
    assert_eq!(
        cycle_ratio(&q_int(360), &q_int(120)).expect("360/120"),
        q_int(3)
    );
    assert_eq!(
        cycle_ratio(&q_int(420), &q_int(120)).expect("420/120"),
        r(7, 2)
    );
}

#[test]
fn cx_006_pruning_compute_ceiling_refuses_tenfold_at_5pct() {
    let c_inc = q_int(410);
    let c_cheap = q_int(38);
    let c_train = q_int(410);
    let at_zero = compute_per_decision(&c_inc, &c_cheap, &c_train, &q_int(0)).expect("f=0");
    assert_eq!(at_zero, r(205, 19));
    assert_eq!(format_decimal_rounded(&at_zero, 1), "10.8");
    let at_5pct = compute_per_decision(&c_inc, &c_cheap, &c_train, &r(1, 20)).expect("f=5%");
    assert_eq!(at_5pct, r(820, 117));
    let err = check_speed_claim(&q_int(10), &at_5pct).expect_err("10x at f=5% must refuse");
    assert_eq!(err.code, CODE_CLAIM_EXCEEDS_CEILING);
    assert_eq!(
        max_trained_fraction(&c_inc, &c_cheap, &c_train, &q_int(10)).expect("max f"),
        Some(r(3, 410))
    );
    assert_eq!(
        max_trained_fraction(&c_inc, &q_int(42), &c_train, &q_int(10)).expect("c>41"),
        None
    );
    assert_eq!(pruning_cap(&r(4, 25)).expect("16%"), r(25, 21));
}

#[test]
fn cx_007_multiplied_pruning_and_speedup_caught() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-007").expect("CX-007");
    assert_eq!(row.plant.len(), 2);
    assert_eq!(row.plant[0].kind, Some(ControlKind::Mutation));
    assert_eq!(row.plant[1].kind, Some(ControlKind::PlantedInput));
    assert!(
        row.plant[1]
            .removed_check
            .as_deref()
            .is_some_and(|s| !s.is_empty())
    );
    assert!(
        check_factor_work_sets("CX-007", &build_cx007_nested_factors())
            .iter()
            .any(|f| f.reason == DoctrineReason::D10NestedFactorWorkSets)
    );
}

#[test]
fn cx_008_censored_missions_cap_and_tenfold_03() {
    let cap_12 = completion_cap(&r(3, 25)).expect("q=12%");
    assert_eq!(cap_12, r(25, 3));
    assert_eq!(format_decimal_rounded(&cap_12, 2), "8.33");
    assert_eq!(completion_cap(&r(1, 8)).expect("q=1/8"), q_int(8));

    let h = q_int(8);
    let mut cand = Vec::with_capacity(100);
    for _ in 0..88 {
        cand.push(MissionTime {
            resolved: true,
            time: r(1, 2),
            false_certificate: false,
        });
    }
    for _ in 0..12 {
        cand.push(MissionTime {
            resolved: false,
            time: h.clone(),
            false_certificate: false,
        });
    }
    let rival = vec![
        MissionTime {
            resolved: false,
            time: h.clone(),
            false_certificate: false,
        };
        100
    ];
    let cand_rmt = restricted_mean(&cand, &h).expect("cand rmt");
    let rival_rmt = restricted_mean(&rival, &h).expect("rival rmt");
    assert!(matches!(cand_rmt, RmtOutcome::Valid(_)));
    let true_ratio = restricted_mean_ratio(&rival_rmt, &cand_rmt).expect("rmt ratio");
    assert!(true_ratio <= cap_12);
    let dropped_ratio = h.div(&r(1, 2)).expect("dropped censored ratio"); // 16 > 25/3
    assert!(dropped_ratio > cap_12);
}

#[test]
fn cx_009_sampling_controller_cost_and_refusal() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-009").expect("CX-009");
    assert!(row.rule_ids.iter().any(|r| r == "BET-27"));
    assert!(row.rule_ids.iter().any(|r| r == "FROB-REF-817"));
    assert!(
        row.plant[0]
            .removed_check
            .as_deref()
            .is_some_and(|s| !s.is_empty())
    );

    // 256 * 20 s = 5120 sim-s; policy at 1.3 s vs 4000x sampling controller = 5200 s = 86.7 min.
    let sim_s = q_mul(&q_int(256), &q_int(20));
    assert_eq!(sim_s, q_int(5120));
    let sampling_minutes = q_div(&q_mul(&r(13, 10), &q_int(4000)), &q_int(60));
    assert_eq!(sampling_minutes, r(260, 3)); // 86.67 min
}

#[test]
fn cx_010_midpoint_fixture_entry_and_gate() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-010").expect("CX-010");
    assert_eq!(row.control_kind, ControlKind::PlantedDesign);
    assert!(row.rule_ids.iter().any(|r| r == "BET-20"));
    assert!(row.case.contains("841/800"));
}

#[test]
fn cx_011_coupled_bus_schedule_enumeration() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-011").expect("CX-011");
    assert_eq!(row.control_kind, ControlKind::PlantedDesign);
    assert!(row.rule_ids.iter().any(|r| r == "BET-31"));

    // Two identical unit-current modules (I_1 = 1, I_2 = 1) on a unit-current bus (I_bus = 1).
    let bus_cap = 1u32;
    let demands = [1u32, 1u32];
    // 1-tick schedules: both modules must run in tick 0 -> sum = 2 > 1 -> 0 feasible.
    let one_tick_feasible = usize::from(demands[0] + demands[1] <= bus_cap);
    assert_eq!(one_tick_feasible, 0);

    // 2-tick schedules: assign each module a tick in {0, 1}; each tick sum must be <= 1.
    let mut two_tick_feasible = 0usize;
    for t0 in 0..2usize {
        for t1 in 0..2usize {
            let mut tick_load = [0u32; 2];
            tick_load[t0] += demands[0];
            tick_load[t1] += demands[1];
            if tick_load[0] <= bus_cap && tick_load[1] <= bus_cap {
                two_tick_feasible += 1;
            }
        }
    }
    assert_eq!(two_tick_feasible, 2);
}

#[test]
fn cx_012_preslip_aliasing_obligation() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-012").expect("CX-012");
    assert!(!row.numeric);
    assert_eq!(row.plan_case, PlanCase::Numbers);
    assert!(row.case_supplied_by.is_empty());
    assert_eq!(row.control_kind, ControlKind::PlantedWorld);
    assert_eq!(row.plant.len(), 1);
    assert_eq!(row.plant[0].id, CX012_PLANT_ID);
    assert!(row.rule_ids.iter().any(|r| r == "BET-25"));
    assert!(row.rule_ids.iter().any(|r| r == "GATE-SHIELD-06"));
}

#[test]
fn cx_013_omitted_law_pilot_obligation() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let pilots = load_pilots(&ws).expect("load pilots");
    let row = cxs.get("CX-013").expect("CX-013");
    let exp_rerun = expected_fact_rerun(row, &pilots, &ws);
    assert_eq!(row.rerun, Some(exp_rerun));
    assert_eq!(!row.rerun_receipt.trim().is_empty(), exp_rerun);
    assert!(row.label.contains("PILOT-PT-03"));
    assert_eq!(row.control_kind, ControlKind::PlantedWorld);
    assert!(row.rule_ids.iter().any(|r| r == "BET-28"));
    assert!(row.case.contains("675 of 675") && row.case.contains("0 of 225"));
}

/// Build a real mixed-class input pair for `CX-014` (`Estimated` assumed friction card +
/// `Tested` GPU D2 study issued through the authorized `N34-07` `frob-conformance` harness
/// doorway). On these inputs, weakest-input-wins yields `Estimated` with `weakest() == &friction_ref`,
/// whereas a max-only defect in `ClaimProduct::combine` yields `Tested` with `weakest() == &gpu_ref`.
fn build_cx014_mixed_inputs() -> (InputRef, ClaimProduct, InputRef, ClaimProduct) {
    let friction_ref = InputRef::new(
        hash_blob(b"friction-card-assumed"),
        "/cards/friction/assumed",
    );
    let friction_card = ClaimProduct::estimated(
        ClaimKind::Fidelity,
        friction_ref.clone(),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        RealityScope::NoClaim,
        FlagSet::from_flags([ConditionFlag::ModelConditional]),
    );
    let gpu_ref = InputRef::new(hash_blob(b"gpu-study-d2"), "/studies/paired/gpu-d2");
    let gpu_study = issue_tested_leaf(
        ClaimKind::DesignComparison,
        gpu_ref.clone(),
        Scope::default(),
        TierMeet::fast(FastTier::GpuCuda),
        DetClass::D2PerBackend,
        RealityScope::CalibratedFamily("bench-family".into()),
        FlagSet::from_flags([ConditionFlag::TierSensitive]),
    );
    (friction_ref, friction_card, gpu_ref, gpu_study)
}

#[test]
fn cx_014_claim_product_weakest_input_wins() {
    // Real mixed-class inputs: Estimated assumed friction card + Tested GPU D2 study
    // (issued via the authorized N34-07 harness doorway, observing doorway restrictions).
    let (friction_ref, friction_card, gpu_ref, gpu_study) = build_cx014_mixed_inputs();
    assert_eq!(friction_card.class(), EvidenceClass::Estimated);
    assert_eq!(gpu_study.class(), EvidenceClass::Tested);

    let inputs = [friction_card.clone(), gpu_study.clone()];
    let product = ClaimProduct::combine(ClaimKind::DesignComparison, &inputs)
        .expect("combine mixed Estimated + Tested inputs");
    let permuted = ClaimProduct::combine(
        ClaimKind::DesignComparison,
        &[gpu_study.clone(), friction_card.clone()],
    )
    .expect("combine permuted inputs");

    // Clean weakest-input-wins: Estimated class, weakest() == friction card, NoClaim reality.
    // A max-only defect in ClaimProduct::combine yields Tested with weakest() == gpu_ref and fails.
    assert_eq!(
        product.class(),
        EvidenceClass::Estimated,
        "ClaimProduct::combine must take weakest input class (Estimated), not max (Tested)"
    );
    assert_eq!(
        product.weakest(),
        &friction_ref,
        "weakest() must name the assumed friction card, not {}",
        gpu_ref.field_path
    );
    assert_eq!(product.reality(), &RealityScope::NoClaim);
    assert_eq!(product.determinism(), DetClass::D2PerBackend);
    assert_eq!(product.tier(), &TierMeet::fast(FastTier::GpuCuda));
    assert_eq!(
        product, permuted,
        "ClaimProduct::combine must be D0 permutation-invariant"
    );

    // GATE-LEMMA-06 accepts the clean combined product and rejects a max-class product (`Tested`).
    check_gate_lemma_06_weakest_input(&product, &inputs)
        .expect("GATE-LEMMA-06 must accept weakest-input-wins product");
    let max_defect_err = check_gate_lemma_06_weakest_input(&gpu_study, &inputs)
        .expect_err("GATE-LEMMA-06 must reject max-class Tested product on mixed inputs");
    assert!(
        max_defect_err.contains("GATE-LEMMA-06")
            && max_defect_err.contains("Tested")
            && max_defect_err.contains("Estimated"),
        "expected GATE-LEMMA-06 rejection naming Tested vs Estimated, got: {max_defect_err}"
    );

    let ws = real_workspace_root();
    let core_cargo = fs::read_to_string(ws.join("crates/frob-core/Cargo.toml"))
        .expect("read frob-core Cargo.toml");
    assert!(
        core_cargo.contains("planted = [\"conformance\", \"gauntlet-mutations\"]"),
        "frob-core/Cargo.toml must declare planted under conformance and gauntlet-mutations"
    );
    let catalog = frob_conformance::control_runner::load_crate_planted_catalog(&ws, "frob-core")
        .expect("load frob-core planted catalog");
    assert!(
        catalog.contains("combine-takes-maximum-class"),
        "frob-core/src/planted.rs must list combine-takes-maximum-class"
    );

    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-014").expect("CX-014");
    assert_eq!(row.control_kind, ControlKind::Mutation);
    assert!(row.rule_ids.iter().any(|r| r == "GATE-LEMMA-06"));
}

#[test]
fn cx_015_quantifier_order_fixture_and_refusal() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-015").expect("CX-015");
    assert_eq!(row.control_kind, ControlKind::PlantedInput);
    assert!(row.rule_ids.iter().any(|r| r == "BET-19"));
    assert!(row.rule_ids.iter().any(|r| r == "GATE-LEMMA-03"));
    assert!(row.rule_ids.iter().any(|r| r == "FROB-REF-826"));
    assert!(row.rule_ids.iter().any(|r| r == "FROB-REF-881"));
    assert!(
        row.plant[0]
            .removed_check
            .as_deref()
            .is_some_and(|s| !s.is_empty())
    );
}

// ============================================================================
// 3. Ignored E2E Driver Invoked by `scripts/e2e/cx_part0_8.sh`
// ============================================================================

#[test]
#[ignore = "E2E driver invoked explicitly by scripts/e2e/cx_part0_8.sh"]
#[allow(clippy::print_stdout)]
fn e2e_part0_8_controls() {
    let ws = active_root();
    let plant = env::var("FROB_CX_PART0_8_PLANT").unwrap_or_default();

    let tmp = scratch_dir("e2e_run");
    copy_registry_tree(&ws, &tmp, true);

    if plant == "cx007-no-gate" {
        let (cxs, _) = Counterexamples::load(&tmp).expect("load scratch cxs");
        let mut rows = cxs.all().to_vec();
        let cx007 = rows
            .iter_mut()
            .find(|r| r.id == "CX-007")
            .expect("CX-007 present");
        cx007.rule_ids = vec!["N00-17".to_owned(), "BD-354".to_owned()];
        fs::write(
            tmp.join(COUNTEREXAMPLES_PATH),
            serialize_counterexamples_file(&rows),
        )
        .expect("write planted CX-007");
    }

    let out1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    let out2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    assert!(out2.is_noop(), "second seeding pass must be a strict no-op");
    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join_tree failed: {:?}", join.findings);

    let (findings, _) = SeedFindings::load(&tmp).expect("load seed_findings.toml");
    let part0_8_findings: Vec<_> = findings
        .findings
        .iter()
        .filter(|f| PART0_8_IDS.contains(&f.entry.as_str()))
        .collect();

    if plant == "cx007-no-gate" {
        let cx007_controls = out1.controls.iter().filter(|c| c.seed == "CX-007").count();
        let cx007_rule_without_gate: Vec<_> = findings
            .findings
            .iter()
            .filter(|f| f.entry == "CX-007" && f.reason == SeedFindingKind::RuleWithoutGate)
            .collect();
        let other_part0_8_findings: Vec<_> = part0_8_findings
            .iter()
            .filter(|f| f.entry != "CX-007" || f.reason != SeedFindingKind::RuleWithoutGate)
            .collect();
        let dispositions_ok = cx007_rule_without_gate
            .iter()
            .all(|f| f.dispositions == ["gate-added", "withdrawn"]);
        println!(
            "CX_PLANT_CHECK plant=cx007-no-gate cx007_rule_without_gate={} controls_cx007={} other_findings={}",
            cx007_rule_without_gate.len(),
            cx007_controls,
            other_part0_8_findings.len()
        );
        if cx007_controls == 0
            && cx007_rule_without_gate.len() == 2
            && other_part0_8_findings.is_empty()
            && dispositions_ok
        {
            panic!(
                "cx007-no-gate caught: CX-007 rule-without-gate (2 findings, 0 seeded controls)"
            );
        }
        assert!(
            other_part0_8_findings.is_empty(),
            "cx007-no-gate unexpected non-CX-007 finding(s): {other_part0_8_findings:?}"
        );
        return;
    }

    assert!(
        part0_8_findings.is_empty(),
        "clean Part 0-8 catalogue must have 0 seed findings, got {part0_8_findings:?}"
    );

    let gates = GateRegistry::load(&tmp).expect("load gates.toml");
    let ctrl_raw = fs::read_to_string(tmp.join(CONTROLS_PATH)).expect("read controls.toml");
    let validated = load_and_validate(&ctrl_raw, CONTROLS_PATH, None, &gates, &ws)
        .expect("BD-025 load_and_validate");

    // Map each seeded Part 0-8 control by (seed, target) in deterministic catalogue order.
    let mut by_seed: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    for c in validated.all() {
        if let Some(&sid) = PART0_8_IDS.iter().find(|&&id| id == c.seed) {
            by_seed.entry(sid).or_default().push(c);
        }
    }

    let mut run_count = 0usize;
    let mut caught_count = 0usize;
    let mut not_yet_count = 0usize;
    let mut obligation_count = 0usize;

    for id in PART0_8_IDS {
        let ctrls = by_seed
            .get(id)
            .unwrap_or_else(|| panic!("missing seeded control(s) for {id}"));
        for c in ctrls {
            let primary_gate = c.gate.first().map_or("NONE", String::as_str);
            if c.state == ControlState::Obligation {
                obligation_count += 1;
                let (supplier, owing) = match id {
                    "CX-001" => ("PILOT-PT-08,PILOT-PT-09", "BD-043"),
                    "CX-003" => ("PILOT-PT-14", "N38a-11"),
                    "CX-012" => ("reflex-untimely", "N22-CX/N22c-27"),
                    "CX-013" => ("PILOT-PT-03", "BD-043"),
                    _ => ("unknown", "unknown"),
                };
                println!(
                    "CX_OBLIGATION seed={id} control={} gate={primary_gate} supplier={supplier} owing={owing}",
                    c.id
                );
                continue;
            }

            // Execute built M0 mechanisms (clean vs planted); honestly log `not yet` for later milestones.
            match (id, c.target.as_str()) {
                ("CX-002", _) => {
                    run_count += 1;
                    let (clean_exp, clean_opts) = build_cx002_clean_export();
                    let clean_rep =
                        audit_export_str(&clean_exp, "clean", &clean_opts).expect("clean");
                    let bad_rep = audit_export_str(
                        &build_cx002_burst_export(),
                        "planted",
                        &CloseAuditOptions::default(),
                    )
                    .expect("planted");
                    let caught = clean_rep.is_ok()
                        && !bad_rep.is_ok()
                        && bad_rep.count(HarnessReason::SharedReason) == 87;
                    if caught {
                        caught_count += 1;
                    }
                    println!(
                        "CX_CONTROL seed={id} control={} kind=a-a gate={primary_gate} mechanism=N38b-03/N00-08 caught={caught} diff=shared_reason:87_vs_0",
                        c.id
                    );
                }
                ("CX-004", _) => {
                    run_count += 1;
                    let ceil = step_share_ceiling(&r(87, 100)).expect("s=0.87");
                    let clean_ok = check_speed_claim(&q_int(7), &ceil).is_ok();
                    let planted_err = check_speed_claim(&q_int(10), &ceil).is_err();
                    let caught = clean_ok && planted_err;
                    if caught {
                        caught_count += 1;
                    }
                    println!(
                        "CX_CONTROL seed={id} control={} kind=planted-input gate={primary_gate} mechanism=N00-17/N00-09 caught={caught} diff=claim:10_vs_ceiling:100/13",
                        c.id
                    );
                }
                ("CX-005", _) => {
                    run_count += 1;
                    let ceil = turn_cap(&q_int(300), &q_int(60)).expect("300,60");
                    let clean_ok = check_speed_claim(&q_int(6), &ceil).is_ok();
                    let planted_err = check_speed_claim(&q_int(10), &ceil).is_err();
                    let caught = clean_ok && planted_err;
                    if caught {
                        caught_count += 1;
                    }
                    println!(
                        "CX_CONTROL seed={id} control={} kind=planted-input gate={primary_gate} mechanism=N00-17/N00-20 caught={caught} diff=claim:10_vs_ceiling:6",
                        c.id
                    );
                }
                ("CX-006", _) => {
                    run_count += 1;
                    let c_clean =
                        compute_per_decision(&q_int(410), &q_int(38), &q_int(410), &q_int(0))
                            .expect("f=0");
                    let c_5pct =
                        compute_per_decision(&q_int(410), &q_int(38), &q_int(410), &r(1, 20))
                            .expect("f=5%");
                    let clean_ok = check_speed_claim(&q_int(10), &c_clean).is_ok();
                    let planted_err = check_speed_claim(&q_int(10), &c_5pct).is_err();
                    let caught = clean_ok && planted_err;
                    if caught {
                        caught_count += 1;
                    }
                    println!(
                        "CX_CONTROL seed={id} control={} kind=planted-input gate={primary_gate} mechanism=N00-17/BET-05 caught={caught} diff=claim:10_vs_ceiling:820/117",
                        c.id
                    );
                }
                ("CX-007", target) if target.contains("multiply-pruning-by-speedup") => {
                    run_count += 1;
                    let clean_ok = compose(&[
                        Lever {
                            name: "prune".to_owned(),
                            fraction_of_remaining: q_int(1),
                            speedup: Speedup::Finite(q_int(10)),
                            removes_work: true,
                            measured_on_removed_work: false,
                        },
                        Lever {
                            name: "gpu".to_owned(),
                            fraction_of_remaining: q_int(1),
                            speedup: Speedup::Finite(q_int(2)),
                            removes_work: false,
                            measured_on_removed_work: false,
                        },
                    ])
                    .is_ok_and(|res| res == q_int(20));
                    let planted_err = compose(&[
                        Lever {
                            name: "prune".to_owned(),
                            fraction_of_remaining: q_int(1),
                            speedup: Speedup::Finite(q_int(10)),
                            removes_work: true,
                            measured_on_removed_work: false,
                        },
                        Lever {
                            name: "gpu".to_owned(),
                            fraction_of_remaining: q_int(1),
                            speedup: Speedup::Finite(q_int(5)),
                            removes_work: false,
                            measured_on_removed_work: true,
                        },
                    ])
                    .is_err();
                    let caught = clean_ok && planted_err;
                    if caught {
                        caught_count += 1;
                    }
                    println!(
                        "CX_CONTROL seed={id} control={} kind=mutation gate={primary_gate} mechanism=N00-17 caught={caught} diff=planted:50_vs_clean:20",
                        c.id
                    );
                }
                ("CX-007", _) => {
                    run_count += 1;
                    let clean_ok =
                        check_factor_work_sets("clean", &build_cx007_disjoint_factors()).is_empty();
                    let planted_err =
                        check_factor_work_sets("planted", &build_cx007_nested_factors())
                            .iter()
                            .any(|f| f.reason == DoctrineReason::D10NestedFactorWorkSets);
                    let caught = clean_ok && planted_err;
                    if caught {
                        caught_count += 1;
                    }
                    println!(
                        "CX_CONTROL seed={id} control={} kind=planted-input gate={primary_gate} mechanism=N10a-02/BD-354 caught={caught} diff=claim:50_nested_vs_clean:20",
                        c.id
                    );
                }
                ("CX-014", _) => {
                    run_count += 1;
                    let (friction_ref, friction_card, _gpu_ref, gpu_study) =
                        build_cx014_mixed_inputs();
                    let inputs = [friction_card.clone(), gpu_study.clone()];
                    let combined = ClaimProduct::combine(ClaimKind::DesignComparison, &inputs);
                    let clean_ok = combined.as_ref().is_ok_and(|p| {
                        p.class() == EvidenceClass::Estimated
                            && p.weakest() == &friction_ref
                            && p.reality() == &RealityScope::NoClaim
                            && check_gate_lemma_06_weakest_input(p, &inputs).is_ok()
                    });
                    let max_defect_rejected =
                        check_gate_lemma_06_weakest_input(&gpu_study, &inputs).is_err();
                    let caught = clean_ok && max_defect_rejected;
                    if caught {
                        caught_count += 1;
                    }
                    println!(
                        "CX_CONTROL seed={id} control={} kind=mutation gate={primary_gate} mechanism=BD-005 caught={caught} diff=planted:Tested_vs_clean:Estimated",
                        c.id
                    );
                }
                _ => {
                    not_yet_count += 1;
                    let (mech, ms) = match id {
                        "CX-001" => ("BD-354/N00-17", "M0"),
                        "CX-003" => ("N38a-11", "M3"),
                        "CX-008" => ("N00-19", "M3"),
                        "CX-009" => ("BET-27", "M4"),
                        "CX-010" => ("BET-20", "M3"),
                        "CX-011" => ("BET-31", "M3"),
                        "CX-012" => ("N22c-27/BET-25", "M4"),
                        "CX-013" => ("BET-28", "M5"),
                        "CX-015" => ("N00-27/BET-19", "M1"),
                        _ => ("unknown", "M1"),
                    };
                    println!(
                        "CX_NOT_YET seed={id} control={} gate={primary_gate} mechanism={mech} milestone={ms}",
                        c.id
                    );
                }
            }
        }
    }

    // Exercise N00-CX's own negative control (PO-GAUNT-03): CX-007 without a gate MUST be a finding.
    let self_tmp = scratch_dir("e2e_self_control");
    copy_registry_tree(&ws, &self_tmp, true);
    let (self_cxs, _) = Counterexamples::load(&self_tmp).expect("load self cxs");
    let mut self_rows = self_cxs.all().to_vec();
    let self_cx007 = self_rows
        .iter_mut()
        .find(|r| r.id == "CX-007")
        .expect("CX-007");
    self_cx007.rule_ids = vec!["N00-17".to_owned(), "BD-354".to_owned()];
    fs::write(
        self_tmp.join(COUNTEREXAMPLES_PATH),
        serialize_counterexamples_file(&self_rows),
    )
    .expect("write self plant");
    let self_out = seed_tree(&self_tmp, None).expect("seed self plant");
    let self_findings = self_out
        .findings
        .findings
        .iter()
        .filter(|f| f.entry == "CX-007" && f.reason == SeedFindingKind::RuleWithoutGate)
        .count();
    let self_caught = self_findings == 2 && !self_out.controls.iter().any(|c| c.seed == "CX-007");
    println!(
        "CX_SELF_CONTROL name=cx007-no-gate gate=GATE-GAUNT-01 caught={self_caught} findings={self_findings}"
    );
    assert!(
        self_caught,
        "N00-CX self control cx007-no-gate must be caught"
    );
    let (seeded_cxs, _) = Counterexamples::load(&tmp).expect("load seeded cxs for counts");
    let pilots = load_pilots(&ws).expect("load live pilots for counts");
    let expected_obligations = part0_8_rows(&seeded_cxs)
        .iter()
        .filter(|row| expected_control_state(row, &pilots, &ws) == ControlState::Obligation)
        .count();
    assert_eq!(run_count, 7);
    assert_eq!(caught_count, 7);
    assert_eq!(obligation_count, expected_obligations);
    assert_eq!(not_yet_count, 16 - run_count - obligation_count);
    assert_eq!(run_count + not_yet_count + obligation_count, 16);
    println!(
        "CX_SUMMARY entries=15 controls=16 run={run_count} caught={caught_count} not_yet={not_yet_count} obligations={obligation_count} findings=0"
    );
}

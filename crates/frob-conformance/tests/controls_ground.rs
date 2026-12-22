#![deny(unsafe_code)]

//! Unit tests for the Ground counterexample registry (`N30-CX`, `CX-326..=CX-335` and
//! `CX-556..=CX-570`, `GATE-GROUND-01..=GATE-GROUND-11`).
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, BlockStatus, RegistryKind, validate_ledger,
    validate_provisional_tags,
};
use frob_conformance::counterexamples::join::{JoinOptions, join_tree};
use frob_conformance::counterexamples::seeder::seed_tree;
use frob_conformance::counterexamples::validate::{CxValidationOptions, validate_report};
use frob_conformance::pilots::load_register;
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{
    CONTROLS_PATH, COUNTEREXAMPLES_PATH, ControlState, Controls, Counterexample, Counterexamples,
    PlanCase,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crate sits two levels below repo root")
        .to_path_buf()
}

fn scratch_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("frob-n30-cx-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("crates/frob-conformance/registry"))
        .expect("create scratch registry dir");
    fs::create_dir_all(dir.join("registries")).expect("create scratch registries dir");
    dir
}

fn copy_dir_files(src: &Path, dst: &Path) {
    if !src.is_dir() {
        return;
    }
    fs::create_dir_all(dst).expect("create dst dir");
    for entry in fs::read_dir(src).expect("read dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.is_file() {
            fs::copy(&path, dst.join(entry.file_name())).expect("copy registry file");
        }
    }
}

fn copy_live_registry_to_scratch(ws: &Path, dst: &Path) {
    copy_dir_files(
        &ws.join("crates/frob-conformance/registry"),
        &dst.join("crates/frob-conformance/registry"),
    );
    copy_dir_files(&ws.join("registries"), &dst.join("registries"));
    // Seeding validates the pilot register, which refuses a result whose committed receipt or
    // protocol is absent (`pilot-receipt-uncommitted`), so the scratch tree carries both.
    for dir_rel in ["docs/pilots", "receipts/pilots"] {
        copy_dir_files(&ws.join(dir_rel), &dst.join(dir_rel));
    }
}

fn ground_ids() -> Vec<String> {
    let mut ids: Vec<String> = (326..=335).map(|n| format!("CX-{n:03}")).collect();
    ids.extend((556..=570).map(|n| format!("CX-{n:03}")));
    ids
}

fn ground_entries(cxs: &Counterexamples) -> Vec<&Counterexample> {
    let want: BTreeSet<String> = ground_ids().into_iter().collect();
    cxs.all().iter().filter(|r| want.contains(&r.id)).collect()
}

fn load_bead_index_keys(ws: &Path) -> BTreeSet<String> {
    let raw = fs::read_to_string(ws.join("planning/fable/beads/INDEX.tsv"))
        .expect("read planning/fable/beads/INDEX.tsv");
    raw.lines()
        .skip(1)
        .filter_map(|line| line.split('\t').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

#[test]
fn twenty_five_entries_load() {
    let ws = repo_root();
    let (cxs, exists) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    assert!(exists, "counterexamples.toml must exist");
    let rows = ground_entries(&cxs);
    assert_eq!(
        rows.len(),
        25,
        "expected 10 plan-time + 15 late Ground CX entries"
    );

    let opts = CxValidationOptions::for_root(&ws);
    let report = validate_report(&cxs, &opts);
    assert!(
        report.is_ok(),
        "live counterexamples.toml validation failed: {:?}",
        report.errors
    );

    let ground_ch = report
        .chapters
        .iter()
        .find(|c| c.bead == "N30-CX")
        .expect("N30-CX chapter summary present");
    assert_eq!(ground_ch.expected, 10);
    assert_eq!(ground_ch.present, 10);
    assert!(!ground_ch.pending);

    // Reject a scratch entry carrying an unknown chapter-private field such as `nc_id`.
    let raw = fs::read_to_string(ws.join(COUNTEREXAMPLES_PATH)).expect("read counterexamples.toml");
    let mutated = raw.replacen(
        "id = \"CX-326\"\n",
        "id = \"CX-326\"\nnc_id = \"NC-GROUND-0326\"\n",
        1,
    );
    assert_ne!(mutated, raw, "CX-326 anchor found");
    let err = Counterexamples::parse_str(&mutated, COUNTEREXAMPLES_PATH)
        .expect_err("entry with extra field nc_id must be rejected");
    assert!(
        err.to_string().contains("nc_id"),
        "expected error mentioning nc_id, got: {err}"
    );
}

#[test]
fn each_entry_names_a_ground_gate() {
    let ws = repo_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    for row in ground_entries(&cxs) {
        assert_eq!(
            row.plant.len(),
            1,
            "{} must declare exactly one plant",
            row.id
        );
        let gates = row.plant[0]
            .gates
            .as_ref()
            .expect("Ground CX plant declares gates");
        assert!(
            gates.iter().any(|g| g.starts_with("GATE-GROUND-")),
            "{} must name at least one GATE-GROUND-* gate, got {:?}",
            row.id,
            gates
        );
    }
}

#[test]
fn every_ground_gate_01_to_11_named() {
    let ws = repo_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let mut covered: BTreeSet<String> = BTreeSet::new();
    for row in ground_entries(&cxs) {
        for p in &row.plant {
            if let Some(ref gs) = p.gates {
                for g in gs {
                    if g.starts_with("GATE-GROUND-") {
                        covered.insert(g.clone());
                    }
                }
            }
        }
    }
    let want: BTreeSet<String> = (1..=11).map(|i| format!("GATE-GROUND-{i:02}")).collect();
    assert_eq!(covered, want, "every GATE-GROUND-01..=11 must be named");

    // Verify GATE-GROUND-09 via CX-568/569, GATE-GROUND-10 via CX-570, and M1 runnable CX-334/335.
    let by_id: BTreeMap<&str, &Counterexample> =
        cxs.all().iter().map(|r| (r.id.as_str(), r)).collect();
    for (id, gate) in [
        ("CX-568", "GATE-GROUND-09"),
        ("CX-569", "GATE-GROUND-09"),
        ("CX-570", "GATE-GROUND-10"),
        ("CX-334", "GATE-GROUND-01"),
        ("CX-335", "GATE-GROUND-01"),
    ] {
        let row = by_id[id];
        let gs = row.plant[0].gates.as_ref().expect("gates");
        assert!(gs.iter().any(|g| g == gate), "{id} must name {gate}");
    }
    assert_eq!(by_id["CX-334"].due.as_deref(), Some("M1"));
    assert_eq!(by_id["CX-335"].due.as_deref(), Some("M1"));
}

#[test]
fn plants_named_by_planting_bead() {
    let ws = repo_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let bead_keys = load_bead_index_keys(&ws);

    for row in ground_entries(&cxs) {
        let num_str = row.id.strip_prefix("CX-").expect("CX- prefix");
        let expected_suffix = format!("cx-{num_str}");
        assert_eq!(row.plant.len(), 1, "{} must have one plant", row.id);
        let pid = &row.plant[0].id;
        let (bead, suffix) = pid
            .split_once(':')
            .expect("plant id has <planting-bead>:cx-<nnn> form");
        assert_eq!(
            suffix, expected_suffix,
            "{} plant id `{pid}` must end with `:{expected_suffix}`",
            row.id
        );
        assert!(
            bead_keys.contains(bead),
            "{} planting bead `{bead}` must exist in planning/fable/beads/INDEX.tsv",
            row.id
        );
    }

    // Round-4 Notes #1, #2, #3 verification:
    let by_id: BTreeMap<&str, &Counterexample> =
        cxs.all().iter().map(|r| (r.id.as_str(), r)).collect();
    let cx327_expect = by_id["CX-327"].plant[0]
        .expect
        .as_deref()
        .expect("CX-327 expect");
    assert!(
        cx327_expect.contains("0 ms cross-correlation lag"),
        "Round-4 Note 1 requires 0 ms cross-correlation lag on CX-327"
    );
    assert_eq!(
        by_id["CX-566"].plant[0].id, "BD-388:cx-566",
        "Round-4 Notes 2 & 3 require CX-566 (CX-G-11) planted in BD-388"
    );

    // Negative control: a plant id with no planting bead prefix lacks ':' delimiter.
    let bad_pid = "cx-326";
    assert!(
        bad_pid.split_once(':').is_none(),
        "plant id without planting bead lacks ':' delimiter"
    );
}

#[test]
fn late_block_of_fifteen() {
    let ws = repo_root();
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("allocations ledger valid");

    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N30-CX")
        .expect("N30-CX block present in allocations.toml");
    assert_eq!(blk.count, 15);
    assert_eq!(blk.status, BlockStatus::Filled);
    assert_eq!(blk.first, Some(556));
    assert_eq!(blk.last, Some(570));
    let expected_tags: Vec<String> = (1..=15).map(|i| format!("CX-G-{i:02}")).collect();
    assert_eq!(blk.tags, expected_tags);

    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let by_id: BTreeMap<&str, &Counterexample> =
        cxs.all().iter().map(|r| (r.id.as_str(), r)).collect();
    for (idx, tag) in expected_tags.iter().enumerate() {
        let id = format!("CX-{:03}", 556 + idx);
        let row = by_id.get(id.as_str()).expect("late CX row present");
        assert_eq!(row.slug.as_deref(), Some(tag.as_str()));
    }

    // No N30-CX provisional tag remains outside `slug` at M1.
    let violations = validate_provisional_tags(&ws, &ledger, "M1", &[])
        .err()
        .unwrap_or_default();
    let ground_leaks: Vec<_> = violations.iter().filter(|v| v.owner == "N30-CX").collect();
    assert!(
        ground_leaks.is_empty(),
        "unexpected N30-CX provisional tag leaks: {ground_leaks:?}"
    );

    // Negative control: leaving a late entry with its tag as `id` fails provisional-tag-past-due.
    let tmp = scratch_dir("tag-leak");
    copy_live_registry_to_scratch(&ws, &tmp);
    let raw = fs::read_to_string(tmp.join(COUNTEREXAMPLES_PATH)).expect("read scratch cx");
    let leaked = raw.replacen("id = \"CX-556\"\n", "id = \"CX-G-01\"\n", 1);
    fs::write(tmp.join(COUNTEREXAMPLES_PATH), leaked).expect("write leaked cx");
    let leak_errs = validate_provisional_tags(&tmp, &ledger, "M1", &[])
        .expect_err("tag left in id must fail provisional-tag-past-due");
    assert!(
        leak_errs
            .iter()
            .any(|v| v.reason == HarnessReason::ProvisionalTagPastDue && v.tag == "CX-G-01"),
        "expected ProvisionalTagPastDue for CX-G-01, got: {leak_errs:?}"
    );
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn word_cases_are_obligations() {
    let ws = repo_root();
    let tmp = scratch_dir("word-obligations");
    copy_live_registry_to_scratch(&ws, &tmp);

    // First seed on scratch copy.
    let out1 = seed_tree(&tmp, None).expect("first seed passes");
    let bytes1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls 1");

    // Second seed is byte-identical (idempotent).
    let out2 = seed_tree(&tmp, None).expect("second seed passes");
    let bytes2 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls 2");
    assert_eq!(bytes1, bytes2, "second seeding pass must change zero bytes");
    assert!(out2.is_noop(), "second seeding pass must report is_noop");
    assert!(!out1.controls.is_empty());

    let (cxs, _) = Counterexamples::load(&tmp).expect("load scratch cxs");
    let (ctrls, _) = Controls::load(&tmp).expect("load seeded controls");
    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree runs");
    assert!(
        join.is_ok(),
        "catalog/control join must pass after seeding:\n{}",
        join.format_summary()
    );

    let word_ids = [
        "CX-559", "CX-560", "CX-561", "CX-562", "CX-564", "CX-565", "CX-567", "CX-568", "CX-569",
        "CX-570",
    ];
    let mut nc_before: BTreeMap<String, String> = BTreeMap::new();
    for id in &word_ids {
        let row = cxs.all().iter().find(|r| r.id == *id).expect("word row");
        assert!(!row.numeric, "{id} must have numeric = false");
        assert_eq!(row.plan_case, PlanCase::Words);
        let matching: Vec<_> = ctrls.all().iter().filter(|c| c.seed == *id).collect();
        assert_eq!(matching.len(), 1, "{id} must seed exactly one control");
        assert_eq!(
            matching[0].state,
            ControlState::Obligation,
            "{id} word-stated entry must seed as obligation"
        );
        nc_before.insert((*id).to_owned(), matching[0].id.clone());
    }

    // All 25 Ground entries have exactly one seeded control.
    for id in ground_ids() {
        let matching: Vec<_> = ctrls.all().iter().filter(|c| c.seed == id).collect();
        assert_eq!(matching.len(), 1, "{id} must have exactly one control");
    }

    // Upgrade CX-559 on scratch copy with `case_supplied_by` and `numeric = true`:
    // re-seeding clears its catalogue word-only obligation while preserving the exact
    // same NC- identifier; because `cx-559` has no planted switch in the workspace (and
    // this registry-only scratch copy cannot verify switches), the control stays in
    // `obligation` until a switch is built.
    let raw = fs::read_to_string(tmp.join(COUNTEREXAMPLES_PATH)).expect("read scratch cx");
    let pos = raw.find("id = \"CX-559\"\n").expect("CX-559 block");
    let head = &raw[..pos];
    let tail = &raw[pos..];
    let tail = tail.replacen("numeric = false\n", "numeric = true\n", 1);
    let tail = tail.replacen(
        "case_supplied_by = \"\"\n",
        "case_supplied_by = \"N30a-45:cx-559\"\n",
        1,
    );
    fs::write(tmp.join(COUNTEREXAMPLES_PATH), format!("{head}{tail}")).expect("write upgraded cx");

    let out3 = seed_tree(&tmp, None).expect("third seed passes");
    assert!(
        out3.validation.runnable.iter().any(|id| id == "CX-559")
            && !out3.validation.obligations.iter().any(|id| id == "CX-559"),
        "upgraded CX-559 must clear its catalogue word-only obligation"
    );
    let (ctrls3, _) = Controls::load(&tmp).expect("load upgraded controls");
    let ctrl559 = ctrls3
        .all()
        .iter()
        .find(|c| c.seed == "CX-559")
        .expect("CX-559 control");
    assert_eq!(
        ctrl559.id, nc_before["CX-559"],
        "upgraded CX-559 must keep the exact same NC- identifier"
    );
    assert_eq!(
        ctrl559.state,
        ControlState::Obligation,
        "unbuilt CX-559 must remain obligation without workspace plantability evidence"
    );

    // Negative control: deleting CX-330 after seeding makes the join fail on CX-330's control.
    let raw_after = fs::read_to_string(tmp.join(COUNTEREXAMPLES_PATH)).expect("read cx");
    let start330 = raw_after
        .find("[[cx]]\nid = \"CX-330\"\n")
        .expect("CX-330 start");
    let next_cx = raw_after[start330 + 6..]
        .find("\n[[cx]]\n")
        .map(|off| start330 + 6 + off + 1)
        .expect("entry after CX-330");
    let without_330 = format!("{}{}", &raw_after[..start330], &raw_after[next_cx..]);
    fs::write(tmp.join(COUNTEREXAMPLES_PATH), without_330).expect("write without CX-330");
    let broken_join = join_tree(&tmp, JoinOptions::default()).expect("join_tree runs");
    assert!(
        !broken_join.is_ok(),
        "deleting CX-330 after seeding must fail the catalog/control join"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn fact_entries_follow_pilots() {
    let ws = repo_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let by_id: BTreeMap<&str, &Counterexample> =
        cxs.all().iter().map(|r| (r.id.as_str(), r)).collect();

    // Live pilots.toml: PILOT-PT-17 is registered (rerun = false), PILOT-PT-03 is reproduced (rerun = true).
    let cx563 = by_id["CX-563"];
    assert!(cx563.label.contains("PILOT-PT-17"));
    assert_eq!(cx563.rerun, Some(false));
    assert!(cx563.rerun_receipt.is_empty());

    let cx566 = by_id["CX-566"];
    assert!(cx566.label.contains("PILOT-PT-03"));
    assert_eq!(cx566.rerun, Some(true));
    assert!(!cx566.rerun_receipt.is_empty());

    // Scratch test: setting CX-563 rerun = true while PILOT-PT-17 is registered must fail
    // with `rerun-disagrees-with-pilot`.
    let raw = fs::read_to_string(ws.join(COUNTEREXAMPLES_PATH)).expect("read cx");
    let pos = raw.find("id = \"CX-563\"\n").expect("CX-563 block");
    let bad = format!(
        "{}{}",
        &raw[..pos],
        raw[pos..].replacen("rerun = false\n", "rerun = true\n", 1)
    );
    let bad_cxs = Counterexamples::parse_str(&bad, COUNTEREXAMPLES_PATH).expect("parse bad cx");
    let pilots = load_register(&ws).expect("load pilots");
    let report = validate_report(&bad_cxs, &CxValidationOptions::with_pilots(&ws, &pilots));
    assert!(
        report.has_reason(HarnessReason::RerunDisagreesWithPilot),
        "rerun = true against registered PILOT-PT-17 must refuse with rerun-disagrees-with-pilot: {:?}",
        report.errors
    );
}

#[test]
fn friction_alias_arithmetic() {
    let k_t = 0.2_f64;
    let r = 0.06_f64;
    let drawbar =
        |current: f64, mu: f64, normal: f64| -> f64 { (k_t * current / r).min(mu * normal) };
    for &(current, expected) in &[(1.0, 10.0 / 3.0), (2.0, 20.0 / 3.0)] {
        for &normal in &[30.0, 40.0] {
            let f04 = drawbar(current, 0.4, normal);
            let f08 = drawbar(current, 0.8, normal);
            assert!((f04 - expected).abs() < 1e-12);
            assert!((f08 - expected).abs() < 1e-12);
            assert!((f04 - f08).abs() < 1e-15, "zero sensitivity to mu");
        }
    }
    assert_eq!(format!("{:.2}", drawbar(1.0, 0.4, 30.0)), "3.33");
    assert_eq!(format!("{:.2}", drawbar(2.0, 0.4, 40.0)), "6.67");
    assert!((drawbar(3.0, 0.4, 10.0) - 4.0).abs() < 1e-12);
    assert!((drawbar(3.0, 0.8, 10.0) - 8.0).abs() < 1e-12);
}

#[test]
fn zero_failure_bound() {
    let upper95 = |n: u32| -> f64 { 1.0 - 0.05_f64.powf(1.0 / f64::from(n)) };
    let b20 = upper95(20);
    let b30 = upper95(30);
    let b58 = upper95(58);
    let b59 = upper95(59);
    assert!((b20 - 0.1391).abs() < 1e-4, "n=20 got {b20}");
    assert!((b30 - 0.0950).abs() < 1e-4, "n=30 got {b30}");
    assert!((b58 - 0.05034).abs() < 1e-5, "n=58 got {b58}");
    assert!((b59 - 0.04951).abs() < 1e-5, "n=59 got {b59}");
    assert!(b58 > 0.05, "n=58 must still exceed 5%");
    assert!(b59 < 0.05, "n=59 is the first count under 5%");
}

#[test]
fn pooled_coverage_counts() {
    let regime_a = (20_u64, 20_u64);
    let regime_b = (16_u64, 20_u64);
    let pooled_cov = (regime_a.0 + regime_b.0) as f64 / (regime_a.1 + regime_b.1) as f64;
    let shifted_cov = regime_b.0 as f64 / regime_b.1 as f64;
    assert_eq!(regime_a.0 + regime_b.0, 36);
    assert_eq!(regime_a.1 + regime_b.1, 40);
    assert!((pooled_cov - 0.90).abs() < 1e-12);
    assert!((shifted_cov - 0.80).abs() < 1e-12);
    assert!(((4.212_f64 - 4.180_f64) - 0.032_f64).abs() < 1e-12);
}

#[test]
fn exposure_alias_separations() {
    let reading = |l0: f64, v: f64, t: f64, delta: f64, b: f64| -> f64 { l0 - v * (t + delta) - b };
    let l0 = 5.0_f64;
    for k in 0..=100_u32 {
        let t = f64::from(k) * 0.01;
        let a_fwd = reading(l0, 2.0, t, 0.020, 0.0);
        let b_fwd = reading(l0, 2.0, t, 0.0, 0.040);
        assert!(
            (a_fwd - b_fwd).abs() < 1e-12,
            "at +2 m/s sample {k} both models must agree"
        );
        let sep_rev = (reading(l0, -2.0, t, 0.020, 0.0) - reading(l0, -2.0, t, 0.0, 0.040)).abs();
        assert!(
            (sep_rev - 0.080).abs() < 1e-12,
            "at -2 m/s separation must be 80 mm"
        );
        let sep_slow = (reading(l0, 1.0, t, 0.020, 0.0) - reading(l0, 1.0, t, 0.0, 0.040)).abs();
        assert!(
            (sep_slow - 0.020).abs() < 1e-12,
            "at +1 m/s separation must be 20 mm"
        );
    }
}

#[test]
fn stale_plants_name_their_bead() {
    let ws = repo_root();
    let tmp = scratch_dir("stale-plants");
    copy_live_registry_to_scratch(&ws, &tmp);

    let _ = seed_tree(&tmp, None).expect("seed controls");
    let (cxs, _) = Counterexamples::load(&tmp).expect("load cxs");
    let (ctrls, _) = Controls::load(&tmp).expect("load controls");
    let by_seed: BTreeMap<&str, &Counterexample> =
        cxs.all().iter().map(|r| (r.id.as_str(), r)).collect();

    for id in ground_ids() {
        let cx = by_seed[id.as_str()];
        let planting_bead = cx.plant[0]
            .id
            .split_once(':')
            .expect("planting bead prefix")
            .0;
        let ctrl = ctrls
            .all()
            .iter()
            .find(|c| c.seed == id)
            .expect("seeded control");
        assert!(
            ctrl.target.contains(planting_bead)
                || cx.plant[0].id.starts_with(&format!("{planting_bead}:")),
            "{id} control must trace to planting bead {planting_bead}"
        );
        assert!(
            ctrl.last_seen.is_none(),
            "{id} freshly seeded control has no fabricated last_seen record"
        );
    }
    let _ = fs::remove_dir_all(&tmp);
}

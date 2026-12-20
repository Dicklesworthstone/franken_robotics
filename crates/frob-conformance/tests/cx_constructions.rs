#![deny(unsafe_code)]
#![allow(clippy::print_stdout)]

//! Unit and conformance suite for `N10-CX`: the 79 counterexamples of the 40 mathematical-spine
//! constructions (`CX-019..=CX-097`, `GATE-GAUNT-01`, Appendix N.1, N.7, N.35, §38.1, §38.11).
//!
//! Run: `FROB_TEST_SEED=0 cargo test -p frob-conformance --test cx_constructions`
//! Honors `FROB_N10_CX_ROOT` so `scripts/e2e/registry_n10_cx.sh` can submit isolated planted
//! scratch copies directly to each named test.

#[path = "support/cx_constructions.rs"]
pub mod constructions;

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use constructions::{
    CX034_SUPPLIER, FACT_IDS, IDMAP_PATH, N10_CX_COUNT, PER_CONSTRUCTION_COUNTS, SPEC_ROWS,
    TABLE_PATH, check_chapter10_count, check_gates_exist, check_planted_by_resolves,
    is_chapter10_id, pending_past_milestone_report, render_table,
};
use frob_conformance::alloc::ALLOCATIONS_PATH;
use frob_conformance::catalogue;
use frob_conformance::controls::{kind_str, validate as validate_controls};
use frob_conformance::counterexamples::{
    CxValidationOptions, JoinOptions, RULE_GATES_PATH, RuleGates, SEED_FINDINGS_PATH,
    SEED_MAP_PATH, SeedFindingKind, SeedOutput, is_cx_obligation, join_tree, seed_tree,
    serialize_counterexamples_file, validate,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::pilots::load_register;
use frob_conformance::tiers::Milestone;
use frob_core::id::hash_blob;
use frob_core::testkit::registry::{
    CONTROLS_PATH, COUNTEREXAMPLES_PATH, ControlKind, ControlState, Counterexample,
    Counterexamples, KNOWN_ANSWERS_PATH, PlanCase, RELATIONS_PATH,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("locate workspace root")
}

fn active_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_N10_CX_ROOT").filter(|v| !v.is_empty()) {
        return PathBuf::from(ov);
    }
    repo_root()
}

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("FROB_CX_SCRATCH")
        .or_else(|| env::var_os("BIG_SCRATCH"))
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n10-cx")
        .join(format!("{label}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn copy_live_registries(src: &Path, dst: &Path) {
    for rel in [
        "Cargo.toml",
        "franken-stack.lock",
        ALLOCATIONS_PATH,
        COUNTEREXAMPLES_PATH,
        CONTROLS_PATH,
        KNOWN_ANSWERS_PATH,
        RELATIONS_PATH,
        GATES_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        IDMAP_PATH,
        TABLE_PATH,
        catalogue::COUNTEREXAMPLES_PRINTOUT_PATH,
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
        "registries/risks.toml",
        "registries/certifiers.toml",
        "registries/safety.toml",
        "crates/frob-conformance/registry/certifiers.toml",
        "crates/frob-conformance/registry/safety.toml",
    ] {
        let from = src.join(rel);
        if from.is_file() {
            let to = dst.join(rel);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).expect("mkdir parent");
            }
            let copied = fs::copy(&from, &to);
            assert!(copied.is_ok(), "copy `{rel}` into scratch: {copied:?}");
        }
    }
    #[cfg(unix)]
    for dir_rel in ["docs/derivations", "docs/pilots", "fixtures", "receipts"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).expect("mkdir symlink parent");
            }
            let linked = std::os::unix::fs::symlink(&from, &to);
            assert!(linked.is_ok(), "symlink `{dir_rel}`: {linked:?}");
        }
    }
}

fn seed_scratch(label: &str, src: &Path) -> (PathBuf, SeedOutput, String) {
    let ws = scratch_dir(label);
    copy_live_registries(src, &ws);
    let pilots = load_register(&repo_root()).expect("load pilots.toml");
    let first = seed_tree(&ws, Some(&pilots)).expect("seed_tree pass 1");
    let after_first = fs::read(ws.join(CONTROLS_PATH)).expect("read seeded controls.toml");
    let digest = hash_blob(&after_first).to_hex();
    let second = seed_tree(&ws, Some(&pilots)).expect("seed_tree pass 2");
    assert!(
        second.is_noop(),
        "second seeding pass must be a strict no-op (changed files detected)"
    );
    let after_second = fs::read(ws.join(CONTROLS_PATH)).expect("re-read controls.toml");
    assert_eq!(
        after_first, after_second,
        "second seeding pass changed bytes of controls.toml"
    );
    assert_eq!(first.seed_map, second.seed_map);
    (ws, second, digest)
}

fn load_active_cxs(root: &Path) -> Counterexamples {
    let res = Counterexamples::load(root);
    assert!(
        res.is_ok(),
        "load {COUNTEREXAMPLES_PATH} under {}: {res:?}",
        root.display()
    );
    res.expect("checked ok").0
}

// ============================================================================
// 12 named unit tests from N10-CX Test Plan
// ============================================================================

#[test]
fn cx_chapter10_count() {
    let root = active_root();
    let cxs = load_active_cxs(&root);
    let count_res = check_chapter10_count(&cxs);
    assert!(
        count_res.is_ok(),
        "cx_chapter10_count failed: {count_res:?}"
    );
    let count = count_res.expect("checked ok");
    assert_eq!(count, N10_CX_COUNT);
    assert_eq!(
        PER_CONSTRUCTION_COUNTS
            .iter()
            .map(|(_, n)| *n)
            .sum::<usize>(),
        N10_CX_COUNT
    );

    // Negative control: deleting one Chapter 10 entry must fail both check_chapter10_count and
    // the catalogue validator (`cx-count-mismatch`).
    let mut deleted: Vec<Counterexample> = cxs.all().to_vec();
    deleted.retain(|r| r.id != "CX-042");
    let del_raw = serialize_counterexamples_file(&deleted);
    let del_cxs = Counterexamples::parse_str(&del_raw, COUNTEREXAMPLES_PATH)
        .expect("parse deleted scratch catalogue");
    let count_err =
        check_chapter10_count(&del_cxs).expect_err("deleting CX-042 must fail cx_chapter10_count");
    assert!(
        count_err.contains("78") && count_err.contains("79"),
        "expected 78 vs 79 count mismatch, got: {count_err}"
    );
    let val_errs = validate(&del_cxs, &CxValidationOptions::for_root(&repo_root()))
        .expect_err("deleting CX-042 must fail catalogue validation");
    assert!(
        val_errs
            .iter()
            .any(|e| e.detail.contains("78 entries, expected 79")),
        "expected cx-count-mismatch citing 78 vs 79, got: {val_errs:?}"
    );

    // Negative control: duplicating one Chapter 10 entry must fail loader duplicate check.
    let mut dup_rows: Vec<Counterexample> = cxs.all().to_vec();
    let cx42 = cxs.get("CX-042").expect("CX-042 present").clone();
    dup_rows.push(cx42);
    let dup_raw = serialize_counterexamples_file(&dup_rows);
    let dup_err = Counterexamples::parse_str(&dup_raw, COUNTEREXAMPLES_PATH)
        .expect_err("duplicating CX-042 must fail catalogue loader");
    assert!(
        dup_err.to_string().contains("CX-042"),
        "expected duplicate error citing CX-042, got: {dup_err}"
    );
}

#[test]
fn cx_ids_append_only() {
    let root = active_root();
    let cxs = load_active_cxs(&root);
    let actual_ids: Vec<&str> = cxs
        .all()
        .iter()
        .filter(|r| is_chapter10_id(&r.id))
        .map(|r| r.id.as_str())
        .collect();
    let expected_ids: Vec<&str> = SPEC_ROWS.iter().map(|s| s.id).collect();
    assert_eq!(
        actual_ids, expected_ids,
        "Chapter 10 ID list drifted from frozen CX-019..=CX-097 sequence"
    );

    // Negative control 1: removing an entry breaks the frozen ID list.
    let mut removed: Vec<Counterexample> = cxs.all().to_vec();
    removed.retain(|r| r.id != "CX-019");
    let rem_ids: Vec<&str> = removed
        .iter()
        .filter(|r| is_chapter10_id(&r.id))
        .map(|r| r.id.as_str())
        .collect();
    assert_ne!(rem_ids, expected_ids);

    // Negative control 2: renumbering CX-097 to CX-997 breaks the frozen ID list, parser ordering,
    // and chapter count/catalogue validation.
    // (a) Renumbering in place (before CX-098) is rejected by Counterexamples::parse_str itself.
    let mut renum_inplace: Vec<Counterexample> = cxs.all().to_vec();
    for r in &mut renum_inplace {
        if r.id == "CX-097" {
            r.id = "CX-997".to_owned();
        }
    }
    let renum_inplace_raw = serialize_counterexamples_file(&renum_inplace);
    assert!(
        Counterexamples::parse_str(&renum_inplace_raw, COUNTEREXAMPLES_PATH).is_err(),
        "renumbering CX-097 -> CX-997 before CX-098 must fail monotonic parser ordering"
    );

    // (b) Moving the renumbered CX-997 row to the end parses cleanly, then fails both
    //     check_chapter10_count and full catalogue validation.
    let mut renum_tail: Vec<Counterexample> = cxs.all().to_vec();
    let pos97 = renum_tail
        .iter()
        .position(|r| r.id == "CX-097")
        .expect("locate CX-097");
    let mut moved = renum_tail.remove(pos97);
    moved.id = "CX-997".to_owned();
    renum_tail.push(moved);
    let renum_raw = serialize_counterexamples_file(&renum_tail);
    let renum_cxs = Counterexamples::parse_str(&renum_raw, COUNTEREXAMPLES_PATH)
        .expect("parse tail-renumbered scratch catalogue");
    assert!(
        check_chapter10_count(&renum_cxs).is_err(),
        "renumbering CX-097 -> CX-997 must fail chapter count/range check"
    );
    assert!(
        validate(&renum_cxs, &CxValidationOptions::for_root(&repo_root())).is_err(),
        "renumbering CX-097 -> CX-997 must fail catalogue validation"
    );
}

#[test]
fn cx_entry_shape() {
    let root = active_root();
    let cxs = load_active_cxs(&root);
    let report = validate(&cxs, &CxValidationOptions::for_root(&repo_root()))
        .expect("catalogue validates cleanly under N38b-05");
    assert!(
        !report.pending_beads.iter().any(|b| b == "N10-CX"),
        "N10-CX must leave pending_beads once all 79 entries are registered"
    );

    for spec in SPEC_ROWS {
        let row = cxs.get(spec.id);
        assert!(row.is_some(), "missing {}", spec.id);
        let row = row.expect("checked some");
        assert!(
            !row.shortcut.trim().is_empty(),
            "{}: empty shortcut",
            spec.id
        );
        assert!(!row.case.trim().is_empty(), "{}: empty case", spec.id);
        assert!(!row.rule.trim().is_empty(), "{}: empty rule", spec.id);
        assert!(!row.rule_ids.is_empty(), "{}: empty rule_ids", spec.id);
        assert!(!row.plant.is_empty(), "{}: empty plant", spec.id);
        assert!(row.numeric, "{}: numeric must be true", spec.id);
        assert_eq!(row.plan_case, PlanCase::Numbers, "{}: plan_case", spec.id);
        assert!(
            matches!(
                row.control_kind,
                ControlKind::Mutation
                    | ControlKind::PlantedInput
                    | ControlKind::PlantedDesign
                    | ControlKind::PlantedWorld
                    | ControlKind::Aa
            ),
            "{}: control_kind not from closed list",
            spec.id
        );
        if spec.id == "CX-034" {
            assert_eq!(row.case_supplied_by, CX034_SUPPLIER);
        } else {
            assert!(
                row.case_supplied_by.is_empty(),
                "{}: unexpected case_supplied_by `{}`",
                spec.id,
                row.case_supplied_by
            );
        }
        if spec.id == "CX-044" {
            assert_eq!(row.same_as, "CX-010");
        } else {
            assert!(row.same_as.is_empty(), "{}: unexpected same_as", spec.id);
        }
        if FACT_IDS.contains(&spec.id) {
            assert!(row.label.starts_with("FACT"), "{}: FACT label", spec.id);
            assert_eq!(row.rerun, Some(false), "{}: FACT rerun=false", spec.id);
            assert!(
                row.rerun_receipt.is_empty(),
                "{}: empty rerun_receipt",
                spec.id
            );
        } else {
            assert_eq!(row.label, "DESIGN", "{}: DESIGN label", spec.id);
            assert_eq!(row.rerun, None, "{}: non-FACT must omit rerun", spec.id);
        }
        if row.control_kind == ControlKind::Mutation && !is_cx_obligation(row) {
            assert!(
                !row.plant.is_empty() && !row.plant[0].id.trim().is_empty(),
                "{}: runnable mutation must carry non-empty plant",
                spec.id
            );
        }
    }
}

#[test]
fn cx_kind_closed_list() {
    let root = active_root();
    // Validate the active file directly so an E2E plant that misspells `control_kind` in
    // `FROB_N10_CX_ROOT` fails right here.
    let cxs = load_active_cxs(&root);
    let raw = fs::read_to_string(root.join(COUNTEREXAMPLES_PATH))
        .expect("read active counterexamples.toml");

    // Negative control: misspelling `mutation` -> `mutaton` must be rejected by the loader.
    let broken = raw.replacen(
        "control_kind = \"mutation\"",
        "control_kind = \"mutaton\"",
        1,
    );
    assert_ne!(raw, broken, "must mutate a control_kind line");
    let err = Counterexamples::parse_str(&broken, COUNTEREXAMPLES_PATH)
        .expect_err("misspelled control_kind `mutaton` must be rejected");
    assert!(
        err.to_string().contains("mutaton"),
        "expected error citing `mutaton`, got: {err}"
    );
    assert_eq!(
        cxs.all().iter().filter(|r| is_chapter10_id(&r.id)).count(),
        N10_CX_COUNT
    );
}

#[test]
fn cx_planted_by_resolves() {
    let root = active_root();
    let cxs = load_active_cxs(&root);
    let keys_root = if root.join(IDMAP_PATH).is_file() {
        root.clone()
    } else {
        repo_root()
    };
    let res = check_planted_by_resolves(&cxs, &keys_root);
    assert!(res.is_ok(), "cx_planted_by_resolves failed: {res:?}");

    // Negative control: pointing CX-019 at a nonexistent bead `SPEC-C-99:cx-019` must fail.
    let mut bad = cxs.all().to_vec();
    for r in &mut bad {
        if r.id == "CX-019" {
            r.plant[0].id = "SPEC-C-99:cx-019".to_owned();
        }
    }
    let bad_cxs =
        Counterexamples::parse_str(&serialize_counterexamples_file(&bad), COUNTEREXAMPLES_PATH)
            .expect("parse bad bead scratch");
    let err = check_planted_by_resolves(&bad_cxs, &keys_root)
        .expect_err("nonexistent bead SPEC-C-99 must fail cx_planted_by_resolves");
    assert!(
        err.contains("SPEC-C-99"),
        "expected error citing SPEC-C-99, got: {err}"
    );
}

#[test]
fn cx_seeded_once() {
    let root = active_root();
    let (ws, out, digest) = seed_scratch("seeded-once-live", &root);

    // 1. Live registries: PO-GAUNT-03 join passes with 0 errors and BD-025 loader passes with 0 findings.
    let join = join_tree(&ws, JoinOptions::default()).expect("run join_tree");
    assert!(
        join.is_ok(),
        "PO-GAUNT-03 join failed on seeded scratch:\n{}",
        join.format_summary()
    );
    let gates = GateRegistry::load(&ws).expect("load gates.toml");
    let ctrl_raw = fs::read_to_string(ws.join(CONTROLS_PATH)).expect("read seeded controls.toml");
    let parsed_ctrls = frob_core::testkit::registry::Controls::parse_str(&ctrl_raw, CONTROLS_PATH)
        .expect("parse seeded controls.toml");
    assert!(!parsed_ctrls.all().is_empty());
    let ch10_nc_ids: BTreeSet<&str> = parsed_ctrls
        .all()
        .iter()
        .filter(|c| is_chapter10_id(&c.seed))
        .map(|c| c.id.as_str())
        .collect();
    let ch10_findings: Vec<_> = validate_controls(&parsed_ctrls, None, &gates, &repo_root())
        .into_iter()
        .filter(|f| ch10_nc_ids.contains(f.record.as_str()))
        .collect();
    assert!(
        ch10_findings.is_empty(),
        "BD-025 loader rejected Chapter 10 seeded controls: {ch10_findings:?}"
    );

    let mut seeded_count = 0usize;
    let mut runnable_count = 0usize;
    let mut obligation_count = 0usize;
    let mut open_findings_count = 0usize;
    for spec in SPEC_ROWS {
        let matches: Vec<_> = out.controls.iter().filter(|c| c.seed == spec.id).collect();
        if matches.is_empty() {
            assert!(
                spec.direct_gates.is_empty(),
                "{}: direct-gate entry must seed a control, not a rule-without-gate finding",
                spec.id
            );
            let has_finding = out.findings.findings.iter().any(|f| {
                f.entry == spec.id
                    && f.reason == SeedFindingKind::RuleWithoutGate
                    && f.dispositions.iter().any(|d| d == "gate-added")
            });
            assert!(
                has_finding,
                "{}: pending entry missing rule-without-gate finding with gate-added",
                spec.id
            );
            open_findings_count += 1;
        } else {
            assert_eq!(
                matches.len(),
                1,
                "{}: expected exactly 1 seeded control, got {}",
                spec.id,
                matches.len()
            );
            let ctrl = matches[0];
            assert_eq!(ctrl.seed, spec.id);
            assert_eq!(
                out.seed_map.get(spec.id, spec.plant_id),
                Some(ctrl.id.as_str()),
                "{}: seed_map must bind ({}, {}) -> {}",
                spec.id,
                spec.id,
                spec.plant_id,
                ctrl.id
            );
            seeded_count += 1;
            if ctrl.state == ControlState::Obligation {
                obligation_count += 1;
            } else {
                runnable_count += 1;
            }
        }
    }
    assert_eq!(
        seeded_count + open_findings_count,
        N10_CX_COUNT,
        "every one of the 79 entries must either seed 1 control or record a rule-without-gate finding"
    );
    println!(
        "N10_CX_SEED_SUMMARY entries={N10_CX_COUNT} seeded={seeded_count} runnable={runnable_count} obligations={obligation_count} findings={open_findings_count} digest={digest}"
    );

    // 2. Full-chapter clean seeding proof: when every pending construction maps to a gate on a
    //    fresh controls.toml, seeding the live counterexamples.toml produces EXACTLY 79 Chapter 10
    //    controls (1 per entry CX-019..=CX-097) with `ctrl.seed == row.id` and
    //    `ctrl.kind == row.control_kind`, and pass 2 is a strict no-op.
    let full_ws = scratch_dir("seeded-once-all79");
    copy_live_registries(&root, &full_ws);
    fs::write(
        full_ws.join(CONTROLS_PATH),
        "schema = \"frob.gauntlet.controls/1\"\n",
    )
    .expect("reset controls.toml");
    fs::write(
        full_ws.join(SEED_MAP_PATH),
        "schema = \"frob.gauntlet.seed-map/1\"\n",
    )
    .expect("reset seed_map.toml");
    fs::write(
        full_ws.join(SEED_FINDINGS_PATH),
        "schema = \"frob.gauntlet.seed-findings/1\"\n",
    )
    .expect("reset seed_findings.toml");
    fs::write(
        full_ws.join(KNOWN_ANSWERS_PATH),
        "schema = \"frob.gauntlet.known-answers/1\"\n",
    )
    .expect("reset known_answers.toml");
    let (mut rg, _) = RuleGates::load(&full_ws).expect("load rule_gates.toml");
    for &(cid, _) in PER_CONSTRUCTION_COUNTS {
        if rg.get(cid).is_none() {
            rg.insert(cid, vec!["GATE-GAUNT-01".to_owned()], "scratch-full-test");
        }
    }
    fs::write(full_ws.join(RULE_GATES_PATH), rg.to_canonical_toml())
        .expect("write mapped rule_gates.toml");
    let pilots = load_register(&repo_root()).expect("load pilots.toml");
    let full_1 = seed_tree(&full_ws, Some(&pilots)).expect("full-79 seed pass 1");
    let full_bytes_1 = fs::read(full_ws.join(CONTROLS_PATH)).expect("read full controls.toml");
    let full_2 = seed_tree(&full_ws, Some(&pilots)).expect("full-79 seed pass 2");
    assert!(full_2.is_noop(), "full-79 second pass must be a no-op");
    assert_eq!(
        full_bytes_1,
        fs::read(full_ws.join(CONTROLS_PATH)).expect("re-read full controls.toml")
    );
    let ch10_ctrls: Vec<_> = full_1
        .controls
        .iter()
        .filter(|c| is_chapter10_id(&c.seed))
        .collect();
    assert_eq!(
        ch10_ctrls.len(),
        N10_CX_COUNT,
        "full-mapped seeding must yield exactly 79 Chapter 10 controls"
    );
    for spec in SPEC_ROWS {
        let matched: Vec<_> = ch10_ctrls.iter().filter(|c| c.seed == spec.id).collect();
        assert_eq!(
            matched.len(),
            1,
            "{}: expected 1 control in full-79 seed",
            spec.id
        );
        assert_eq!(
            matched[0].kind,
            spec.kind,
            "{}: seeded kind `{}` != table kind `{}`",
            spec.id,
            kind_str(matched[0].kind),
            kind_str(spec.kind)
        );
    }
    let full_ctrl_str = String::from_utf8(full_bytes_1).expect("utf-8 controls");
    let full_parsed =
        frob_core::testkit::registry::Controls::parse_str(&full_ctrl_str, CONTROLS_PATH)
            .expect("parse full seeded controls.toml");
    let full_ch10_nc_ids: BTreeSet<&str> = full_parsed
        .all()
        .iter()
        .filter(|c| is_chapter10_id(&c.seed))
        .map(|c| c.id.as_str())
        .collect();
    let full_ch10_findings: Vec<_> = validate_controls(&full_parsed, None, &gates, &repo_root())
        .into_iter()
        .filter(|f| full_ch10_nc_ids.contains(f.record.as_str()))
        .collect();
    assert!(
        full_ch10_findings.is_empty(),
        "BD-025 loader must accept all 79 Chapter 10 seeded controls: {full_ch10_findings:?}"
    );
    let cx31_ctrl = full_parsed
        .all()
        .iter()
        .find(|c| c.seed == "CX-031")
        .expect("CX-031 seeded control must be present in full-79 seed");
    assert!(
        cx31_ctrl.expect.contains("fails") && cx31_ctrl.expect.contains("asymmetric-action"),
        "CX-031 seeded control must state concrete observable expect, got: {}",
        cx31_ctrl.expect
    );
}

#[test]
fn cx_gates_exist() {
    let root = active_root();
    let cxs = load_active_cxs(&root);
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let res = check_gates_exist(&cxs, &gates);
    assert!(res.is_ok(), "cx_gates_exist failed: {res:?}");

    // Negative control: misspelling `GATE-AUGUR-16` -> `GATE-AUGUR-016` on CX-094 must fail.
    let mut bad = cxs.all().to_vec();
    for r in &mut bad {
        if r.id == "CX-094" {
            for g in &mut r.rule_ids {
                if g == "GATE-AUGUR-16" {
                    *g = "GATE-AUGUR-016".to_owned();
                }
            }
        }
    }
    let bad_cxs =
        Counterexamples::parse_str(&serialize_counterexamples_file(&bad), COUNTEREXAMPLES_PATH)
            .expect("parse misspelled-gate scratch");
    let err = check_gates_exist(&bad_cxs, &gates)
        .expect_err("misspelled gate GATE-AUGUR-016 must fail cx_gates_exist");
    assert!(
        err.contains("GATE-AUGUR-016") && err.contains("CX-094"),
        "expected error citing CX-094 and GATE-AUGUR-016, got: {err}"
    );
}

#[test]
fn cx_gates_match_table() {
    let root = active_root();
    let (_ws, out, _digest) = seed_scratch("gates-match-table", &root);

    let mut checked_direct = 0usize;
    for spec in SPEC_ROWS {
        if spec.direct_gates.is_empty() {
            continue;
        }
        checked_direct += 1;
        let matches: Vec<_> = out.controls.iter().filter(|c| c.seed == spec.id).collect();
        assert_eq!(
            matches.len(),
            1,
            "{}: expected 1 seeded control for direct-gate row",
            spec.id
        );
        let ctrl = matches[0];
        let actual: BTreeSet<&str> = ctrl.gate.iter().map(String::as_str).collect();
        let expected: BTreeSet<&str> = spec.direct_gates.iter().copied().collect();
        assert_eq!(
            actual, expected,
            "{}: seeded gates {actual:?} != table gates {expected:?}",
            spec.id
        );
        if ctrl.state == ControlState::Runnable {
            assert!(
                !ctrl.gate.is_empty(),
                "{}: runnable control cannot have empty gate list",
                spec.id
            );
        }
    }
    assert_eq!(
        checked_direct, 32,
        "must verify all 31 C-28..C-40 entries plus CX-020 (32 direct-gate rows)"
    );

    // Negative control: removing GATE-CORTEX-10 from CX-072's rule_ids must fail after seeding.
    let bad_ws = scratch_dir("gates-match-drop-cx072");
    copy_live_registries(&root, &bad_ws);
    let cxs = load_active_cxs(&root);
    let mut mut_rows = cxs.all().to_vec();
    let mut removed = false;
    for r in &mut mut_rows {
        if r.id == "CX-072" {
            let before = r.rule_ids.len();
            r.rule_ids.retain(|g| g != "GATE-CORTEX-10");
            removed = r.rule_ids.len() + 1 == before;
        }
    }
    assert!(removed, "must remove GATE-CORTEX-10 from CX-072");
    fs::write(
        bad_ws.join(COUNTEREXAMPLES_PATH),
        serialize_counterexamples_file(&mut_rows),
    )
    .expect("write mutated counterexamples.toml");
    let pilots = load_register(&repo_root()).expect("load pilots.toml");
    let bad_out = seed_tree(&bad_ws, Some(&pilots)).expect("seed mutated CX-072");
    let bad_ctrl = bad_out
        .controls
        .iter()
        .find(|c| c.seed == "CX-072")
        .expect("CX-072 seeded control");
    let actual: BTreeSet<&str> = bad_ctrl.gate.iter().map(String::as_str).collect();
    let expected: BTreeSet<&str> = ["GATE-ARENA-03", "GATE-CORTEX-10"].into_iter().collect();
    assert_ne!(
        actual, expected,
        "removing GATE-CORTEX-10 from CX-072 must diverge from table gates"
    );
    assert!(!actual.contains("GATE-CORTEX-10"));
}

#[test]
fn cx_kind_matches_table() {
    let root = active_root();
    let cxs = load_active_cxs(&root);
    for spec in SPEC_ROWS {
        let row = cxs.get(spec.id).expect("row present");
        assert_eq!(
            row.control_kind,
            spec.kind,
            "{}: control_kind `{}` != table `{}`",
            spec.id,
            kind_str(row.control_kind),
            kind_str(spec.kind)
        );
    }

    // Negative control: flipping CX-019 from `mutation` to `planted-input` must fail table check.
    let mut flipped = cxs.all().to_vec();
    for r in &mut flipped {
        if r.id == "CX-019" {
            r.control_kind = ControlKind::PlantedInput;
        }
    }
    let flipped_cxs = Counterexamples::parse_str(
        &serialize_counterexamples_file(&flipped),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse kind-flipped scratch");
    assert_ne!(
        flipped_cxs.get("CX-019").expect("CX-019").control_kind,
        SPEC_ROWS[0].kind
    );
}

#[test]
fn cx_fact_entries_are_obligations() {
    let root = active_root();
    let cxs = load_active_cxs(&root);

    // 1. All 5 FACT entries carry `rerun = Some(false)` and classify as obligations.
    for id in FACT_IDS {
        let row = cxs.get(id).expect("FACT row present");
        assert!(row.label.starts_with("FACT"), "{id}: FACT label");
        assert_eq!(row.rerun, Some(false), "{id}: rerun must be false");
        assert!(is_cx_obligation(row), "{id}: must classify as obligation");
    }

    // 2. On live registries, the 4 gate-resolved FACT entries (CX-029, CX-040, CX-079, CX-093)
    //    seed directly with `state = obligation`, and CX-060 (C-23 pending) has an open finding.
    let (_ws, out, _) = seed_scratch("fact-obligations-live", &root);
    for id in ["CX-029", "CX-040", "CX-079", "CX-093"] {
        let ctrl = out.controls.iter().find(|c| c.seed == id);
        assert!(ctrl.is_some(), "{id}: expected seeded obligation control");
        let ctrl = ctrl.expect("checked some");
        assert_eq!(
            ctrl.state,
            ControlState::Obligation,
            "{id}: FACT entry with rerun=false must seed as obligation"
        );
    }
    assert!(
        out.findings
            .findings
            .iter()
            .any(|f| f.entry == "CX-060" && f.reason == SeedFindingKind::RuleWithoutGate),
        "CX-060 (C-23) must appear in seed_findings until C-23 maps to a gate"
    );

    // 3. When C-23 is mapped in scratch rule_gates.toml, ALL FIVE FACT entries (including CX-060)
    //    seed with `ControlState::Obligation` while `rerun = false`.
    let mapped_ws = scratch_dir("fact-obligations-all5");
    copy_live_registries(&root, &mapped_ws);
    let (mut rg, _) = RuleGates::load(&mapped_ws).expect("load rule_gates.toml");
    rg.insert("C-23", vec!["GATE-GAUNT-01".to_owned()], "scratch-c23");
    fs::write(mapped_ws.join(RULE_GATES_PATH), rg.to_canonical_toml())
        .expect("write mapped rule_gates.toml");
    let pilots = load_register(&repo_root()).expect("load pilots.toml");
    let mapped_out = seed_tree(&mapped_ws, Some(&pilots)).expect("seed with C-23 mapped");
    for id in FACT_IDS {
        let ctrl = mapped_out.controls.iter().find(|c| c.seed == id);
        assert!(
            ctrl.is_some(),
            "{id}: expected seeded control when C-23 mapped"
        );
        let ctrl = ctrl.expect("checked some");
        assert_eq!(
            ctrl.state,
            ControlState::Obligation,
            "{id}: all 5 FACT entries must seed as obligation while rerun = false"
        );
    }
}

#[test]
fn cx_printout_round_trip() {
    let root = active_root();
    let cxs = load_active_cxs(&root);

    // 1. Chapter 10 5-column printout matches docs/gauntlet/cx_constructions.md byte-for-byte
    //    and is invariant to row ordering.
    let expected_table =
        fs::read_to_string(root.join(TABLE_PATH)).expect("read docs/gauntlet/cx_constructions.md");
    assert_eq!(render_table(cxs.all()), expected_table);
    let mut reversed = cxs.all().to_vec();
    reversed.reverse();
    assert_eq!(render_table(&reversed), expected_table);

    // 2. Full counterexample catalogue printout matches docs/registers/COUNTEREXAMPLES.md byte-for-byte.
    let raw = fs::read(root.join(COUNTEREXAMPLES_PATH)).expect("read counterexamples.toml");
    let printed = catalogue::print(&raw).expect("catalogue::print");
    let committed = fs::read_to_string(root.join(catalogue::COUNTEREXAMPLES_PRINTOUT_PATH))
        .expect("read docs/registers/COUNTEREXAMPLES.md");
    assert_eq!(
        printed, committed,
        "docs/registers/COUNTEREXAMPLES.md out of sync with counterexamples.toml"
    );
}

#[test]
fn cx_pending_report() {
    let root = active_root();
    let (ws, out, _) = seed_scratch("pending-report", &root);

    // At M1 (the chapter milestone for pending constructions and C-15):
    // - CX-021 (C-03) was wired to GATE-MARROW-01 and GATE-SKEL-07 in 4a9a2f1c, so it is no
    //   longer an open rule-without-gate finding.
    // - Open rule-without-gate finding CX-023 (C-04, milestone M1) MUST appear in the exit report.
    // - Obligation control CX-040 (C-15, milestone M1) MUST appear in the exit report.
    let at_m1 = pending_past_milestone_report(&ws, Milestone::M1, &out.controls, &out.findings)
        .expect("compute pending report at M1");
    assert!(
        !at_m1
            .iter()
            .any(|it| it.cx_id == "CX-021" && it.kind == "finding:rule-without-gate"),
        "gated CX-021 (C-03) must not appear as rule-without-gate: {at_m1:?}"
    );
    assert!(
        at_m1
            .iter()
            .any(|it| it.cx_id == "CX-023" && it.kind == "finding:rule-without-gate"),
        "open finding CX-023 (C-04 @ M1) must appear in M1 exit report: {at_m1:?}"
    );
    assert!(
        at_m1
            .iter()
            .any(|it| it.cx_id == "CX-040" && it.kind == "obligation"),
        "obligation CX-040 (C-15 @ M1) must appear in M1 exit report: {at_m1:?}"
    );

    // At M0, an M1 construction entry (CX-023 on C-04, CX-040 on C-15) has NOT passed its
    // milestone and must NOT be reported overdue yet.
    let at_m0 = pending_past_milestone_report(&ws, Milestone::M0, &out.controls, &out.findings)
        .expect("compute pending report at M0");
    assert!(
        !at_m0.iter().any(|it| it.cx_id == "CX-023"),
        "M1 entry CX-023 must not appear overdue at M0: {at_m0:?}"
    );
    assert!(
        !at_m0.iter().any(|it| it.cx_id == "CX-040"),
        "M1 entry CX-040 must not appear overdue at M0: {at_m0:?}"
    );

    // At M1, C-39 (CX-093, GATE-AUGUR-11 @ M4) is still in the future and not overdue;
    // at M4 it enters the exit report.
    assert!(
        !at_m1.iter().any(|it| it.cx_id == "CX-093"),
        "M4 entry CX-093 must not appear overdue at M1: {at_m1:?}"
    );
    let at_m4 = pending_past_milestone_report(&ws, Milestone::M4, &out.controls, &out.findings)
        .expect("compute pending report at M4");
    assert!(
        at_m4
            .iter()
            .any(|it| it.cx_id == "CX-093" && it.kind == "obligation"),
        "M4 obligation CX-093 must appear in M4 exit report: {at_m4:?}"
    );

    // At M8 (all milestones passed), every open Chapter 10 finding and every Chapter 10 obligation
    // appears in the exit report.
    let at_m8 = pending_past_milestone_report(&ws, Milestone::M8, &out.controls, &out.findings)
        .expect("compute pending report at M8");
    let reported_ids: BTreeSet<&str> = at_m8.iter().map(|it| it.cx_id.as_str()).collect();
    for id in FACT_IDS {
        assert!(
            reported_ids.contains(id),
            "pending FACT entry {id} must be listed in M8 exit report"
        );
    }
    let mut by_kind: BTreeMap<&str, usize> = BTreeMap::new();
    for it in &at_m8 {
        *by_kind.entry(it.kind.as_str()).or_insert(0) += 1;
    }
    println!(
        "N10_CX_PENDING_REPORT m0={} m1={} m8={} breakdown={by_kind:?}",
        at_m0.len(),
        at_m1.len(),
        at_m8.len()
    );
}

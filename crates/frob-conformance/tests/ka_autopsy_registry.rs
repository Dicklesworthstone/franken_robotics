#![deny(unsafe_code)]

//! Autopsy known-answer registry unit tests (`N27-KA`, §27.1–§27.19, Appendix M.26,
//! `KA-670..=KA-679` plus two single-precision lane rows under the `N27-KA` allocation block).
//!
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates committed files, never deletes files).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, BlockStatus, RegistryKind, validate_ledger,
    validate_provisional_tags,
};
use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::controls::{
    CONTROLS_PATH, load_and_validate as validate_controls, serialize_controls_file,
};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, RISKS_PATH, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH,
    SEED_MAP_PATH, seed_tree,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{
    CoveragePlanTime, KNOWN_ANSWERS_PATH, PLAN_TIME_SEED_FIXTURE_PATH, ValidationOptions,
    check_changes_are_dated, is_boundary_only, is_no_stated_control, load_and_validate,
    parse_and_validate, scan_second_files,
};
use frob_conformance::pilots::load_register as load_pilots;
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, KnownAnswers, RELATIONS_PATH, Row, Tolerance,
};

const NUMBERED_AUTOPSY_IDS: [&str; 10] = [
    "KA-670", "KA-671", "KA-672", "KA-673", "KA-674", "KA-675", "KA-676", "KA-677", "KA-678",
    "KA-679",
];

const M2_DUE_IDS: [&str; 4] = ["KA-671", "KA-676", "KA-677", "KA-678"];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn lane_tag(index: u8) -> String {
    format!("{}-{}", "lane", index)
}

fn active_root() -> PathBuf {
    for var in ["FROB_N27_KA_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n27-ka")
        .join(format!("{tag}-{}-{seq}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn stage_registry_tree(src: &Path, dst: &Path) {
    let rels = [
        GATES_PATH,
        RISKS_PATH,
        ALLOCATIONS_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        RELATIONS_PATH,
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/coverage_plan_time.toml",
        "registries/decisions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "registries/invariants.toml",
    ];
    for rel in rels {
        let from = src.join(rel);
        if from.is_file() {
            let to = dst.join(rel);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::copy(&from, &to).expect("copy registry file");
        }
    }
    #[cfg(unix)]
    for dir_rel in ["docs", "receipts"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to).expect("symlink read-only support dir");
        }
    }
}

fn find_lane_rows<'a>(kas: &'a KnownAnswers, ledger: &AllocationLedger) -> Vec<&'a Row> {
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N27-KA")
        .expect("N27-KA allocation block");
    if let (Some(first), Some(last)) = (blk.first, blk.last) {
        (first..=last)
            .map(|n| {
                let id = format!("KA-{n:03}");
                let row = kas.get(&id);
                assert!(row.is_some(), "missing issued N27-KA lane row {id}");
                row.expect("checked lane row")
            })
            .collect()
    } else {
        [lane_tag(1), lane_tag(2)]
            .into_iter()
            .map(|slug| {
                let row = kas.all().iter().find(|row| row.slug == slug);
                assert!(
                    row.is_some(),
                    "missing reserved N27-KA lane row slug `{slug}`"
                );
                row.expect("checked lane row")
            })
            .collect()
    }
}

fn all_autopsy_rows<'a>(kas: &'a KnownAnswers, ledger: &AllocationLedger) -> Vec<&'a Row> {
    let mut rows: Vec<&Row> = NUMBERED_AUTOPSY_IDS
        .iter()
        .map(|id| {
            let row = kas.get(id);
            assert!(row.is_some(), "missing {id}");
            row.expect("checked numbered row")
        })
        .collect();
    rows.extend(find_lane_rows(kas, ledger));
    rows
}

fn shapley_two_player(v_empty: Rat, v_1: Rat, v_2: Rat, v_12: Rat) -> (Rat, Rat) {
    // Exact two-player Shapley formula:
    // phi_1 = 1/2 * (v({1}) - v(empty)) + 1/2 * (v({1,2}) - v({2}))
    // phi_2 = 1/2 * (v({2}) - v(empty)) + 1/2 * (v({1,2}) - v({1}))
    let half = r(1, 2);
    let phi_1 = &half * &(v_1.clone() - v_empty.clone()) + &half * &(v_12.clone() - v_2.clone());
    let phi_2 = &half * &(v_2 - v_empty) + &half * &(v_12 - v_1);
    (phi_1, phi_2)
}

#[test]
fn ten_numbered_rows() {
    let root = active_root();
    assert!(
        scan_second_files(&root).is_ok(),
        "no second known-answer file (e.g. autopsy.toml) may exist"
    );

    let opts = ValidationOptions::for_root(&root);
    let (kas, _report) =
        load_and_validate(&root, &opts).expect("N38a-12 loader accepts live known_answers");
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");

    let expected_owners: [(&str, &str, &str); 10] = [
        ("KA-670", "GATE-AUTOPSY-03", "autopsy-planted-single"),
        ("KA-671", "GATE-AUTOPSY-01", "null-fork"),
        ("KA-672", "GATE-AUTOPSY-05", "doubling-map"),
        ("KA-673", "GATE-AUTOPSY-04", "shapley-two-factor"),
        ("KA-674", "GATE-AUTOPSY-04", "shapley-two-factor"),
        ("KA-675", "GATE-AUTOPSY-06", "thermal-regear"),
        ("KA-676", "GATE-AUTOPSY-02", "warm-start-graft"),
        ("KA-677", "GATE-AUTOPSY-07", "eight-tick-trace"),
        ("KA-678", "GATE-AUTOPSY-07", "tolerance-gap"),
        ("KA-679", "GATE-AUTOPSY-03", "threshold-block"),
    ];

    for (id, exp_gate, exp_fixture) in expected_owners {
        let row = kas.get(id);
        assert!(row.is_some(), "missing {id}");
        let row = row.expect("checked row");
        assert!(
            row.section.contains("§27."),
            "{id}: section must cite §27, got `{}`",
            row.section
        );
        assert_eq!(row.owner, exp_gate, "{id}: owner gate mismatch");
        assert!(
            gates.get(&row.owner).is_some(),
            "{id}: owner gate `{}` missing from registries/gates.toml",
            row.owner
        );
        assert_eq!(row.fixture, exp_fixture, "{id}: fixture mismatch");
        assert!(!row.case.trim().is_empty(), "{id}: empty case");
        assert!(
            !matches!(row.tolerance, Tolerance::ToSet),
            "{id}: Autopsy has 0 to-set tolerances"
        );
        assert!(!row.sites.is_empty(), "{id}: sites must be non-empty");
        assert!(
            !row.control.text.trim().is_empty() && !is_no_stated_control(&row.control),
            "{id}: control text must be present"
        );
        assert!(
            row.derivation.starts_with("docs/derivations/") && row.derivation.ends_with(".md"),
            "{id}: derivation path `{}` must sit under docs/derivations/",
            row.derivation
        );
        assert_eq!(row.label, "DESIGN", "{id}: Autopsy rows carry DESIGN label");
    }

    // KA-674 shares fixture `shapley-two-factor` with KA-673 via `same_as`.
    let ka674 = kas.get("KA-674").expect("KA-674");
    assert_eq!(ka674.same_as, "KA-673");

    // Two lane rows must also be present with concrete tolerances, owners and controls.
    let lanes = find_lane_rows(&kas, &ledger);
    assert_eq!(lanes.len(), 2);
    assert_eq!(lanes[0].owner, "GATE-AUTOPSY-09");
    assert_eq!(lanes[0].fixture, "linear-map");
    assert!(matches!(lanes[0].tolerance, Tolerance::Rel(_)));
    assert_eq!(lanes[1].owner, "GATE-AUTOPSY-09");
    assert_eq!(lanes[1].fixture, "upright-pendulum");
    assert!(matches!(lanes[1].tolerance, Tolerance::Exact));
    for row in &lanes {
        assert!(gates.get(&row.owner).is_some());
        assert!(!row.control.text.trim().is_empty() && !is_no_stated_control(&row.control));
        assert_eq!(row.label, "DESIGN");
    }

    // Dated plan-time coverage changes must account for KA-674/KA-676 controls and 2 lane rows.
    let plan_bytes = fs::read(root.join(PLAN_TIME_SEED_FIXTURE_PATH)).expect("read plan seed");
    let plan = KnownAnswers::parse_bytes(&plan_bytes, PLAN_TIME_SEED_FIXTURE_PATH)
        .expect("parse plan seed");
    let cov = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    check_changes_are_dated(&cov, plan.all(), kas.all())
        .expect("coverage_plan_time dated changes must reconcile Autopsy additions");
}

#[test]
fn no_private_file_or_key() {
    let root = active_root();

    // 1. Moving a lane row into a private chapter file `registry/known_answers/autopsy.toml`
    //    must be refused with `ka-second-file`.
    let scratch_file = scratch_dir("private-file");
    stage_registry_tree(&root, &scratch_file);
    let private_path =
        scratch_file.join("crates/frob-conformance/registry/known_answers/autopsy.toml");
    fs::create_dir_all(private_path.parent().expect("parent")).expect("mkdir known_answers");
    fs::write(
        &private_path,
        "schema = \"frob.gauntlet.known-answers/1\"\n",
    )
    .expect("write private file");
    let scan_err = scan_second_files(&scratch_file).expect_err("private autopsy.toml must fail");
    assert_eq!(scan_err.reason, Some(HarnessReason::KaSecondFile));
    let opts = ValidationOptions::for_root(&scratch_file);
    let load_err = load_and_validate(&scratch_file, &opts)
        .expect_err("loader must refuse private autopsy.toml");
    assert_eq!(load_err.reason, Some(HarnessReason::KaSecondFile));

    // 2. Unknown keys `test` and `carried_by` are rejected by the closed schema, while `owner`
    //    is an accepted schema field.
    let raw = fs::read_to_string(root.join(KNOWN_ANSWERS_PATH)).expect("read known_answers.toml");
    let marker = "id = \"KA-670\"\n";
    let pos = raw.find(marker).expect("KA-670 block");
    for bad_key in [
        "test = \"autopsy_planted_single\"\n",
        "carried_by = \"BD-280\"\n",
    ] {
        let mut mutated = String::with_capacity(raw.len() + bad_key.len());
        mutated.push_str(&raw[..pos + marker.len()]);
        mutated.push_str(bad_key);
        mutated.push_str(&raw[pos + marker.len()..]);
        let err = KnownAnswers::parse_bytes(mutated.as_bytes(), KNOWN_ANSWERS_PATH)
            .expect_err("unknown schema key must be refused");
        assert!(
            err.to_string().contains("unknown")
                || err.to_string().contains("test")
                || err.to_string().contains("carried_by"),
            "unexpected schema error for `{bad_key}`: {err}"
        );
    }

    // Confirm `owner` is accepted on the unmodified live registry.
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    assert_eq!(kas.get("KA-670").expect("KA-670").owner, "GATE-AUTOPSY-03");
}

#[test]
fn lane_block_requested() {
    let root = active_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("allocations ledger must validate");

    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N27-KA")
        .expect("N27-KA block request in allocations.toml");
    assert_eq!(blk.count, 2, "N27-KA requests exactly 2 ka numbers");
    assert_eq!(blk.section, "§27.19");
    assert_eq!(blk.milestone.as_deref(), Some("M3"));
    assert_eq!(blk.tags, vec![lane_tag(1), lane_tag(2)]);
    if let (Some(first), Some(last)) = (blk.first, blk.last) {
        assert_eq!(last - first + 1, 2);
    } else {
        assert_eq!(blk.status, BlockStatus::Reserved);
    }
}

#[test]
fn lane_tag_past_due_fails() {
    let root = active_root();
    let mut ledger = AllocationLedger::load(&root).expect("load allocations.toml");

    // Simulate the M3 state after the N27-KA block has been issued: a test name still carrying
    // the provisional tag `lane-1` must fail N38a-40's `provisional-tag-past-due` rule.
    let next_free = ledger
        .blocks
        .iter()
        .filter(|b| b.registry == RegistryKind::Ka)
        .filter_map(|b| b.last)
        .max()
        .unwrap_or(835)
        + 1;
    let blk = ledger
        .blocks
        .iter_mut()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N27-KA")
        .expect("N27-KA block");
    if blk.first.is_none() {
        blk.first = Some(next_free);
        blk.last = Some(next_free + 1);
        blk.status = BlockStatus::Filled;
    }

    let scratch = scratch_dir("lane-past-due");
    stage_registry_tree(&root, &scratch);
    let planted_dir = scratch.join("crates/frob-conformance/tests");
    fs::create_dir_all(&planted_dir).expect("mkdir planted tests");
    let planted_src = ["#[test]\nfn test_", "lane", "_1_left_past_due() {}\n"].concat();
    fs::write(planted_dir.join("planted_lane_tag.rs"), planted_src).expect("write planted test");

    let viols = validate_provisional_tags(&scratch, &ledger, "M3", &[])
        .expect_err("provisional lane tag left in a test name at M3 must fail");
    let expected_tag = lane_tag(1);
    assert!(
        viols.iter().any(|v| {
            v.reason == HarnessReason::ProvisionalTagPastDue
                && v.owner == "N27-KA"
                && v.tag == expected_tag
        }),
        "expected ProvisionalTagPastDue for N27-KA `{expected_tag}`, got {viols:?}"
    );
}

#[test]
fn related_rows_present_under_owners() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");

    // All 8 numbered related rows of N27-KA Part 2 must exist under their owning chapters with
    // truths consistent with the Autopsy spec.
    let expected: [(&str, &str, &[&str]); 8] = [
        ("KA-145", "C-29", &["empty intervention", "bit for bit"]),
        ("KA-146", "C-29", &["(½, ½)", "joint"]),
        ("KA-147", "C-29", &["chaotic: unattributable"]),
        ("KA-148", "C-29", &["90%"]),
        ("KA-716", "§29.", &["bit for bit", "prefix"]),
        ("KA-717", "§29.", &["1"]),
        ("KA-718", "§29.", &["step", "stage"]),
        ("KA-802", "§35.", &["FROB-REF-562"]),
    ];

    for (id, sec_prefix, needles) in expected {
        let row = kas.get(id);
        assert!(row.is_some(), "missing related row {id}");
        let row = row.expect("checked related row");
        assert!(
            row.section.starts_with(sec_prefix),
            "{id}: expected section starting with `{sec_prefix}`, got `{}`",
            row.section
        );
        let truth_repr = format!("{:?}", row.truth.value);
        for needle in needles {
            assert!(
                truth_repr.contains(needle),
                "{id}: truth `{truth_repr}` missing expected clause `{needle}`"
            );
        }
    }

    // Negative control: entering KA-146 a second time in a scratch registry must fail to load.
    let raw = fs::read_to_string(root.join(KNOWN_ANSWERS_PATH)).expect("read known_answers.toml");
    let start = raw
        .find("[[ka]]\nid = \"KA-146\"")
        .expect("KA-146 table start");
    let end = raw[start + 6..]
        .find("\n[[ka]]\n")
        .map(|off| start + 6 + off)
        .unwrap_or(raw.len());
    let dup = format!("{raw}\n{}\n", &raw[start..end]);
    let mut opts = ValidationOptions::for_root(&root);
    opts.check_second_files = false;
    let err = parse_and_validate(dup.as_bytes(), &opts)
        .expect_err("duplicate KA-146 must fail validation");
    assert_eq!(err.reason, Some(HarnessReason::Reused));
}

#[test]
fn derived_values_recompute() {
    // 1. Coalitions & forks: 12 + C(12, 2) = 78; 78 * 8 + 64 + 1 = 689.
    let singles: u64 = 12;
    let pairs: u64 = singles * (singles - 1) / 2;
    assert_eq!(pairs, 66);
    let coalitions = singles + pairs;
    assert_eq!(coalitions, 78);
    let forks = coalitions * 8 + 64 + 1;
    assert_eq!(forks, 689);

    // 2. Exact Shapley powers: 2^5 = 32, 2^10 = 1,024.
    assert_eq!(1_u64 << 5, 32);
    assert_eq!(1_u64 << 10, 1_024);

    // 3. Contrasts net of placebo: 164/200 - 12/200 = 0.76, 38/200 - 12/200 = 0.13.
    let contrast_torque = r(164, 200) - r(12, 200);
    let contrast_friction = r(38, 200) - r(12, 200);
    assert_eq!(contrast_torque, r(76, 100));
    assert_eq!(contrast_friction, r(13, 100));

    // 4. Interaction: 1 - 1 - 3/8 + 1/32 = -11/32.
    let interaction = ri(1) - ri(1) - r(3, 8) + r(2, 64);
    assert_eq!(interaction, r(-11, 32));

    // 5. Three-intervention fork counts: 1 + 64 + 6*8 = 113; + 3*8 = 137.
    let base_three = 1_u64 + 64 + 6 * 8;
    let full_three = base_three + 3 * 8;
    assert_eq!(base_three, 113);
    assert_eq!(full_three, 137);

    // 6. Exponential growth over 80 steps at lambda = 0.16:
    //    e^(12.8) = 3.62e5 (within 1%); 6e-8 * e^(12.8) = 0.0217; 1e-16 * e^(12.8) = 3.6e-11.
    let growth = (0.16_f64 * 80.0_f64).exp();
    let rel_err = (growth - 3.62e5_f64).abs() / 3.62e5_f64;
    assert!(rel_err < 0.01, "e^12.8 = {growth} outside 1% of 3.62e5");
    let f32_roundoff = 6.0e-8_f64 * growth;
    let f64_roundoff = 1.0e-16_f64 * growth;
    assert_eq!(format!("{f32_roundoff:.4}"), "0.0217");
    assert_eq!(format!("{f64_roundoff:.1e}"), "3.6e-11");

    // 7. Snapshot memory footprint: 20 * 8,192 * 35,000 = 5.73e9 bytes.
    let bytes: u64 = 20 * 8_192 * 35_000;
    assert_eq!(bytes, 5_734_400_000);
    assert_eq!(format!("{:.2}", bytes as f64 / 1.0e9), "5.73");

    // 8. Thermal constants and re-run timings (KA-675):
    //    192 * (12/16)^2 = 108 K; 60 * ln(192/102) = 37.951 s;
    //    25 + 108 * (1 - e^(-0.75)) = 81.984 C; forced fork at 36.95 s -> 113.3 C, trips 42.4 s.
    let rise_16 = r(192, 1) * r(12, 16) * r(12, 16);
    assert_eq!(rise_16, ri(108));
    let t_trip_12 = 60.0_f64 * (192.0_f64 / 102.0_f64).ln();
    let peak_16 = 25.0_f64 + 108.0_f64 * (1.0_f64 - (-0.75_f64).exp());
    assert_eq!(format!("{t_trip_12:.3}"), "37.951");
    assert_eq!(format!("{peak_16:.3}"), "81.984");
    assert_eq!(115 - 82, 33);
    assert_eq!(25 + 108, 133);
    let t_at_3695 = 25.0_f64 + 192.0_f64 * (1.0_f64 - (-36.95_f64 / 60.0_f64).exp());
    let t_forced_trip =
        36.95_f64 + 60.0_f64 * ((133.0_f64 - t_at_3695) / (133.0_f64 - 115.0_f64)).ln();
    assert_eq!(format!("{t_at_3695:.1}"), "113.3");
    assert_eq!(format!("{t_forced_trip:.1}"), "42.4");

    // 9. Lip lever sqrt(2*r*h - h^2) for h = 12 mm at r = 60 mm and r = 75 mm.
    let lever_60 = (2.0_f64 * 60.0 * 12.0 - 144.0).sqrt();
    let lever_75 = (2.0_f64 * 75.0 * 12.0 - 144.0).sqrt();
    assert_eq!(format!("{lever_60:.3}"), "36.000");
    assert_eq!(format!("{lever_75:.3}"), "40.694");

    // 10. Single-precision linear map growth over 40 steps: 1.1735^40 ~ 602 (within 1%).
    let lin_growth = 1.1735_f64.powi(40);
    assert!(
        (lin_growth - 602.0).abs() / 602.0 < 0.01,
        "1.1735^40 = {lin_growth} outside 1% of 602"
    );

    // Negative control: editing a derived value by 1 unit in its last printed digit is detected.
    assert_ne!(format!("{t_trip_12:.3}"), "37.952");
    assert_ne!(format!("{peak_16:.3}"), "81.985");
    assert_ne!(format!("{lever_75:.3}"), "40.695");
}

#[test]
fn due_milestones() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");

    for row in all_autopsy_rows(&kas, &ledger) {
        let key = if row.id.is_empty() {
            row.slug.as_str()
        } else {
            row.id.as_str()
        };
        let expected_due = if M2_DUE_IDS.contains(&key) {
            "M2"
        } else {
            "M3"
        };
        assert_eq!(
            row.due, expected_due,
            "{key}: expected due={expected_due}, got `{}`",
            row.due
        );
    }
}

#[test]
fn controls_present() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers");
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    let gates = GateRegistry::load(&root).expect("load gates.toml");

    for row in all_autopsy_rows(&kas, &ledger) {
        let key = if row.id.is_empty() {
            row.slug.as_str()
        } else {
            row.id.as_str()
        };
        assert!(
            !row.control.text.trim().is_empty() && !is_no_stated_control(&row.control),
            "{key}: control text must not be empty or `none stated`"
        );
        assert!(
            !is_boundary_only(&row.control),
            "{key}: stated control must not be flagged boundary-only (BD-025 Rule 5)"
        );
    }

    // Seeding on an isolated scratch tree must accept all 12 Autopsy controls under BD-025.
    let scratch = scratch_dir("controls-seed");
    stage_registry_tree(&root, &scratch);
    let pilots = load_pilots(&scratch).ok();
    let seeded = seed_tree(&scratch, pilots.as_ref()).expect("seed_tree on scratch");
    let ctrl_raw = serialize_controls_file(&seeded.controls);
    validate_controls(&ctrl_raw, CONTROLS_PATH, None, &gates, &scratch)
        .expect("seeded controls including N27-KA rows must pass BD-025 validation");

    // Negative control: deleting KA-674's control text produces a no-stated-control row.
    let mut ka674_mut = kas.get("KA-674").expect("KA-674").control.clone();
    ka674_mut.text = String::new();
    assert!(is_no_stated_control(&ka674_mut));
}

#[test]
fn shapley_rows_exact() {
    // KA-673 joint: v({}) = 0, v({1}) = 0, v({2}) = 0, v({1,2}) = 1 -> (1/2, 1/2).
    let (j1, j2) = shapley_two_player(ri(0), ri(0), ri(0), ri(1));
    assert_eq!((j1.clone(), j2.clone()), (r(1, 2), r(1, 2)));
    assert_eq!(j1 + j2, ri(1));

    // KA-673 alternative: v({}) = 0, v({1}) = 1, v({2}) = 1, v({1,2}) = 1 -> (1/2, 1/2).
    let (a1, a2) = shapley_two_player(ri(0), ri(1), ri(1), ri(1));
    assert_eq!((a1.clone(), a2.clone()), (r(1, 2), r(1, 2)));
    assert_eq!(a1 + a2, ri(1));

    // KA-674 negative Shapley: v({}) = 0, v({1}) = 1, v({2}) = 0, v({1,2}) = 0 -> (1/2, -1/2).
    let (n1, n2) = shapley_two_player(ri(0), ri(1), ri(0), ri(0));
    assert_eq!((n1.clone(), n2.clone()), (r(1, 2), r(-1, 2)));
    assert_eq!(n1.clone() + n2.clone(), ri(0));

    // Negative control (KA-674): clipping negative values to zero returns (1/2, 0) and breaks sum.
    let clipped_n2 = if n2 < ri(0) { ri(0) } else { n2 };
    assert_eq!((n1.clone(), clipped_n2.clone()), (r(1, 2), ri(0)));
    assert_ne!(n1 + clipped_n2, ri(0));
}

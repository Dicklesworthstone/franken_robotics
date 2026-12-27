#![deny(unsafe_code)]

//! Chronicle counterexample registry unit tests (`N29-CX`, Appendix N.26, §29.5–§29.22;
//! `CX-319..=CX-325` + late block `CX-586..=CX-591`, slugs `chron-exchange-heat`,
//! `chron-task-energy`, `chron-penalty-bounce`, `chron-net-bus`, `chron-numerical-failure`,
//! `chron-pin-after-verdict`).
//!
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates tracked files, never deletes files).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_ledger, validate_provisional_tags,
};
use frob_conformance::controls::{CONTROLS_PATH, ControlReason, check_registry};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_FINDINGS_PATH, SEED_MAP_PATH, SeedFindings, SeedMap, join_tree, seed_tree,
    serialize_counterexamples_file, validate_report as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Control, ControlKind, Controls, Counterexamples, KNOWN_ANSWERS_PATH,
    PlanCase,
};

const PLAN_CHRONICLE_IDS: [&str; 7] = [
    "CX-319", "CX-320", "CX-321", "CX-322", "CX-323", "CX-324", "CX-325",
];

const LATE_CHRONICLE_SLUGS: [&str; 6] = [
    "chron-exchange-heat",
    "chron-task-energy",
    "chron-penalty-bounce",
    "chron-net-bus",
    "chron-numerical-failure",
    "chron-pin-after-verdict",
];

/// The controls of a counterexample. One that already stood under a gate keeps that gate as its seed, so the seed map tells.
fn controls_of<'a>(controls: &'a [Control], map: &SeedMap, id: &str) -> Vec<&'a Control> {
    let mapped = map.all();
    let of = |c: &&Control| mapped.iter().any(|e| e.seed == id && e.nc == c.id);
    controls.iter().filter(of).collect()
}

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn workspace_root() -> PathBuf {
    for var in ["FROB_N29_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n29-cx")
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

fn late_chronicle_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N29-CX")
        .expect("N29-CX block in allocations.toml");
    let first = blk.first.expect("N29-CX first issued");
    let last = blk.last.expect("N29-CX last issued");
    assert_eq!(blk.count, 6);
    assert_eq!(last - first + 1, 6);
    (first..=last).map(|n| format!("CX-{n:03}")).collect()
}

fn all_chronicle_ids(root: &Path) -> Vec<String> {
    let mut ids: Vec<String> = PLAN_CHRONICLE_IDS.iter().map(|s| (*s).to_owned()).collect();
    ids.extend(late_chronicle_ids(root));
    ids
}

#[test]
fn registry_chronicle_complete() {
    let root = workspace_root();
    let tmp = scratch_dir("chronicle-complete");
    stage_registry_tree(&root, &tmp);

    let pass1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    let bytes1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls 1");
    let pass2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    let bytes2 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls 2");
    assert!(pass2.is_noop(), "second seed_tree pass must change no byte");
    assert_eq!(bytes1, bytes2);
    assert_eq!(pass1.controls.len(), pass2.controls.len());

    let (controls, _) = Controls::load(&tmp).expect("load seeded controls.toml");
    let (seed_map, _) = SeedMap::load(&tmp).expect("load seeded seed_map.toml");
    let seed_entries = seed_map.all();
    let gates = GateRegistry::load(&tmp).expect("load gates.toml");
    let (findings, _) = SeedFindings::load(&tmp).expect("load seed_findings.toml");

    let chron_ids = all_chronicle_ids(&tmp);
    let chron_set: BTreeSet<&str> = chron_ids.iter().map(String::as_str).collect();
    let mut total_chron_controls = 0usize;
    for id in &chron_ids {
        let matched = controls_of(controls.all(), &seed_map, id);
        let expected_n = if id == &chron_ids[11] { 2 } else { 1 }; // C5 has 2 plants
        assert_eq!(
            matched.len(),
            expected_n,
            "expected {expected_n} seeded control(s) for {id}"
        );
        for c in matched {
            total_chron_controls += 1;
            assert!(!c.target.trim().is_empty(), "{}: empty target", c.id);
            assert!(!c.expect.trim().is_empty(), "{}: empty expect", c.id);
            for gid in &c.gate {
                assert!(
                    gates.is_control_target(gid),
                    "{}: unknown gate `{gid}`",
                    c.id
                );
            }
            // Plant id in seed_map has `<carrier>:<name>` form; suffix equals feature/fixture.
            let mapped = seed_entries
                .iter()
                .find(|e| e.seed == *id && e.nc == c.id)
                .unwrap_or_else(|| panic!("{}: missing seed_map entry for {id}", c.id));
            let suffix = mapped
                .plant
                .split_once(':')
                .unwrap_or_else(|| panic!("{}: plant `{}` missing colon", c.id, mapped.plant))
                .1;
            if c.kind == ControlKind::Mutation {
                assert_eq!(
                    c.feature.as_deref(),
                    Some(suffix),
                    "{}: feature mismatch",
                    c.id
                );
            } else {
                assert_eq!(
                    c.fixture.as_deref(),
                    Some(suffix),
                    "{}: fixture mismatch",
                    c.id
                );
            }
        }
    }
    assert_eq!(
        total_chron_controls, 14,
        "13 Chronicle entries (C5 with 2 plants) must seed 14 controls"
    );

    // No Chronicle entry may appear in seed_findings.toml.
    let chron_findings: Vec<_> = findings
        .findings
        .iter()
        .filter(|f| chron_set.contains(f.entry.as_str()))
        .collect();
    assert!(
        chron_findings.is_empty(),
        "Chronicle entries must resolve to gates without findings: {chron_findings:?}"
    );

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join findings: {:?}", join.findings);

    // Planted failure 1: Chronicle entry without a gate lands in seed_findings.toml.
    let tmp_nogate = scratch_dir("chronicle-no-gate");
    stage_registry_tree(&root, &tmp_nogate);
    let (cxs, _) = Counterexamples::load(&tmp_nogate).expect("load cxs");
    let mut bad_cxs = cxs.all().to_vec();
    let r319 = bad_cxs
        .iter_mut()
        .find(|r| r.id == "CX-319")
        .expect("CX-319");
    r319.rule_ids = vec!["§29.99".to_owned()];
    r319.plant[0].gates = None;
    fs::write(
        tmp_nogate.join(COUNTEREXAMPLES_PATH),
        serialize_counterexamples_file(&bad_cxs),
    )
    .expect("write no-gate cxs");
    seed_tree(&tmp_nogate, None).expect("seed_tree no-gate");
    let (bad_findings, _) = SeedFindings::load(&tmp_nogate).expect("load no-gate findings");
    assert!(
        bad_findings.findings.iter().any(|f| f.entry == "CX-319"),
        "entry without a gate must be caught in seed_findings.toml"
    );

    // Planted failure 2: Chronicle gate claiming pass without any control fails `check_registry`.
    let gate_no_ctrl = r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-CHRON-07"
claim = "known-answer"
claim_id = "GATE-CHRON-07"
section = "29.20"
threshold = "Sampling and histograms"
milestone = "M2"
tier = ["G1:host"]
controls = []

[[gate.part]]
milestone = "M2"
status = "pass"
measured = "ok"
evidence = ["test:chron"]
recorded = { date = "2026-12-18", session = "s1", implemented_by = "N29a-13" }
"#;
    let g_reg = GateRegistry::parse_str(gate_no_ctrl, GATES_PATH).expect("parse gate");
    let empty_ctrls = Controls::parse_str("schema = \"frob.gauntlet.controls/1\"\n", CONTROLS_PATH)
        .expect("parse empty controls");
    let check_rep = check_registry(&g_reg, &empty_ctrls);
    assert!(
        check_rep
            .findings
            .iter()
            .any(|f| f.reason == ControlReason::NoControl && f.record == "GATE-CHRON-07"),
        "gate without a control must fail check_registry with NoControl, got {:?}",
        check_rep.findings
    );
}

#[test]
fn chronicle_entries_schema() {
    let root = workspace_root();
    let (cxs, found) = Counterexamples::load(&root).expect("load counterexamples.toml");
    assert!(found);

    let rep = validate_cx(&cxs, &CxValidationOptions::for_root(&root));
    assert!(rep.is_ok(), "validation errors: {:?}", rep.errors);
    let ch = rep
        .chapters
        .iter()
        .find(|c| c.bead == "N29-CX")
        .expect("N29-CX chapter");
    assert_eq!(ch.present, 7);
    assert_eq!(ch.expected, 7);

    let chron_ids = all_chronicle_ids(&root);
    assert_eq!(chron_ids.len(), 13);
    for id in &chron_ids {
        let row = cxs.get(id).unwrap_or_else(|| panic!("missing {id}"));
        assert!(!row.plant.is_empty(), "{id}: empty plant");
        assert!(row.numeric, "{id}: expected numeric = true");
    }

    // CX-322 leaves obligations (plan_case=words, numeric=true, case_supplied_by non-empty).
    let cx322 = cxs.get("CX-322").expect("CX-322");
    assert_eq!(cx322.plan_case, PlanCase::Words);
    assert!(cx322.numeric);
    assert!(!cx322.case_supplied_by.trim().is_empty());

    // C5 (`chron-numerical-failure`) has same_as = "CX-150" and two plants.
    let c5 = cxs
        .all()
        .iter()
        .find(|r| r.slug.as_deref() == Some("chron-numerical-failure"))
        .expect("C5 chron-numerical-failure");
    assert_eq!(c5.same_as, "CX-150");
    assert_eq!(c5.plant.len(), 2);

    // Retired spelling `control_kind = "mutant"` is rejected by parser.
    let bad_toml = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-319"
shortcut = "sketch"
case = "1,2,3"
numeric = true
plan_case = "numbers"
rule = "integer histograms"
rule_ids = ["GATE-CHRON-07"]
defined_in = "§29.8"
label = "DESIGN"
control_kind = "mutant"
plant = "N29a-13:mutant-chron-order-sketch"
"#;
    let err = Counterexamples::parse_str(bad_toml, COUNTEREXAMPLES_PATH)
        .expect_err("retired spelling control_kind = \"mutant\" must be rejected");
    assert!(
        err.to_string().contains("mutant") || err.to_string().contains("unknown"),
        "unexpected error: {err}"
    );
}

#[test]
fn chronicle_tags_mapped() {
    let root = workspace_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("allocations.toml valid");
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");

    let late_ids = late_chronicle_ids(&root);
    for (id, slug) in late_ids.iter().zip(LATE_CHRONICLE_SLUGS) {
        let row = cxs.get(id).unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(row.slug.as_deref(), Some(slug));
    }
    validate_provisional_tags(&root, &ledger, "M1", &[])
        .unwrap_or_else(|e| panic!("live provisional tag check failed: {e:?}"));

    // Scratch test naming a provisional tag at M1 fails provisional-tag-past-due.
    let tmp = scratch_dir("chronicle-tag-leak");
    stage_registry_tree(&root, &tmp);
    let leak = tmp.join("crates/frob-conformance/tests/planted_chron_tag.rs");
    fs::create_dir_all(leak.parent().expect("tests parent")).expect("mkdir tests");
    fs::write(&leak, "#[test]\nfn chron_exchange_heat() {}\n").expect("write tag leak");
    let violations = validate_provisional_tags(&tmp, &ledger, "M1", &[]).expect_err(
        "provisional tag `chron-exchange-heat` in test fn name must fail provisional-tag-past-due",
    );
    assert!(
        violations.iter().any(|v| {
            v.file.ends_with("planted_chron_tag.rs")
                && v.field == "fn chron_exchange_heat"
                && v.tag == "chron-exchange-heat"
        }),
        "expected planted_chron_tag.rs violation for chron-exchange-heat, got {violations:?}"
    );
}

#[test]
fn cx319_compactor() {
    // Capacity-2 compactor keeping lower of each sorted pair:
    let compact = |stream: [i64; 3]| -> (i64, i64) {
        let mut buf = [stream[0], stream[1]];
        buf.sort_unstable();
        let promoted = buf[0]; // weight 2
        let rem = stream[2]; // weight 1
        // Weighted median of {promoted (w=2), rem (w=1)} is always promoted.
        (promoted, rem)
    };
    let (med_asc, _) = compact([1, 2, 3]);
    let (med_desc, _) = compact([3, 2, 1]);
    assert_eq!(med_asc, 1);
    assert_eq!(med_desc, 2);
    // Integer histogram counts are [1, 1, 1] in both orders.
    let mut h_asc = [0_u64; 3];
    let mut h_desc = [0_u64; 3];
    for x in [1usize, 2, 3] {
        h_asc[x - 1] += 1;
    }
    for x in [3usize, 2, 1] {
        h_desc[x - 1] += 1;
    }
    assert_eq!(h_asc, [1, 1, 1]);
    assert_eq!(h_desc, [1, 1, 1]);
}

#[test]
fn cx320_midpoint_reports_5() {
    // Traces differ at ticks 1 and 5, agree at 0, 2, 3, 4.
    let differs = [false, true, false, false, false, true];
    let mut lo = 0usize;
    let mut hi = differs.len();
    while lo < hi {
        let mid = lo.midpoint(hi);
        if differs[mid] {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    assert_eq!(
        lo, 5,
        "pointwise midpoint probe at tick 3 goes right to tick 5"
    );
    // Chained prefix digest differs from tick 1 onward.
    let prefix_differs = [false, true, true, true, true, true];
    let first = prefix_differs.iter().position(|&d| d).expect("first diff");
    assert_eq!(first, 1);
}

#[test]
fn cx322_sum_5_mean_0_005() {
    let ticks = 1_000_u64;
    let count = 10_u64;
    let impulse = 0.5_f64;
    let sum = (count as f64) * impulse;
    let mean = sum / (ticks as f64);
    assert!((sum - 5.0).abs() < 1e-12);
    assert!((mean - 0.005).abs() < 1e-12);
    assert!((sum / mean - 1_000.0).abs() < 1e-9);
}

#[test]
fn cx324_chosen_audit_bias() {
    let y = [1.0_f64, 1.0, 0.0, 0.0];
    let pred = [0.5_f64; 4];
    let audit = [0.0_f64, 0.0, 1.0, 1.0]; // adversary audits only the two failures
    let p_claimed = 0.5_f64;
    let z: Vec<f64> = (0..4)
        .map(|i| pred[i] + (audit[i] / p_claimed) * (y[i] - pred[i]))
        .collect();
    assert_eq!(z, vec![0.5, 0.5, -0.5, -0.5]);
    let est: f64 = z.iter().sum::<f64>() / 4.0;
    let truth: f64 = y.iter().sum::<f64>() / 4.0;
    assert!((est - 0.0).abs() < 1e-12);
    assert!((truth - 0.5).abs() < 1e-12);
}

#[test]
fn c1_resting_block_rates() {
    let m = 1.0_f64;
    let g = 8.0_f64;
    let rate = |hz: f64| 0.5 * m * (g / hz).powi(2) * hz;
    assert!((rate(32.0) - 1.0).abs() < 1e-12);
    assert!((rate(64.0) - 0.5).abs() < 1e-12);
}

#[test]
fn c2_two_figures() {
    let cond_a = 10.0_f64 / 1.0;
    let total_a = (10.0_f64 + 20.0) / 1.0;
    let cond_b = (12.0_f64 + 12.0) / 2.0;
    let total_b = (12.0_f64 + 12.0) / 2.0;
    assert_eq!(cond_a, 10.0);
    assert_eq!(total_a, 30.0);
    assert_eq!(cond_b, 12.0);
    assert_eq!(total_b, 12.0);
    assert!(cond_a < cond_b && total_a > total_b);
}

#[test]
fn c3_one_step_gain() {
    let omega = (1.0e6_f64 / 1.0_f64).sqrt();
    let wh = omega * 0.002;
    let gain = -1.0 + wh * wh;
    assert!((wh - 2.0).abs() < 1e-12);
    assert!((gain - 3.0).abs() < 1e-12);
}

#[test]
fn c4_split() {
    let draw = 10.0_f64 * 0.5;
    let regen = 10.0_f64 * 0.5;
    let net = draw - regen;
    assert_eq!(draw, 5.0);
    assert_eq!(regen, 5.0);
    assert_eq!(net, 0.0);
}

#[test]
fn c5_bounds() {
    let successes = 2.0_f64;
    let unresolved = 98.0_f64;
    let total = successes + unresolved;
    let lo = successes / total;
    let hi = (successes + unresolved) / total;
    assert!((lo - 0.02).abs() < 1e-12);
    assert!((hi - 1.00).abs() < 1e-12);
}

#[test]
fn cx147_cited() {
    let v = 0.001_f64 / 0.002;
    let e = 0.5 * 1.0 * v * v;
    assert!((v - 0.5).abs() < 1e-12);
    assert!((e - 0.125).abs() < 1e-12);
}

#[test]
fn cx346_cited() {
    let mut rows = vec![10_i64, 20, 30, 40];
    rows.push(15);
    rows.sort_unstable();
    assert_eq!(&rows[2..4], &[20, 30]);
}

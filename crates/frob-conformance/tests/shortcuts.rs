#![deny(unsafe_code)]

//! The twelve decision shortcuts of §25.4.7 (`N25a-08`): every truth evaluator returns the stated
//! value, every shortcut a different one, and every catalogue entry names a plant that runs.
//!
//! Reads the committed fixtures and registries; seeding runs on a scratch copy.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::control_runner::{ControlEval, expect_matches};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::seed_tree;
use frob_conformance::fixtures::shortcuts::{
    Checked, Outcome, ROW_10_PENDING, ROWS, Shortcut, check, count_stance_grid, load, plant,
    row_of_target, self_test, truth_03, truth_06, truth_07, truth_12,
};
use frob_conformance::pilots::stance::{self, StanceWrench};
use frob_core::json::{Limits, admit};
use frob_core::registry::toml;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Control, ControlState, Controls, Counterexamples,
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn row(cx: &str) -> &'static Shortcut {
    ROWS.iter().find(|row| row.cx == cx).expect("known row")
}

fn stated(cx: &str) -> Checked {
    load(&root(), row(cx)).expect("the committed fixture loads")
}

fn exact(answer: &Outcome, key: &str) -> Rat {
    let value = answer.value(key);
    let (n, d) = value.split_once('/').unwrap_or((value, "1"));
    r(
        n.parse().expect("a numerator"),
        d.parse().expect("a denominator"),
    )
}

fn count(answer: &Outcome, key: &str) -> usize {
    answer.value(key).parse().expect("a count")
}

/// Run `eval` on a one-off case.
fn on(eval: fn(&frob_core::json::Json<'_>) -> Result<Outcome, String>, case: &str) -> Outcome {
    let doc = admit(case.as_bytes(), &Limits::default()).expect("valid JSON");
    eval(doc.root()).expect("a well-formed case")
}

/// CX-270, KA-627.
#[test]
fn row01_midpoint_needs_841_over_800() {
    let c = stated("CX-270");
    assert_eq!(c.truth.verdict, "infeasible");
    assert_eq!(exact(&c.truth, "midpoint_e"), r(9, 20));
    assert_eq!(exact(&c.truth, "midpoint_w_n"), r(29, 20));
    assert_eq!(exact(&c.truth, "positive_pair_n"), r(841, 800));
    assert_eq!(exact(&c.truth, "pair_cap_n"), ri(1));
    // Both ends need 19/20 N, so interpolation gives 19/20 N as well.
    assert_eq!(c.shortcut.verdict, "feasible");
    assert_eq!(exact(&c.shortcut, "positive_pair_n"), r(19, 20));
}

/// CX-271, KA-644.
#[test]
fn row02_pairs_meet_triple_empty() {
    let c = stated("CX-271");
    assert_eq!(c.truth.verdict, "no shared command");
    assert_eq!(count(&c.truth, "compatible_pairs"), 3);
    assert_eq!(count(&c.truth, "labels_needed"), 2);
    assert_eq!(exact(&c.truth, "others_need_sum"), r(4, 3));
    assert_eq!(exact(&c.truth, "last_allows_sum"), ri(1));
    assert_eq!(count(&c.shortcut, "labels_needed"), 1);
}

/// CX-272, KA-628.
#[test]
fn row03_per_build_full_shared_empty() {
    let c = stated("CX-272");
    assert_eq!(c.truth.verdict, "no shared command");
    assert_eq!(exact(&c.truth, "needs_at_least"), ri(2));
    assert_eq!(exact(&c.truth, "allows_at_most"), r(5, 8));
    assert_eq!(c.shortcut.verdict, "shared command exists");
    assert_eq!(exact(&c.shortcut, "commands_from"), r(1, 2));
    assert_eq!(exact(&c.shortcut, "commands_to"), ri(2));
    // The evaluator is not a constant: one build has a shared command.
    let one =
        r#"{"gain":["1","1"],"command":["0","2"],"offset":["0","1/4"],"target":["3/4","5/4"]}"#;
    assert_eq!(on(truth_03, one).verdict, "shared command exists");
}

/// CX-273, KA-626.
#[test]
fn row04_passive_exceeds_rating_by_15() {
    let c = stated("CX-273");
    let forces = |a: &Outcome| ["f_pp_n", "f_pm_n", "f_mp_n", "f_mm_n"].map(|k| exact(a, k));
    assert_eq!(c.truth.verdict, "rejected");
    assert_eq!(forces(&c.truth), [175, 115, 85, 25].map(ri));
    assert_eq!(c.shortcut.verdict, "admitted");
    assert_eq!(forces(&c.shortcut), [155, 135, 105, 5].map(ri));
    let peak = forces(&c.truth).into_iter().max().expect("four forces");
    assert_eq!(&peak - &ri(160), ri(15));
}

/// CX-274, KA-625: the recount of the plan-time pilot's stance grid.
#[test]
fn row05_screen_false_accepts_1596() {
    let bytes = fs::read(root().join(row("CX-274").path())).expect("row 5 fixture");
    let doc = admit(&bytes, &Limits::default()).expect("valid JSON");
    let c = count_stance_grid(doc.root().get("case").expect("case")).expect("the stance grid");
    assert_eq!(c.bodies, 2_304);
    assert_eq!(c.covered, 114);
    assert_eq!(c.screen_accepts, 1_710);
    assert_eq!(c.false_accepts.len(), 1_596);

    // The first case with every foot rated: f++ must be at least 180 N and at most 80 N.
    let first = c
        .false_accepts
        .iter()
        .find(|b| b.capacities.iter().all(|cap| cap.is_positive()))
        .expect("a false accept with four rated feet");
    assert_eq!(
        *first,
        stance::StanceDesign::from_ints(2, 2, [80, 80, 80, 160])
    );
    let (least, most) = stance::interval_bounds(first, &StanceWrench::from_ints(400, 60, 30));
    assert_eq!(
        (least.to_string(), most.to_string()),
        ("180".into(), "80".into())
    );

    let stated = stated("CX-274");
    assert_eq!(count(&stated.truth, "covered"), c.covered);
    assert_eq!(count(&stated.shortcut, "covered"), c.screen_accepts);
}

/// CX-275.
#[test]
fn row06_straddling_cell_not_excluded() {
    let c = stated("CX-275");
    assert_eq!(c.truth.verdict, "unresolved");
    assert_eq!(count(&c.truth, "failing_samples"), 3);
    assert_eq!(exact(&c.truth, "feasible_at_v_per_m"), ri(4));
    assert_eq!(count(&c.truth, "docking_unresolved"), 9);
    // KA-501: 217 of the 561 docking cells fail, 9 of them on the boundary.
    assert_eq!(c.shortcut.verdict, "excluded");
    assert_eq!(count(&c.shortcut, "docking_excluded"), 217);
    assert_eq!(count(&c.truth, "docking_excluded"), 217 - 9);

    // A cell that starts beyond the boundary at 14/3 has no feasible end, so it does not straddle.
    let text = fs::read_to_string(root().join(row("CX-275").path())).expect("row 6 fixture");
    let doc = admit(text.as_bytes(), &Limits::default()).expect("valid JSON");
    assert!(truth_06(doc.root().get("case").expect("case")).is_ok());
    let beyond = text.replacen("\"4\",", "\"5\",", 1);
    assert_ne!(beyond, text);
    let doc = admit(beyond.as_bytes(), &Limits::default()).expect("valid JSON");
    assert!(truth_06(doc.root().get("case").expect("case")).is_err());
}

/// CX-276, KA-631.
#[test]
fn row07_joint_law_18_19_361() {
    let c = stated("CX-276");
    assert_eq!(c.truth.verdict, "joint law required");
    assert_eq!(exact(&c.truth, "rate_if_failures_differ"), r(18, 20));
    assert_eq!(exact(&c.truth, "rate_if_failures_coincide"), r(19, 20));
    assert_eq!(exact(&c.truth, "rate_if_independent"), r(361, 400));
    assert_eq!(exact(&c.shortcut, "rate"), r(361, 400));
    // Two failing worlds per stage in ten: from 6/10 (disjoint) to 8/10 (the same two).
    let ten = on(truth_07, r#"{"worlds":"10","failing_per_stage":"2"}"#);
    assert_eq!(exact(&ten, "rate_if_failures_differ"), r(6, 10));
    assert_eq!(exact(&ten, "rate_if_failures_coincide"), r(8, 10));
}

/// CX-277, KA-641.
#[test]
fn row08_projections_hide_unreachable_pair() {
    let c = stated("CX-277");
    assert_eq!(c.truth.value("set_a_b"), "00 01 11");
    assert_eq!(c.shortcut.value("set_a_b"), "00 01 10 11");
    assert_eq!(exact(&c.truth, "b_alone_from"), r(2, 5));
    assert_eq!(exact(&c.truth, "b_alone_below"), r(3, 5));
}

/// CX-278, KA-643.
#[test]
fn row09_bus_zero_then_two_schedules() {
    let c = stated("CX-278");
    assert_eq!(count(&c.truth, "schedules_first_deadline"), 0);
    assert_eq!(count(&c.truth, "schedules_second_deadline"), 2);
    assert_eq!(count(&c.shortcut, "schedules_second_deadline"), 0);
}

/// CX-279, KA-639: the fixture states the pilot's counts; the evaluator arrives with the four pad
/// laws of N25c-13.
#[test]
fn row10_probe_counts() {
    let c = stated("CX-279");
    assert_eq!(count(&c.truth, "admitted_right"), 675);
    assert_eq!(count(&c.truth, "admitted_cases"), 675);
    assert_eq!(count(&c.truth, "withheld_right"), 0);
    assert_eq!(count(&c.truth, "withheld_cases"), 225);
    assert!(row("CX-279").evaluators.is_none());
}

/// CX-280, KA-654: the sign of (B - A) x (O4 - A) differs between the poses.
#[test]
fn row11_two_circuits() {
    let c = stated("CX-280");
    assert_eq!(c.truth.verdict, "two circuits");
    assert_eq!(exact(&c.truth, "orientation_first"), ri(-1));
    assert_eq!(exact(&c.truth, "orientation_second"), ri(1));
    assert_eq!(count(&c.shortcut, "roots_accepted"), 2);
}

/// CX-281, KA-651.
#[test]
fn row12_negative_x_unreachable() {
    let c = stated("CX-281");
    assert_eq!(c.truth.verdict, "unreachable");
    assert_eq!(count(&c.truth, "bracket_rank"), 1);
    assert_eq!(c.shortcut.verdict, "reachable");
    let both = r#"{"input_field":"1","input_range":["-1","1"],"from":"0","to":"-1"}"#;
    assert_eq!(on(truth_12, both).verdict, "reachable");
}

#[test]
fn every_shortcut_differs_from_truth() {
    let files: BTreeSet<String> = fs::read_dir(root().join("tests/fixtures/mission/shortcuts"))
        .expect("fixture directory")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    let expected: BTreeSet<String> = ROWS.iter().map(|row| format!("{}.json", row.id)).collect();
    assert_eq!(files, expected);
    for row in &ROWS {
        let c = load(&root(), row).unwrap_or_else(|why| panic!("{why}"));
        assert_ne!(c.truth, c.shortcut, "{}", row.id);
        assert_eq!(row.evaluators.is_none(), row.cx == "CX-279", "{}", row.id);
    }
}

/// Changing a number breaks the digest; changing a stated answer is caught without it.
#[test]
fn fixture_digest_change_fails_self_test() {
    for row in &ROWS {
        let text = fs::read_to_string(root().join(row.path())).expect("fixture");
        assert!(check(row, text.as_bytes()).is_ok(), "{}", row.id);
        for section in ["\"case\"", "\"truth\"", "\"answer\""] {
            let start = text.find(section).expect("section") + section.len();
            let at = start
                + text[start..]
                    .find(|c: char| c.is_ascii_digit())
                    .expect("a number in the section");
            let digit = text.as_bytes()[at];
            let changed = if digit == b'7' { '3' } else { '7' };
            let edited = format!("{}{changed}{}", &text[..at], &text[at + 1..]);
            let why = check(row, edited.as_bytes()).expect_err("an edited number must fail");
            assert!(why.contains("digest"), "{}: {why}", row.id);
            if section != "\"case\"" && row.evaluators.is_some() {
                self_test(row, edited.as_bytes()).expect_err("the evaluators must disagree");
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The catalogue and its seeded controls
// ---------------------------------------------------------------------------

/// Copy the registries to a scratch root, with `edit` applied to the counterexample catalogue.
fn scratch(tag: &str, edit: impl Fn(String) -> String) -> PathBuf {
    let (src, base) = (
        root(),
        env::var_os("BIG_SCRATCH").map_or_else(env::temp_dir, PathBuf::from),
    );
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dst = base
        .join("frob-n25a-08")
        .join(format!("{tag}-{}-{nanos}", std::process::id()));
    for dir in ["registries", "crates/frob-conformance/registry"] {
        fs::create_dir_all(dst.join(dir)).expect("mkdir");
        for entry in fs::read_dir(src.join(dir)).expect("registry dir") {
            let from = entry.expect("entry").path();
            if from.is_file() {
                fs::copy(&from, dst.join(dir).join(from.file_name().expect("name"))).expect("copy");
            }
        }
    }
    for file in ["franken-stack.lock", "Cargo.toml"] {
        fs::copy(src.join(file), dst.join(file)).expect("copy");
    }
    for dir in ["docs", "receipts", "fixtures", "tests"] {
        if src.join(dir).is_dir() {
            std::os::unix::fs::symlink(src.join(dir), dst.join(dir)).expect("symlink");
        }
    }
    let catalogue = dst.join(COUNTEREXAMPLES_PATH);
    let text = fs::read_to_string(&catalogue).expect("catalogue");
    fs::write(&catalogue, edit(text)).expect("write scratch catalogue");
    dst
}

/// Each entry names its plant: this module's, or N25a-11's mutation for CX-276.
fn catalogue_gaps(at: &Path) -> Vec<String> {
    let (cxs, _) = Counterexamples::load(at).expect("load counterexamples.toml");
    let mut gaps = Vec::new();
    for row in &ROWS {
        let number = &row.id[..2];
        let (plant_id, target) = if row.cx == "CX-276" {
            ("N25a-11:cx-276".to_owned(), None)
        } else {
            (
                format!("N25a-08:shortcut_{number}"),
                Some(format!(
                    "frob_conformance::fixtures::shortcuts::shortcut_{number}"
                )),
            )
        };
        let named = cxs.get(row.cx).is_some_and(|cx| {
            cx.plant
                .iter()
                .any(|p| p.id == plant_id && (target.is_none() || p.target == target))
        });
        if !named {
            gaps.push(row.cx.to_owned());
        }
    }
    gaps
}

fn seeded(at: &Path) -> Controls {
    seed_tree(at, None).expect("seed the scratch tree");
    Controls::load(at).expect("load seeded controls").0
}

fn only<'a>(controls: &'a Controls, cx: &str) -> &'a Control {
    let mut hits = controls.all().iter().filter(|c| c.seed == cx);
    let first = hits.next().expect(cx);
    assert!(hits.next().is_none(), "{cx} has more than one control");
    first
}

#[test]
fn every_row_has_a_control() {
    assert_eq!(catalogue_gaps(&root()), Vec::<String>::new());
    let tree = scratch("controls", |text| text);
    let controls = seeded(&tree);
    for row in &ROWS {
        let ctrl = only(&controls, row.cx);
        for gate in ["GATE-AUGUR-01", row.mechanism_gate] {
            assert!(ctrl.gate.iter().any(|g| g == gate), "{}: {gate}", row.cx);
        }
        if row.cx == "CX-276" {
            assert_eq!(ctrl.feature.as_deref(), Some("cx-276"));
            continue;
        }
        assert_eq!(row_of_target(&ctrl.target).map(|r| r.cx), Some(row.cx));
        match plant(ctrl, &root()).expect("a target of this module") {
            // Caught, and for the reason the catalogue gives.
            ControlEval::Failed { observed } => {
                assert!(
                    expect_matches(&ctrl.expect, &observed),
                    "{}: `{observed}` is not `{}`",
                    row.cx,
                    ctrl.expect
                );
            }
            // Never counted: row 10 waits for the pad laws, row 3 for the refusals it expects.
            ControlEval::Stale { detail } => match row.cx {
                "CX-279" => assert_eq!(detail, ROW_10_PENDING),
                "CX-272" => assert!(detail.contains("BD-131"), "{detail}"),
                cx => panic!("{cx} is stale: {detail}"),
            },
            _ => panic!("{}: the planted shortcut was not caught", row.cx),
        }
    }

    let without = scratch("no-plant", |text| {
        let edited = text.replacen("N25a-08:shortcut_08", "N25a-08:none", 1);
        assert_ne!(edited, text);
        edited
    });
    assert_eq!(catalogue_gaps(&without), ["CX-277"]);
}

#[test]
fn no_private_control_rows() {
    let text = fs::read_to_string(root().join(CONTROLS_PATH)).expect("controls.toml");
    let doc = toml::parse(text.as_bytes()).expect("valid TOML");
    let rows = doc
        .get("control")
        .and_then(|v| v.as_array())
        .expect("control rows");
    for item in rows {
        let row = item.value.as_table().expect("a control table");
        for field in ["cx", "ka", "planted_defect", "expected_catch"] {
            assert!(row.get(field).is_none(), "private field `{field}`");
        }
        let seed = row.get("seed").and_then(|v| v.as_str()).unwrap_or_default();
        assert!(!seed.starts_with("N25a-08"), "a control row of this Bead");
    }
}

/// CX-274 is an obligation until a session that did not write these evaluators records a receipt.
/// Once it does, the receipt must hold this battery's counts.
#[test]
fn fact_rerun_recorded_cx274() {
    let (cxs, _) = Counterexamples::load(&root()).expect("load counterexamples.toml");
    let cx = cxs.get("CX-274").expect("CX-274");
    if cx.rerun == Some(true) {
        let hash = cx.rerun_receipt.trim_start_matches("blake3:");
        let receipt = fs::read_to_string(root().join(format!("receipts/gauntlet/{hash}.json")))
            .expect("the receipt named by CX-274");
        for part in [
            "KA-625",
            "bodies=2304",
            "covered=114",
            "screen_false_accepts=1596",
        ] {
            assert!(receipt.contains(part), "the receipt lacks `{part}`");
        }
        return;
    }
    assert!(cx.rerun_receipt.is_empty());
    let controls = seeded(&scratch("rerun", |text| text));
    assert_eq!(only(&controls, "CX-274").state, ControlState::Obligation);
}

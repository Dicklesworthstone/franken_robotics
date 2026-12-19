#![deny(unsafe_code)]

//! Negative-control rule enforcement, boundary-row mutation replacements, first-15
//! alternate dispositions, and per-chapter control obligations burn-down (`N38b-28`,
//! `OPEN-GAUNT-3`, §38.16, §38.6 rule 3, §38.11 rule 3, Appendix M.1, M.37,
//! `GATE-GAUNT-01`, `GATE-GAUNT-02`).
//!
//! Run unit tests:
//!   `cargo test -p frob-conformance --test control_obligations`
//! Honors `FROB_COVERAGE_ROOT` / `FROB_CONFORMANCE_ROOT` for isolated scratch copies.
//! Never mutates the live checkout or deletes files/directories (AGENTS.md Rule 6).

use std::env;
use std::fs;
use std::io::{self, Write as _};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_cert::rational::Rational as Q;
use frob_conformance::control_runner::{
    ControlRunnerConfig, ControlStatus, run_controls_for_gate_default,
};
use frob_conformance::controls::{
    CONTROLS_PATH, ControlReason, PlantedNumericObservation, check_gate_row_has_registered_control,
    check_planted_value_against_row, check_registry, control_passes_loader_rule,
    load_and_validate as load_and_validate_controls, load_and_validate_with_known_answers,
    parse_exact_rational, parse_planted_numeric_observation, serialize_controls_file,
};
use frob_conformance::controls_print::{self, CONTROL_HISTORY_PATH, CONTROLS_PRINTOUT_PATH};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{
    BOUNDARY_REPLACEMENT_ROWS, ControlObligationsPlanTime, CoveragePlanTime,
    PLAN_TIME_CONTROL_OBLIGATION_CHAPTER_COUNTS, STANDARD_GRAVITY_M_S2, ValidationOptions,
    check_printouts_match, compute_obligations_report_with_controls, coverage_workspace_root,
    film_h_max_mm, is_boundary_only, load_and_validate, load_plan_time_seed,
    verify_boundary_replacements_in_registries, verify_plan_time_list_matches_registry,
    zero_failure_approx_floor_episodes, zero_failure_exact_episodes,
};
use frob_conformance::pilots::stance;
use frob_conformance::register::print::{self as reg_print, RUBRIC_STATUS_PATH};
use frob_conformance::tiers::Milestone;
use frob_core::registry::toml::Value;
use frob_core::testkit::registry::{
    Control, ControlCell, ControlKind, ControlState, Controls, KNOWN_ANSWERS_PATH, KnownAnswers,
    Row, Safe, Tolerance, Truth,
};

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

fn scratch_workspace_with_ka(label: &str, ka_toml: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let seq = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = base.join(format!("frob-n38b28-{label}-{}-{seq}", std::process::id()));
    let ka_path = dir.join(KNOWN_ANSWERS_PATH);
    fs::create_dir_all(ka_path.parent().expect("ka parent")).expect("create scratch ka dir");
    fs::write(&ka_path, ka_toml).expect("write scratch known_answers.toml");
    dir
}

fn root_dir() -> PathBuf {
    coverage_workspace_root()
}

fn synthetic_numeric_row(
    id: &str,
    truth_value: Value,
    tolerance: Tolerance,
    safe: Option<Safe>,
) -> Row {
    Row {
        id: id.to_owned(),
        section: "§2".to_owned(),
        owner: "GATE-GAUNT-02".to_owned(),
        fixture: format!("synthetic-{}", id.to_ascii_lowercase()),
        same_as: String::new(),
        case: format!("synthetic rule-3 check for {id}"),
        truth: Truth {
            kind: "exact".to_owned(),
            value: truth_value,
        },
        tolerance,
        tier: "G0".to_owned(),
        sites: vec!["host".to_owned()],
        control: ControlCell {
            text: "synthetic control".to_owned(),
            nc: Vec::new(),
            removed_check: None,
        },
        derivation: String::new(),
        label: "DESIGN".to_owned(),
        due: "M0".to_owned(),
        printed: String::new(),
        slug: String::new(),
        safe,
    }
}

fn synthetic_gate_toml(gate_id: &str, controls_list: &str, status: &str) -> String {
    let measured = if status == "pass" { "ok" } else { "" };
    format!(
        "schema = \"frob.gates/1\"\n\n\
         [[gate]]\n\
         id = \"{gate_id}\"\n\
         claim = \"known-answer\"\n\
         claim_id = \"{gate_id}\"\n\
         section = \"38.15\"\n\
         threshold = \"synthetic gate for N38b-28\"\n\
         milestone = \"M0\"\n\
         tier = [\"G0:host\"]\n\
         controls = [{controls_list}]\n\n\
         [[gate.part]]\n\
         milestone = \"M0\"\n\
         status = \"{status}\"\n\
         measured = \"{measured}\"\n\
         evidence = []\n\
         recorded = {{ date = \"2026-12-16\", session = \"sess-n38b28\", implemented_by = \"\" }}\n"
    )
}

fn synthetic_valid_control(id: &str, ka_id: &str, gate_id: &str, due: &str) -> Control {
    Control {
        id: id.to_owned(),
        seed: ka_id.to_owned(),
        gate: vec![gate_id.to_owned()],
        kind: ControlKind::Mutation,
        target: format!("N00-33:synthetic-{}", ka_id.to_ascii_lowercase()),
        defect: format!("synthetic tempting wrong derivation for {ka_id}"),
        expect: format!("{ka_id} fails: observed value leaves tolerance"),
        last_seen: None,
        feature: Some(format!("synthetic-{}", ka_id.to_ascii_lowercase())),
        fixture: None,
        due: Some(due.to_owned()),
        permanent: false,
        state: ControlState::Obligation,
        removed_check: None,
    }
}

// ============================================================================
// 1. plan_time_list_matches_registry
// ============================================================================

#[test]
fn plan_time_list_matches_registry() {
    let root = root_dir();
    let data = ControlObligationsPlanTime::load(&root)
        .expect("load crates/frob-conformance/registry/control_obligations_plan_time.toml");
    let data_repeat = ControlObligationsPlanTime::load(&root).expect("D0 repeat load");
    assert_eq!(data, data_repeat, "plan-time obligations load must be D0");

    let pt_ka = load_plan_time_seed(&root).expect("load plan_time_835.toml");
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");

    verify_plan_time_list_matches_registry(&data, pt_ka.all(), &controls, &gates, &root)
        .expect("plan-time 325 list, 29 chapter counts, boundary records, and 9 dispositions");

    assert_eq!(data.totals.rows, 325);
    assert_eq!(data.chapters.len(), 29);
    assert_eq!(
        data.chapter_counts(),
        PLAN_TIME_CONTROL_OBLIGATION_CHAPTER_COUNTS
    );
    assert_eq!(data.chapter_counts().iter().sum::<usize>(), 325);

    // KA-033 has gained registered controls (NC-0620, NC-0621), so it leaves the burn-down
    // count while remaining in the immutable plan-time 325 list.
    assert!(
        data.all_row_ids().iter().any(|id| id == "KA-033"),
        "KA-033 must remain in the plan-time 325 list even after gaining registered controls"
    );
    let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    let (live_ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let report = compute_obligations_report_with_controls(
        &root,
        Milestone::M0,
        &exp,
        pt_ka.all(),
        live_ka.all(),
        0,
        &controls,
        &gates,
    )
    .expect("compute control-verified obligations report");
    assert!(
        !report
            .entries
            .iter()
            .any(|e| e.row == "KA-033" && e.columns.iter().any(|c| c == "control")),
        "KA-033 must leave the burn-down control column once NC-0620/NC-0621 are registered"
    );
}

// ============================================================================
// 2. control_value_outside_tolerance
// ============================================================================

#[test]
fn control_value_outside_tolerance() {
    let root = root_dir();
    let gates = GateRegistry::parse_str(
        &synthetic_gate_toml("GATE-GAUNT-02", "\"NC-0901\"", "not-run"),
        GATES_PATH,
    )
    .expect("parse synthetic gate");

    let cases: &[(&str, &str, &str, &str, &str)] = &[
        ("KA-010", "100/13", "0.05", "1.15", "1701/260"),
        ("KA-015", "25/21", "0.05", "6.25", "425/84"),
        ("KA-016", "100/51", "0.05", "3.33", "6983/5100"),
        ("KA-012", "6", "0.05", "5.0", "1"),
    ];

    for (idx, &(ka_id, truth, tol, planted, expected_gap)) in cases.iter().enumerate() {
        let row = synthetic_numeric_row(
            ka_id,
            Value::Str(truth.to_owned()),
            Tolerance::Abs(tol.to_owned()),
            None,
        );
        let nc_id = format!("NC-{:04}", 901 + idx);
        let gap = check_planted_value_against_row(&nc_id, planted, &row)
            .unwrap_or_else(|e| panic!("{ka_id} planted {planted} vs {truth} must pass: {e}"));
        assert_eq!(
            parse_exact_rational(&gap.gap_exact),
            parse_exact_rational(expected_gap),
            "unexpected exact gap for {ka_id}"
        );
        writeln!(io::stdout().lock(), "RULE3_GAP {gap}").expect("print rule 3 gap");

        // Also confirm full loader validation accepts the control record against the KA table.
        let ka_toml = format!(
            "schema = \"frob.gauntlet.known-answers/1\"\n\n\
             [[ka]]\n\
             id = \"{ka_id}\"\n\
             section = \"§2\"\n\
             owner = \"GATE-GAUNT-02\"\n\
             fixture = \"thesis\"\n\
             same_as = \"\"\n\
             case = \"synthetic\"\n\
             truth = {{ kind = \"exact\", value = \"{truth}\" }}\n\
             tolerance = {{ kind = \"abs\", value = \"{tol}\" }}\n\
             tier = \"G0\"\n\
             sites = [\"host\"]\n\
             control = {{ text = \"tempting wrong formula\", nc = [\"{nc_id}\"] }}\n\
             derivation = \"\"\n\
             label = \"DESIGN\"\n\
             due = \"M0\"\n\
             printed = \"\"\n\
             slug = \"\"\n"
        );
        let ka = KnownAnswers::parse_str(&ka_toml, "synthetic_ka.toml").expect("parse KA");
        let ctrl_toml = format!(
            "schema = \"frob.gauntlet.controls/1\"\n\n\
             [[control]]\n\
             id = \"{nc_id}\"\n\
             seed = \"{ka_id}\"\n\
             gate = [\"GATE-GAUNT-02\"]\n\
             kind = \"mutation\"\n\
             target = \"N00-33:wrong-formula\"\n\
             defect = \"tempting wrong formula on {ka_id}\"\n\
             expect = \"reports {planted} where {truth} is true; fails {ka_id}\"\n\
             feature = \"wrong-formula\"\n\
             due = \"M0\"\n\
             state = \"obligation\"\n"
        );
        load_and_validate_with_known_answers(
            &ctrl_toml,
            CONTROLS_PATH,
            None,
            &gates,
            Some(&ka),
            &root,
        )
        .unwrap_or_else(|errs| panic!("{ka_id} control must pass loader: {errs:?}"));
    }
}

// ============================================================================
// 3. control_inside_tolerance_rejected
// ============================================================================

#[test]
fn control_inside_tolerance_rejected() {
    let root = root_dir();
    let row = synthetic_numeric_row(
        "KA-010",
        Value::Str("100/13".to_owned()),
        Tolerance::Abs("0.05".to_owned()),
        None,
    );
    let err = check_planted_value_against_row("NC-0910", "7.70", &row)
        .expect_err("7.70 lies within 0.05 of 100/13 ≈ 7.6923 and must fail");
    assert_eq!(err.reason, ControlReason::CannotFail);
    assert!(
        err.detail.contains("7.70") && err.detail.contains("100/13"),
        "cannot-fail must print both numbers: {}",
        err.detail
    );

    let gates = GateRegistry::parse_str(
        &synthetic_gate_toml("GATE-GAUNT-02", "\"NC-0910\"", "not-run"),
        GATES_PATH,
    )
    .expect("parse gate");
    let ka_toml = "schema = \"frob.gauntlet.known-answers/1\"\n\n\
         [[ka]]\n\
         id = \"KA-010\"\n\
         section = \"§2\"\n\
         owner = \"GATE-GAUNT-02\"\n\
         fixture = \"thesis\"\n\
         same_as = \"\"\n\
         case = \"synthetic\"\n\
         truth = { kind = \"exact\", value = \"100/13\" }\n\
         tolerance = { kind = \"abs\", value = \"0.05\" }\n\
         tier = \"G0\"\n\
         sites = [\"host\"]\n\
         control = { text = \"too close\", nc = [] }\n\
         derivation = \"\"\n\
         label = \"DESIGN\"\n\
         due = \"M0\"\n\
         printed = \"\"\n\
         slug = \"\"\n";
    let ka = KnownAnswers::parse_str(ka_toml, "synthetic_ka.toml").expect("parse KA");
    let ctrl_toml = "schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-0910\"\n\
         seed = \"KA-010\"\n\
         gate = [\"GATE-GAUNT-02\"]\n\
         kind = \"mutation\"\n\
         target = \"N00-33:inside-tolerance\"\n\
         defect = \"synthetic perturbation inside tolerance\"\n\
         expect = \"reports 7.70 where 100/13 is true\"\n\
         feature = \"inside-tolerance\"\n\
         due = \"M0\"\n\
         state = \"obligation\"\n";
    let findings = load_and_validate_with_known_answers(
        ctrl_toml,
        CONTROLS_PATH,
        None,
        &gates,
        Some(&ka),
        &root,
    )
    .expect_err("loader must reject control inside tolerance");
    assert!(
        findings
            .iter()
            .any(|f| f.reason == ControlReason::CannotFail
                && f.detail.contains("7.70")
                && f.detail.contains("100/13")),
        "expected cannot-fail printing both numbers, got: {findings:?}"
    );

    // Punctuated cue (`reports: 7.70 ...`) must also be rejected across both public loader paths
    // and `control_passes_loader_rule`, while a valid outside-tolerance punctuated report passes.
    let scratch_ws = scratch_workspace_with_ka("inside-tol-punct", ka_toml);
    let ka_row = ka.get("KA-010").expect("KA-010 in synthetic KA");
    for bad_expect in [
        "reports: 7.70 where 100/13 is true",
        "reports=7.70 where 100/13 is true",
        "reports -> 7.70 where 100/13 is true",
        "reports→7.70 where 100/13 is true",
        "at sample 1 where 100/13 is true, reports: 7.70",
        "at sample 1 where expected value is 100/13, reports: 7.70",
    ] {
        let bad_toml = ctrl_toml.replace("reports 7.70 where 100/13 is true", bad_expect);
        let err_mem = load_and_validate_with_known_answers(
            &bad_toml,
            CONTROLS_PATH,
            None,
            &gates,
            Some(&ka),
            &root,
        )
        .expect_err("in-memory loader must reject punctuated inside-tolerance control");
        assert!(
            err_mem.iter().any(|f| f.reason == ControlReason::CannotFail
                && f.detail.contains("7.70")
                && f.detail.contains("100/13")),
            "in-memory loader must reject `{bad_expect}` with CannotFail: {err_mem:?}"
        );
        let err_disk =
            load_and_validate_controls(&bad_toml, CONTROLS_PATH, None, &gates, &scratch_ws)
                .expect_err("disk loader must reject punctuated inside-tolerance control");
        assert!(
            err_disk
                .iter()
                .any(|f| f.reason == ControlReason::CannotFail
                    && f.detail.contains("7.70")
                    && f.detail.contains("100/13")),
            "disk loader must reject `{bad_expect}` with CannotFail: {err_disk:?}"
        );
        let parsed = Controls::parse_str(&bad_toml, CONTROLS_PATH).expect("parse bad ctrl");
        assert!(
            !control_passes_loader_rule(&parsed.all()[0], &gates, Some(ka_row), &scratch_ws),
            "control_passes_loader_rule must reject `{bad_expect}`"
        );
    }

    // Valid outside-tolerance controls with punctuation or numbered prefix before the truth clause
    // are accepted on all three paths.
    for ok_expect in [
        "reports: 1.15 where 100/13 is true",
        "at sample 1 where 100/13 is true, reports: 1.15",
        "at sample 1 where expected value is 100/13, reports: 1.15",
    ] {
        let ok_punct_toml = ctrl_toml.replace("reports 7.70 where 100/13 is true", ok_expect);
        load_and_validate_with_known_answers(
            &ok_punct_toml,
            CONTROLS_PATH,
            None,
            &gates,
            Some(&ka),
            &root,
        )
        .unwrap_or_else(|e| panic!("in-memory loader must accept `{ok_expect}`: {e:?}"));
        load_and_validate_controls(&ok_punct_toml, CONTROLS_PATH, None, &gates, &scratch_ws)
            .unwrap_or_else(|e| panic!("disk loader must accept `{ok_expect}`: {e:?}"));
        let parsed_ok = Controls::parse_str(&ok_punct_toml, CONTROLS_PATH).expect("parse ok ctrl");
        assert!(
            control_passes_loader_rule(&parsed_ok.all()[0], &gates, Some(ka_row), &scratch_ws),
            "control_passes_loader_rule must accept `{ok_expect}`"
        );
    }
}

// ============================================================================
// 4. boundary_rows_replaced
// ============================================================================

#[test]
fn boundary_rows_replaced() {
    let root = root_dir();
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let pt_ka = load_plan_time_seed(&root).expect("load plan_time_835.toml");
    let data =
        ControlObligationsPlanTime::load(&root).expect("load control_obligations_plan_time.toml");

    let verified = verify_boundary_replacements_in_registries(&controls, &gates, &root)
        .expect("all three boundary replacement records must validate");
    assert_eq!(verified.len(), 3);

    for &(ka_id, exp_gate, exp_nc, exp_rc, exp_due) in BOUNDARY_REPLACEMENT_ROWS {
        let ctrl = controls.get(exp_nc).expect("control exists");
        assert_eq!(ctrl.seed, ka_id);
        assert_eq!(ctrl.kind, ControlKind::Mutation);
        assert_eq!(ctrl.removed_check.as_deref(), Some(exp_rc));
        assert_eq!(ctrl.due.as_deref(), Some(exp_due));
        assert!(ctrl.gate.iter().any(|g| g == exp_gate));

        // Plan-time boundary text stays recorded in history flagged `boundary-only`.
        let hist = data
            .boundary_replacements
            .iter()
            .find(|b| b.ka == ka_id)
            .expect("boundary history record");
        assert_eq!(hist.history_flag, "boundary-only");
        assert!(!hist.stated_boundary_text.trim().is_empty());
        let pt_row = pt_ka.get(ka_id).expect("plan-time row exists");
        assert!(
            is_boundary_only(&pt_row.control),
            "plan-time row {ka_id} control text should flag boundary-only"
        );
    }

    // KA-444 film-thickness limit: water (nu = 1.0 mm^2/s = 1e-6 m^2/s), dx = 2 cm, dt = 2 ms.
    let h_true_mm = film_h_max_mm(1.0e-6, 0.02, 0.002, STANDARD_GRAVITY_M_S2, true);
    let h_no_34_mm = film_h_max_mm(1.0e-6, 0.02, 0.002, STANDARD_GRAVITY_M_S2, false);
    assert!(
        (h_true_mm - 2.48).abs() < 0.01,
        "expected h_max ≈ 2.48 mm with factor 3/4, got {h_true_mm:.4} mm"
    );
    assert!(
        (h_no_34_mm - 2.73).abs() < 0.01,
        "expected h_max ≈ 2.73 mm without factor 3/4, got {h_no_34_mm:.4} mm"
    );
    assert!(
        (h_no_34_mm - 2.5).abs() > 0.05,
        "2.73 mm must lie outside half-unit tolerance (±0.05 mm) of printed 2.5 mm"
    );

    // Exact Rule 3 check for the factor-3/4-dropped variant against printed 2.5 mm (1 digit -> ±0.05).
    let ka444_row = synthetic_numeric_row(
        "KA-444",
        Value::Str("2.48".to_owned()),
        Tolerance::PrintedDigits(1),
        None,
    );
    let gap = check_planted_value_against_row("NC-0617", "2.73", &ka444_row)
        .expect("2.73 mm vs 2.48 mm must pass Rule 3 outside ±0.05 mm");
    assert_eq!(gap.gap_decimal, "0.2500");
}

// ============================================================================
// 5. boundary_only_control_rejected
// ============================================================================

#[test]
fn boundary_only_control_rejected() {
    let root = root_dir();
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");

    for (kind, extra_field) in [
        (
            "planted-input",
            "fixture = \"fixtures/ka444_boundary.toml\"",
        ),
        ("mutation", "feature = \"ka-444-boundary-only\""),
    ] {
        let bad = format!(
            "schema = \"frob.gauntlet.controls/1\"\n\n\
             [[control]]\n\
             id = \"NC-0920\"\n\
             seed = \"KA-444\"\n\
             gate = [\"GATE-HAB-07\"]\n\
             kind = \"{kind}\"\n\
             target = \"N19b-08:ka-444-boundary\"\n\
             defect = \"A 4 mm film of water is refused at admission\"\n\
             expect = \"FROB-REF-307\"\n\
             {extra_field}\n\
             due = \"M6\"\n\
             state = \"obligation\"\n"
        );
        let findings =
            load_and_validate_with_known_answers(&bad, CONTROLS_PATH, None, &gates, None, &root)
                .expect_err("boundary-only KA-444 record without removed_check must be rejected");
        assert!(
            findings
                .iter()
                .any(|f| f.reason == ControlReason::BoundaryNotControl),
            "kind={kind} expected boundary-not-control, got: {findings:?}"
        );
    }

    // Adding `removed_check` and stating the actual defect outcome passes the loader.
    let fixed = "schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-0920\"\n\
         seed = \"KA-444\"\n\
         gate = [\"GATE-HAB-07\"]\n\
         kind = \"mutation\"\n\
         target = \"N19b-08:ka-444-film-admission-limit\"\n\
         defect = \"Remove the film admission check so a 4 mm water film is admitted\"\n\
         expect = \"admits 4 mm water film producing negative thickness within ten explicit steps\"\n\
         feature = \"ka-444-film-admission-limit\"\n\
         due = \"M6\"\n\
         state = \"obligation\"\n\
         removed_check = \"film admission limit\"\n";
    load_and_validate_with_known_answers(fixed, CONTROLS_PATH, None, &gates, None, &root)
        .expect("mutation control with removed_check must pass");

    // Genuine mutation control whose `expect` states unsound acceptance where a FROB-REF refusal
    // was required (e.g. CX-106 plant `N12-02:shortcut-accept-on-hashes`) passes without needing
    // `removed_check`, while boundary-only expectations naming the same FROB-REF still fail.
    let cx106_mutation = "schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-0921\"\n\
         seed = \"CX-106\"\n\
         gate = [\"GATE-LEMMA-03\"]\n\
         kind = \"mutation\"\n\
         target = \"frob-cert::tests::schema::unknown_kind_consistent_hashes_rejects\"\n\
         defect = \"Accept a proof solely because the hashes agree\"\n\
         expect = \"expected Reject(kind.unknown, FROB-REF-823), got Accept\"\n\
         feature = \"shortcut-accept-on-hashes\"\n\
         due = \"M0\"\n\
         state = \"runnable\"\n";
    let parsed_cx106 = load_and_validate_with_known_answers(
        cx106_mutation,
        CONTROLS_PATH,
        None,
        &gates,
        None,
        &root,
    )
    .expect("CX-106 unsound-acceptance mutation control must pass Rule 5");
    load_and_validate_controls(cx106_mutation, CONTROLS_PATH, None, &gates, &root)
        .expect("public load_and_validate must accept CX-106 unsound-acceptance mutation control");
    assert!(
        control_passes_loader_rule(&parsed_cx106.all()[0], &gates, None, &root),
        "control_passes_loader_rule must accept CX-106 unsound-acceptance mutation control"
    );

    for bad_cx106_expect in [
        "lemma reject kind.unknown proof.kind FROB-REF-823",
        "expected Accept, got Reject(kind.unknown, FROB-REF-823)",
        "duplicate-children request raises FROB-REF-569",
        "mid-span moment check fires FROB-REF-167",
    ] {
        let bad_cx106 = cx106_mutation.replace(
            "expected Reject(kind.unknown, FROB-REF-823), got Accept",
            bad_cx106_expect,
        );
        let findings = load_and_validate_with_known_answers(
            &bad_cx106,
            CONTROLS_PATH,
            None,
            &gates,
            None,
            &root,
        )
        .expect_err("boundary-only CX-106 expectation without removed_check must fail Rule 5");
        assert!(
            findings
                .iter()
                .any(|f| f.reason == ControlReason::BoundaryNotControl),
            "expect=`{bad_cx106_expect}` expected boundary-not-control, got: {findings:?}"
        );
    }

    // Genuine mutation controls whose `expect` states numeric corruption and a missing
    // refusal (`fail to raise FROB-REF-569` on CX-292, `FROB-REF-167 fails to fire` on CX-336)
    // must pass Rule 5 without needing `removed_check`.
    for defect_expect in [
        "duplicate-children test and CERT-13 fail when identical children corrupt the 1.504e-4 random-walk splitting estimate and fail to raise FROB-REF-569",
        "mid-span moment becomes P*L/3 (18 N*m vs 9 N*m true), drops to 0 with opposite signs, and FROB-REF-167 fails to fire",
    ] {
        let good_mut = cx106_mutation.replace(
            "expected Reject(kind.unknown, FROB-REF-823), got Accept",
            defect_expect,
        );
        let parsed = load_and_validate_with_known_answers(
            &good_mut,
            CONTROLS_PATH,
            None,
            &gates,
            None,
            &root,
        )
        .unwrap_or_else(|e| panic!("mutation defect `{defect_expect}` must pass Rule 5: {e:?}"));
        assert!(
            control_passes_loader_rule(&parsed.all()[0], &gates, None, &root),
            "control_passes_loader_rule must accept `{defect_expect}`"
        );
    }
}

// ============================================================================
// 6. safe_side_control_rejected
// ============================================================================

#[test]
fn safe_side_control_rejected() {
    let root = root_dir();
    let exact = zero_failure_exact_episodes(0.05, 1e-4);
    let approx = zero_failure_approx_floor_episodes(0.05, 1e-4);
    assert_eq!(exact, 29_956, "ceil(ln(0.05) / ln(1 - 1e-4)) must be 29956");
    assert_eq!(
        approx, 29_957,
        "floor(ln(1/0.05) / 1e-4) must be 29957 >= 29956"
    );
    assert!(approx >= exact);

    let row = synthetic_numeric_row(
        "KA-998",
        Value::Int(i64::try_from(exact).expect("fits i64")),
        Tolerance::Exact,
        Some(Safe::Higher),
    );
    let err = check_planted_value_against_row("NC-0930", "29,957", &row)
        .expect_err("29,957 >= 29,956 is on the safe side (safe=higher) and must fail");
    assert_eq!(err.reason, ControlReason::CannotFail);
    assert!(
        err.detail.contains("29,957") && err.detail.contains("29956"),
        "cannot-fail must print both numbers: {}",
        err.detail
    );

    // Strictly unsafe side (29,955 < 29,956) is accepted.
    let ok = check_planted_value_against_row("NC-0930", "29,955", &row)
        .expect("29,955 < 29,956 lies strictly on the unsafe side");
    assert_eq!(ok.gap_exact, "1");

    // Full loader check with safe = "higher" in TOML.
    let gates = GateRegistry::parse_str(
        &synthetic_gate_toml("GATE-GAUNT-02", "\"NC-0930\"", "not-run"),
        GATES_PATH,
    )
    .expect("parse gate");
    let ka_toml = "schema = \"frob.gauntlet.known-answers/1\"\n\n\
         [[ka]]\n\
         id = \"KA-998\"\n\
         section = \"§10\"\n\
         owner = \"GATE-GAUNT-02\"\n\
         fixture = \"zero-failure\"\n\
         same_as = \"\"\n\
         case = \"zero-failure episode count at p_star=1e-4, delta=0.05\"\n\
         truth = { kind = \"exact\", value = 29956 }\n\
         tolerance = { kind = \"exact\" }\n\
         tier = \"G0\"\n\
         sites = [\"host\"]\n\
         control = { text = \"approx floor\", nc = [] }\n\
         derivation = \"\"\n\
         label = \"DESIGN\"\n\
         due = \"M0\"\n\
         printed = \"\"\n\
         slug = \"\"\n\
         safe = \"higher\"\n";
    let ka = KnownAnswers::parse_str(ka_toml, "synthetic_ka.toml").expect("parse KA with safe");
    let ctrl_toml = "schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-0930\"\n\
         seed = \"KA-998\"\n\
         gate = [\"GATE-GAUNT-02\"]\n\
         kind = \"mutation\"\n\
         target = \"N38b-57:approx-floor\"\n\
         defect = \"use floor(ln(1/delta)/p_star) instead of exact log(1-p_star)\"\n\
         expect = \"reports 29,957 episodes where 29956 is required\"\n\
         feature = \"approx-floor\"\n\
         due = \"M0\"\n\
         state = \"obligation\"\n";
    let findings = load_and_validate_with_known_answers(
        ctrl_toml,
        CONTROLS_PATH,
        None,
        &gates,
        Some(&ka),
        &root,
    )
    .expect_err("safe-side 29,957 control must be rejected by loader");
    assert!(
        findings
            .iter()
            .any(|f| f.reason == ControlReason::CannotFail
                && f.detail.contains("29,957")
                && f.detail.contains("29956")),
        "expected cannot-fail with both numbers, got: {findings:?}"
    );

    // Punctuated safe-side controls (including numbered prefix before truth clause) must be
    // rejected on both public loader paths and `control_passes_loader_rule`, while unsafe-side
    // equivalents pass on all three paths.
    let scratch_ws = scratch_workspace_with_ka("safe-side-punct", ka_toml);
    let ka_row = ka.get("KA-998").expect("KA-998 in synthetic KA");
    for bad_expect in [
        "reports: 29,957 episodes where 29956 is required",
        "at sample 1 where 29956 is required, reports: 29,957 episodes",
    ] {
        let bad_punct = ctrl_toml.replace(
            "reports 29,957 episodes where 29956 is required",
            bad_expect,
        );
        let err_mem = load_and_validate_with_known_answers(
            &bad_punct,
            CONTROLS_PATH,
            None,
            &gates,
            Some(&ka),
            &root,
        )
        .expect_err("in-memory loader must reject punctuated safe-side control");
        assert!(
            err_mem.iter().any(|f| f.reason == ControlReason::CannotFail
                && f.detail.contains("29,957")
                && f.detail.contains("29956")),
            "expected CannotFail printing 29,957 and 29956 for `{bad_expect}`, got: {err_mem:?}"
        );
        let err_disk =
            load_and_validate_controls(&bad_punct, CONTROLS_PATH, None, &gates, &scratch_ws)
                .expect_err("disk loader must reject punctuated safe-side control");
        assert!(
            err_disk
                .iter()
                .any(|f| f.reason == ControlReason::CannotFail
                    && f.detail.contains("29,957")
                    && f.detail.contains("29956")),
            "disk loader expected CannotFail printing 29,957 and 29956 for `{bad_expect}`, got: {err_disk:?}"
        );
        let parsed_bad =
            Controls::parse_str(&bad_punct, CONTROLS_PATH).expect("parse bad safe-side");
        assert!(
            !control_passes_loader_rule(&parsed_bad.all()[0], &gates, Some(ka_row), &scratch_ws),
            "control_passes_loader_rule must reject `{bad_expect}`"
        );
    }

    for ok_expect in [
        "reports: 29,955 episodes where 29956 is required",
        "at sample 1 where 29956 is required, reports: 29,955 episodes",
    ] {
        let ok_unsafe_punct =
            ctrl_toml.replace("reports 29,957 episodes where 29956 is required", ok_expect);
        load_and_validate_with_known_answers(
            &ok_unsafe_punct,
            CONTROLS_PATH,
            None,
            &gates,
            Some(&ka),
            &root,
        )
        .unwrap_or_else(|e| panic!("in-memory loader must accept `{ok_expect}`: {e:?}"));
        load_and_validate_controls(&ok_unsafe_punct, CONTROLS_PATH, None, &gates, &scratch_ws)
            .unwrap_or_else(|e| panic!("disk loader must accept `{ok_expect}`: {e:?}"));
        let parsed_ok =
            Controls::parse_str(&ok_unsafe_punct, CONTROLS_PATH).expect("parse ok unsafe");
        assert!(
            control_passes_loader_rule(&parsed_ok.all()[0], &gates, Some(ka_row), &scratch_ws),
            "control_passes_loader_rule must accept `{ok_expect}`"
        );
    }

    // Also verify safe = "lower" (e.g. a claimed failure probability): lower/equal is safe-side.
    let lower_row = synthetic_numeric_row(
        "KA-997",
        Value::Str("0.05".to_owned()),
        Tolerance::Exact,
        Some(Safe::Lower),
    );
    let err_low = check_planted_value_against_row("NC-0931", "0.04", &lower_row)
        .expect_err("0.04 <= 0.05 is on the safe side (safe=lower) and must fail");
    assert_eq!(err_low.reason, ControlReason::CannotFail);
    assert!(err_low.detail.contains("0.04") && err_low.detail.contains("0.05"));
    check_planted_value_against_row("NC-0931", "0.06", &lower_row)
        .expect("0.06 > 0.05 lies strictly on the unsafe side for safe=lower");
}

#[test]
fn rule3_rejects_missing_ambiguous_and_corrupt_ka_registry() {
    let ka_toml = "schema = \"frob.gauntlet.known-answers/1\"\n\n\
         [[ka]]\n\
         id = \"KA-010\"\n\
         section = \"§2\"\n\
         owner = \"GATE-GAUNT-02\"\n\
         fixture = \"thesis\"\n\
         same_as = \"\"\n\
         case = \"synthetic scalar row\"\n\
         truth = { kind = \"exact\", value = \"100/13\" }\n\
         tolerance = { kind = \"abs\", value = \"0.05\" }\n\
         tier = \"G0\"\n\
         sites = [\"host\"]\n\
         control = { text = \"tempting wrong formula\", nc = [] }\n\
         derivation = \"\"\n\
         label = \"DESIGN\"\n\
         due = \"M0\"\n\
         printed = \"\"\n\
         slug = \"\"\n";
    let ka = KnownAnswers::parse_str(ka_toml, "synthetic_ka.toml").expect("parse KA");
    let ka_row = ka.get("KA-010").expect("KA-010");
    let scratch_ws = scratch_workspace_with_ka("rule3-missing-ambiguous", ka_toml);
    let gates = GateRegistry::parse_str(
        &synthetic_gate_toml("GATE-GAUNT-02", "\"NC-0915\"", "not-run"),
        GATES_PATH,
    )
    .expect("parse gate");

    // 1. Missing planted numeric observation (including numbered context with no report cue)
    //    on scalar row -> CannotFail on all loader paths.
    let missing_expect = "KA-010 fails: observed value leaves tolerance";
    assert_eq!(
        parse_planted_numeric_observation(missing_expect),
        PlantedNumericObservation::Missing
    );
    let context_only_expect = "at sample 1 where 100/13 is true";
    assert_eq!(
        parse_planted_numeric_observation(context_only_expect),
        PlantedNumericObservation::Missing
    );
    // 2. Ambiguous planted numeric observations on scalar row -> CannotFail on all loader paths.
    let ambig_expect = "reports: 7.70 or 1.15 where 100/13 is true";
    assert!(matches!(
        parse_planted_numeric_observation(ambig_expect),
        PlantedNumericObservation::Ambiguous(ref vals) if vals.len() == 2
    ));
    let ambig_multi_cue = "reports: 1.15; reports: 7.70";
    assert!(matches!(
        parse_planted_numeric_observation(ambig_multi_cue),
        PlantedNumericObservation::Ambiguous(ref vals) if vals.len() == 2
    ));
    let ambig_across_where = "reports: 1.15 where 100/13 is true, and reports: 7.70";
    assert!(matches!(
        parse_planted_numeric_observation(ambig_across_where),
        PlantedNumericObservation::Ambiguous(ref vals) if vals.len() == 2
    ));

    for bad_expect in [
        missing_expect,
        context_only_expect,
        ambig_expect,
        ambig_multi_cue,
        ambig_across_where,
    ] {
        let ctrl_toml = format!(
            "schema = \"frob.gauntlet.controls/1\"\n\n\
             [[control]]\n\
             id = \"NC-0915\"\n\
             seed = \"KA-010\"\n\
             gate = [\"GATE-GAUNT-02\"]\n\
             kind = \"mutation\"\n\
             target = \"N00-33:scalar-obs\"\n\
             defect = \"scalar defect without single numeric report\"\n\
             expect = \"{bad_expect}\"\n\
             feature = \"scalar-obs\"\n\
             due = \"M0\"\n\
             state = \"obligation\"\n"
        );
        let err_mem = load_and_validate_with_known_answers(
            &ctrl_toml,
            CONTROLS_PATH,
            None,
            &gates,
            Some(&ka),
            &scratch_ws,
        )
        .expect_err("in-memory loader must reject missing/ambiguous scalar report");
        assert!(
            err_mem
                .iter()
                .any(|f| f.reason == ControlReason::CannotFail),
            "`{bad_expect}` expected CannotFail (in-memory), got: {err_mem:?}"
        );
        let err_disk =
            load_and_validate_controls(&ctrl_toml, CONTROLS_PATH, None, &gates, &scratch_ws)
                .expect_err("disk loader must reject missing/ambiguous scalar report");
        assert!(
            err_disk
                .iter()
                .any(|f| f.reason == ControlReason::CannotFail),
            "`{bad_expect}` expected CannotFail (disk), got: {err_disk:?}"
        );
        let parsed = Controls::parse_str(&ctrl_toml, CONTROLS_PATH).expect("parse ctrl");
        assert!(
            !control_passes_loader_rule(&parsed.all()[0], &gates, Some(ka_row), &scratch_ws),
            "control_passes_loader_rule must reject `{bad_expect}`"
        );
    }

    // 3. Present-but-unparsable `known_answers.toml` MUST propagate ParseError, never silently bypass.
    let corrupt_ws = scratch_workspace_with_ka(
        "rule3-corrupt-ka",
        "schema = \"frob.gauntlet.known-answers/1\"\n[[ka\nbroken toml\n",
    );
    let valid_ctrl = "schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-0915\"\n\
         seed = \"KA-010\"\n\
         gate = [\"GATE-GAUNT-02\"]\n\
         kind = \"mutation\"\n\
         target = \"N00-33:scalar-obs\"\n\
         defect = \"tempting wrong formula\"\n\
         expect = \"reports: 1.15 where 100/13 is true\"\n\
         feature = \"scalar-obs\"\n\
         due = \"M0\"\n\
         state = \"obligation\"\n";
    let err_corrupt =
        load_and_validate_controls(valid_ctrl, CONTROLS_PATH, None, &gates, &corrupt_ws)
            .expect_err("present but unparsable known_answers.toml must propagate ParseError");
    assert!(
        err_corrupt
            .iter()
            .any(|f| f.reason == ControlReason::ParseError && f.record == KNOWN_ANSWERS_PATH),
        "expected ParseError naming {KNOWN_ANSWERS_PATH}, got: {err_corrupt:?}"
    );
}

// ============================================================================
// 7. kind_closed_and_gate_named
// ============================================================================

#[test]
fn kind_closed_and_gate_named() {
    let root = root_dir();
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");

    // Unknown kind `"other"` -> KindNotClosed.
    let bad_kind = "schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-0940\"\n\
         seed = \"KA-010\"\n\
         gate = [\"GATE-GAUNT-02\"]\n\
         kind = \"other\"\n\
         target = \"N00-33:other-kind\"\n\
         defect = \"invalid control kind\"\n\
         expect = \"fails KA-010\"\n\
         fixture = \"fixtures/other.toml\"\n\
         due = \"M0\"\n\
         state = \"obligation\"\n";
    let err_kind =
        load_and_validate_with_known_answers(bad_kind, CONTROLS_PATH, None, &gates, None, &root)
            .expect_err("kind = \"other\" must be rejected");
    assert!(
        err_kind
            .iter()
            .any(|f| f.reason == ControlReason::KindNotClosed),
        "expected KindNotClosed, got: {err_kind:?}"
    );

    // Empty gate list -> NoGate.
    let no_gate = "schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-0941\"\n\
         seed = \"KA-010\"\n\
         gate = []\n\
         kind = \"mutation\"\n\
         target = \"N00-33:no-gate\"\n\
         defect = \"control naming no gate\"\n\
         expect = \"fails KA-010\"\n\
         feature = \"no-gate\"\n\
         due = \"M0\"\n\
         state = \"obligation\"\n";
    let err_gate =
        load_and_validate_with_known_answers(no_gate, CONTROLS_PATH, None, &gates, None, &root)
            .expect_err("empty gate list must be rejected");
    assert!(
        err_gate.iter().any(|f| f.reason == ControlReason::NoGate),
        "expected NoGate, got: {err_gate:?}"
    );

    // Unknown gate -> UnknownGate.
    let unknown_gate = "schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-0942\"\n\
         seed = \"KA-010\"\n\
         gate = [\"GATE-DOES-NOT-EXIST-99\"]\n\
         kind = \"mutation\"\n\
         target = \"N00-33:unknown-gate\"\n\
         defect = \"control naming unknown gate\"\n\
         expect = \"fails KA-010\"\n\
         feature = \"unknown-gate\"\n\
         due = \"M0\"\n\
         state = \"obligation\"\n";
    let err_unk = load_and_validate_with_known_answers(
        unknown_gate,
        CONTROLS_PATH,
        None,
        &gates,
        None,
        &root,
    )
    .expect_err("unknown gate must be rejected");
    assert!(
        err_unk
            .iter()
            .any(|f| f.reason == ControlReason::UnknownGate),
        "expected UnknownGate, got: {err_unk:?}"
    );
}

// ============================================================================
// 8. row_without_control_supports_no_gate
// ============================================================================

#[test]
fn row_without_control_supports_no_gate() {
    let root = root_dir();
    let (live_ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let ka021 = live_ka.get("KA-021").expect("KA-021 exists");

    let gate_not_run = GateRegistry::parse_str(
        &synthetic_gate_toml("GATE-SYN-KA021", "", "not-run"),
        GATES_PATH,
    )
    .expect("parse not-run gate");
    let err = check_gate_row_has_registered_control(
        "GATE-SYN-KA021",
        ka021,
        &controls,
        &gate_not_run,
        &root,
    )
    .expect_err("KA-021 has no registered control and must report not-eligible");
    assert!(
        err.contains("not-eligible") && err.contains("KA-021"),
        "expected not-eligible naming KA-021, got: {err}"
    );

    // Registry check reports not-eligible for not-run, and refuses pass with NoControl.
    let rep_not_run = check_registry(&gate_not_run, &Controls::default());
    assert!(
        rep_not_run
            .not_eligible
            .iter()
            .any(|n| n.gate_id == "GATE-SYN-KA021"),
        "gate whose only row has no registered control must report not-eligible"
    );

    let gate_pass = GateRegistry::parse_str(
        &synthetic_gate_toml("GATE-SYN-KA021", "", "pass"),
        GATES_PATH,
    )
    .expect("parse pass gate");
    let rep_pass = check_registry(&gate_pass, &Controls::default());
    assert!(
        !rep_pass.is_ok()
            && rep_pass
                .findings
                .iter()
                .any(|f| f.record == "GATE-SYN-KA021" && f.reason == ControlReason::NoControl),
        "gate with no registered control must never pass: {rep_pass:?}"
    );
}

// ============================================================================
// 9. burn_down_by_chapter
// ============================================================================

#[test]
fn burn_down_by_chapter() {
    let root = root_dir();
    let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    let pt_ka = load_plan_time_seed(&root).expect("load plan_time_835.toml");
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let (live_controls, _) = Controls::load(&root).expect("load controls.toml");

    let chapter_ctrl = |rep: &frob_conformance::known_answers::ObligationsReport, name: &str| {
        rep.by_chapter
            .iter()
            .find(|c| c.chapter == name)
            .unwrap_or_else(|| panic!("chapter `{name}` missing"))
            .columns
            .control
    };

    // Stage 0: plan-time seed with zero registered controls -> 325 open.
    let empty_ctrls = Controls::default();
    let r0 = compute_obligations_report_with_controls(
        &root,
        Milestone::M0,
        &exp,
        pt_ka.all(),
        &[],
        0,
        &empty_ctrls,
        &gates,
    )
    .expect("stage 0 report");
    r0.check_coverage_reconciliation()
        .expect("stage 0 reconciles");
    assert_eq!(r0.totals.control, 325);
    assert_eq!(chapter_ctrl(&r0, "The ten-fold thesis"), 7);
    assert_eq!(chapter_ctrl(&r0, "North-Star scenarios"), 7);
    assert_eq!(chapter_ctrl(&r0, "Doctrine"), 1);

    // D0 byte-identity on repeat.
    let json_a = r0.to_canonical_json().expect("json a");
    let json_b = r0.to_canonical_json().expect("json b");
    assert_eq!(json_a, json_b, "obligations.json must be D0 deterministic");

    // Stage 0b: an INVALID control (boundary-only, no removed_check) must NOT decrement the count.
    let mut bad_ctrl = synthetic_valid_control("NC-0950", "KA-009", "GATE-TENFOLD-01", "M0");
    bad_ctrl.expect = "FROB-REF-307".to_owned();
    let bad_ctrls =
        Controls::parse_str(&serialize_controls_file(&[bad_ctrl]), CONTROLS_PATH).expect("parse");
    let r0_bad = compute_obligations_report_with_controls(
        &root,
        Milestone::M0,
        &exp,
        pt_ka.all(),
        &[],
        0,
        &bad_ctrls,
        &gates,
    )
    .expect("stage 0b report");
    assert_eq!(
        r0_bad.totals.control, 325,
        "invalid control failing loader rule must not close a burn-down obligation"
    );

    // Stage 1: add N09-KA's registered control NC-0620 for KA-033 -> 324 open, Doctrine = 0.
    let nc0620 = live_controls
        .get("NC-0620")
        .expect("NC-0620 registered in controls.toml")
        .clone();
    let mut seq_controls = vec![nc0620];
    let c1 = Controls::parse_str(&serialize_controls_file(&seq_controls), CONTROLS_PATH)
        .expect("parse stage 1 controls");
    let r1 = compute_obligations_report_with_controls(
        &root,
        Milestone::M0,
        &exp,
        pt_ka.all(),
        &[],
        0,
        &c1,
        &gates,
    )
    .expect("stage 1 report");
    r1.check_coverage_reconciliation()
        .expect("stage 1 reconciles");
    assert_eq!(r1.totals.control, 324);
    assert_eq!(chapter_ctrl(&r1, "Doctrine"), 0);
    assert_eq!(chapter_ctrl(&r1, "The ten-fold thesis"), 7);
    assert_eq!(chapter_ctrl(&r1, "North-Star scenarios"), 7);

    // Stage 2: add 7 valid synthetic controls for the 7 thesis rows -> 317 open, thesis = 0, NS = 7.
    let thesis_rows = [
        "KA-009", "KA-010", "KA-011", "KA-012", "KA-013", "KA-015", "KA-016",
    ];
    for (i, ka_id) in thesis_rows.iter().enumerate() {
        seq_controls.push(synthetic_valid_control(
            &format!("NC-{:04}", 960 + i),
            ka_id,
            "GATE-TENFOLD-01",
            "M0",
        ));
    }
    let c2 = Controls::parse_str(&serialize_controls_file(&seq_controls), CONTROLS_PATH)
        .expect("parse stage 2 controls");
    let r2 = compute_obligations_report_with_controls(
        &root,
        Milestone::M0,
        &exp,
        pt_ka.all(),
        &[],
        0,
        &c2,
        &gates,
    )
    .expect("stage 2 report");
    r2.check_coverage_reconciliation()
        .expect("stage 2 reconciles");
    assert_eq!(r2.totals.control, 317);
    assert_eq!(chapter_ctrl(&r2, "Doctrine"), 0);
    assert_eq!(chapter_ctrl(&r2, "The ten-fold thesis"), 0);
    assert_eq!(chapter_ctrl(&r2, "North-Star scenarios"), 7);

    // Stage 3: add 7 valid synthetic controls for the 7 North-Star rows -> 310 open, all 3 = 0.
    let ns_rows = [
        "KA-019", "KA-020", "KA-021", "KA-023", "KA-024", "KA-025", "KA-026",
    ];
    for (i, ka_id) in ns_rows.iter().enumerate() {
        seq_controls.push(synthetic_valid_control(
            &format!("NC-{:04}", 970 + i),
            ka_id,
            "GATE-GAUNT-08",
            "M1",
        ));
    }
    let c3 = Controls::parse_str(&serialize_controls_file(&seq_controls), CONTROLS_PATH)
        .expect("parse stage 3 controls");
    let r3 = compute_obligations_report_with_controls(
        &root,
        Milestone::M0,
        &exp,
        pt_ka.all(),
        &[],
        0,
        &c3,
        &gates,
    )
    .expect("stage 3 report");
    r3.check_coverage_reconciliation()
        .expect("stage 3 reconciles");
    assert_eq!(r3.totals.control, 310);
    assert_eq!(chapter_ctrl(&r3, "Doctrine"), 0);
    assert_eq!(chapter_ctrl(&r3, "The ten-fold thesis"), 0);
    assert_eq!(chapter_ctrl(&r3, "North-Star scenarios"), 0);
}

// ============================================================================
// 10. Live registries, KA-033 controls, and committed printout consistency
// ============================================================================

#[test]
fn live_controls_and_ka033_pass_loader_and_runner() {
    let root = root_dir();
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let (live_ka, ka_report) =
        load_and_validate(&root, &ValidationOptions::for_root(&root)).expect("validate live KA");
    let controls_text = fs::read_to_string(root.join(CONTROLS_PATH)).expect("read controls.toml");
    let controls = load_and_validate_with_known_answers(
        &controls_text,
        CONTROLS_PATH,
        None,
        &gates,
        Some(&live_ka),
        &root,
    )
    .unwrap_or_else(|errs| panic!("live controls.toml failed N38b-28 loader: {errs:?}"));

    let reg_report = check_registry(&gates, &controls);
    assert!(
        reg_report.is_ok(),
        "live check_registry failed:\n{}",
        reg_report.format_summary()
    );

    // Run both KA-033 controls (N09-KA NC-0620 and accepted a-a alternate NC-0621) through
    // the real control runner and verify both are caught.
    let ka033_ctrls: Vec<Control> = ["NC-0620", "NC-0621"]
        .into_iter()
        .map(|id| controls.get(id).expect("KA-033 control exists").clone())
        .collect();
    let subset = Controls::parse_str(&serialize_controls_file(&ka033_ctrls), CONTROLS_PATH)
        .expect("parse KA-033 controls");
    let mut cfg = ControlRunnerConfig::new(root.clone(), Milestone::M0);
    cfg.evidence_dir = None;
    let verdict = run_controls_for_gate_default("GATE-GAUNT-08", true, &subset, &cfg);
    assert_eq!(verdict.lines.len(), 2);
    for line in &verdict.lines {
        assert_eq!(
            line.status,
            ControlStatus::Caught,
            "KA-033 control {} must be caught: {:?}",
            line.id,
            line
        );
    }

    // Verify committed generated printouts match live registries when present under `root`.
    if root.join(CONTROLS_PRINTOUT_PATH).is_file() {
        let hist = fs::read(root.join(CONTROL_HISTORY_PATH)).unwrap_or_default();
        let expected_ctrls_md =
            controls_print::print(controls_text.as_bytes(), &hist).expect("render CONTROLS.md");
        let actual_ctrls_md =
            fs::read_to_string(root.join(CONTROLS_PRINTOUT_PATH)).expect("read CONTROLS.md");
        assert_eq!(
            actual_ctrls_md, expected_ctrls_md,
            "docs/registers/CONTROLS.md out of sync with controls.toml"
        );
    }
    if root.join(RUBRIC_STATUS_PATH).is_file() {
        let gates_bytes = fs::read(root.join(GATES_PATH)).expect("read gates.toml");
        let ms_bytes = fs::read(root.join("registries/milestones.toml")).expect("read milestones");
        let expected_status = reg_print::rubric(&gates_bytes, &ms_bytes).expect("render STATUS.md");
        let actual_status =
            fs::read_to_string(root.join(RUBRIC_STATUS_PATH)).expect("read STATUS.md");
        assert_eq!(
            actual_status, expected_status,
            "docs/release/STATUS.md out of sync with registries/gates.toml"
        );
    }
    if root.join("README.md").is_file() {
        let gates_bytes = fs::read(root.join(GATES_PATH)).expect("read gates.toml");
        let expected_block = reg_print::readme_table(&gates_bytes).expect("render README block");
        let readme = fs::read_to_string(root.join("README.md")).expect("read README.md");
        let marker = "<!-- status:begin -->";
        let begin = readme.find(marker).expect("status:begin marker") + marker.len();
        let end = readme
            .find("<!-- status:end -->")
            .expect("status:end marker");
        let actual_block = readme[begin..end].trim();
        assert_eq!(
            actual_block,
            expected_block.trim(),
            "README.md honest-status block out of sync with registries/gates.toml"
        );
    }
    if root.join("docs/gauntlet/known_answers.md").is_file() {
        check_printouts_match(&root, live_ka.all(), &ka_report)
            .expect("docs/gauntlet/known_answers*.md out of sync with known_answers.toml");
    }
}

// ============================================================================
// 11. Ignored E2E probes driven by scripts/e2e/ka_obligations.sh
// ============================================================================

#[test]
#[ignore = "E2E planted-defect probe driven by scripts/e2e/ka_obligations.sh"]
fn probe_plant_boundary_only_control() {
    let root = root_dir();
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let planted = "schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-0991\"\n\
         seed = \"KA-444\"\n\
         gate = [\"GATE-HAB-07\"]\n\
         kind = \"planted-input\"\n\
         target = \"N19b-08:ka-444-boundary\"\n\
         defect = \"A 4 mm film of water is refused at admission\"\n\
         expect = \"FROB-REF-307\"\n\
         fixture = \"fixtures/ka444_boundary.toml\"\n\
         due = \"M6\"\n\
         state = \"obligation\"\n";
    let res =
        load_and_validate_with_known_answers(planted, CONTROLS_PATH, None, &gates, None, &root);
    assert!(
        res.is_ok(),
        "planted boundary-only record rejected as expected: {:?}",
        res.unwrap_err()
    );
}

#[test]
#[ignore = "E2E planted-defect probe driven by scripts/e2e/ka_obligations.sh"]
fn probe_plant_safe_side_control() {
    let exact = zero_failure_exact_episodes(0.05, 1e-4);
    let approx = zero_failure_approx_floor_episodes(0.05, 1e-4);
    assert_eq!(exact, 29_956);
    assert_eq!(approx, 29_957);
    let row = synthetic_numeric_row(
        "KA-998",
        Value::Int(i64::try_from(exact).expect("fits i64")),
        Tolerance::Exact,
        Some(Safe::Higher),
    );
    let res = check_planted_value_against_row("NC-0992", "29,957", &row);
    assert!(
        res.is_ok(),
        "planted safe-side 29,957 record rejected as expected: {}",
        res.unwrap_err()
    );
}

#[test]
#[ignore = "E2E planted-defect probe driven by scripts/e2e/ka_obligations.sh"]
fn probe_plant_control_row_counted() {
    let root = root_dir();
    let (live_ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let ka021 = live_ka.get("KA-021").expect("KA-021 exists");
    let gates = GateRegistry::parse_str(
        &synthetic_gate_toml("GATE-SYN-KA021", "", "not-run"),
        GATES_PATH,
    )
    .expect("parse gate");
    let res =
        check_gate_row_has_registered_control("GATE-SYN-KA021", ka021, &controls, &gates, &root);
    assert!(
        res.is_ok(),
        "planted control-less row rejected as expected: {}",
        res.unwrap_err()
    );
}

#[test]
#[ignore = "E2E boundary-replacement probe driven by scripts/e2e/ka_obligations.sh"]
fn probe_controls_boundary() {
    let root = root_dir();
    let ms_str = env::var("FROB_OBLIGATIONS_MILESTONE").unwrap_or_else(|_| "M0".to_owned());
    let run_ms = Milestone::parse(&ms_str)
        .unwrap_or_else(|| panic!("invalid FROB_OBLIGATIONS_MILESTONE `{ms_str}`"));
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");

    verify_boundary_replacements_in_registries(&controls, &gates, &root)
        .expect("boundary replacement records must validate");

    let mut out = io::stdout().lock();
    for &(ka, gate, nc, rc, due_str) in BOUNDARY_REPLACEMENT_ROWS {
        let ctrl = controls.get(nc).expect("control exists");
        let due_ms = Milestone::parse(due_str).expect("valid due milestone");
        if run_ms < due_ms {
            writeln!(
                out,
                "BOUNDARY_ROW\t{ka}\t{nc}\t{gate}\tmutation\t{rc}\t{due_str}\tskip"
            )
            .expect("write boundary row");
        } else {
            let subset = Controls::parse_str(
                &serialize_controls_file(std::slice::from_ref(ctrl)),
                CONTROLS_PATH,
            )
            .expect("serialize single control");
            let mut cfg = ControlRunnerConfig::new(root.clone(), run_ms);
            cfg.evidence_dir = None;
            let verdict = run_controls_for_gate_default(gate, true, &subset, &cfg);
            let line = verdict
                .lines
                .first()
                .expect("control runner emitted one line");
            assert_eq!(
                line.status,
                ControlStatus::Caught,
                "boundary control {nc} ({ka}, due {due_str}) must be caught at {ms_str}: {line:?}"
            );
            writeln!(
                out,
                "BOUNDARY_ROW\t{ka}\t{nc}\t{gate}\tmutation\t{rc}\t{due_str}\tcaught"
            )
            .expect("write boundary row");
        }
    }
}

#[test]
#[ignore = "E2E KA-033 probe driven by scripts/e2e/ka_obligations.sh"]
fn probe_controls_ka033() {
    let root = root_dir();
    let (_, b_star) = stance::solve_exact_boundary();
    assert_eq!(b_star, Q::from_i64_pair(3, 14).expect("3/14"));

    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let ka033_ctrls: Vec<Control> = ["NC-0620", "NC-0621"]
        .into_iter()
        .map(|id| controls.get(id).expect("KA-033 control exists").clone())
        .collect();
    let subset = Controls::parse_str(&serialize_controls_file(&ka033_ctrls), CONTROLS_PATH)
        .expect("parse KA-033 controls");
    let mut cfg = ControlRunnerConfig::new(root, Milestone::M0);
    cfg.evidence_dir = None;
    let verdict = run_controls_for_gate_default("GATE-GAUNT-08", true, &subset, &cfg);
    assert_eq!(verdict.lines.len(), 2);

    let mut out = io::stdout().lock();
    writeln!(out, "KA033_TRUTH\t{b_star} m").expect("write truth");
    for line in &verdict.lines {
        assert_eq!(
            line.status,
            ControlStatus::Caught,
            "KA-033 control {} must be caught: {line:?}",
            line.id
        );
        let obs = line.observed.replace(['\t', '\n', '\r'], " ");
        writeln!(out, "KA033_CTRL\t{}\tcaught\t{obs}", line.id).expect("write ctrl");
    }
}

#[test]
fn claim_reading_blocked_gate_defers_future_plant_checks() {
    let root = root_dir();
    let gate_toml = |status: &str, detail: &str| {
        format!(
            "schema = \"frob.gates/1\"\n\n\
             [[gate]]\n\
             id = \"GATE-KIN-08\"\n\
             claim = \"known-answer\"\n\
             claim_id = \"GATE-KIN-08\"\n\
             section = \"16.12\"\n\
             threshold = \"synthetic claim-reading gate\"\n\
             milestone = \"M2\"\n\
             tier = [\"G1:host\"]\n\
             controls = []\n\n\
             [[gate.part]]\n\
             milestone = \"M2\"\n\
             status = \"{status}\"\n\
             measured = \"\"\n\
             evidence = []\n\
             recorded = {{ date = \"\", session = \"\", implemented_by = \"\" }}\n\
             detail = \"{detail}\"\n"
        )
    };
    let ctrl_toml = "schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-0950\"\n\
         seed = \"CX-530\"\n\
         gate = [\"GATE-KIN-08\"]\n\
         kind = \"mutation\"\n\
         target = \"frob-dyn::queue::reset_only_row_class_sort\"\n\
         defect = \"Assign worlds to row-count solve classes once at reset\"\n\
         expect = \"Quadruped crossing 8 <-> 16 active contacts violates class bound on GATE-KIN-08\"\n\
         feature = \"kin-k1\"\n\
         due = \"M2\"\n\
         state = \"runnable\"\n";

    // Positive: an N40-10 claim-reading blocked part has no recorded measurement yet,
    // so it does not require future-milestone plant features to exist on disk.
    let claim_gates = GateRegistry::parse_str(
        &gate_toml("blocked", "claim-reading: N16c-05"),
        "gates.toml",
    )
    .expect("parse claim-reading blocked gate");
    load_and_validate_with_known_answers(ctrl_toml, CONTROLS_PATH, None, &claim_gates, None, &root)
        .expect("claim-reading blocked gate must not trigger FeatureMissing for unbuilt M2 plant");

    // Negative controls: blocked with empty detail, empty claim-reading bead, or another
    // reason is treated as an active recorded part and MUST still report FeatureMissing.
    for bad_detail in ["", "claim-reading:", "hardware outage"] {
        let active_gates = GateRegistry::parse_str(&gate_toml("blocked", bad_detail), "gates.toml")
            .expect("parse non-claim-reading blocked gate");
        let findings = load_and_validate_with_known_answers(
            ctrl_toml,
            CONTROLS_PATH,
            None,
            &active_gates,
            None,
            &root,
        )
        .expect_err("non-claim-reading blocked gate must still require declared feature");
        assert!(
            findings
                .iter()
                .any(|f| f.reason == ControlReason::FeatureMissing),
            "detail=`{bad_detail}` expected FeatureMissing, got: {findings:?}"
        );
    }
}

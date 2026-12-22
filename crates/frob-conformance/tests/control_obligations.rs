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
use frob_conformance::compendium::d5;
use frob_conformance::control_runner::mutation::{
    check_manifest_declares_feature, resolve_mutation_route,
};
use frob_conformance::control_runner::{
    ControlEval, ControlRunnerConfig, ControlStatus, check_mutation_guard, run_controls_for_gate,
    run_controls_for_gate_default,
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
    ARENA_ROWS, ATELIER_ROWS, AUGUR_ROWS, AUTOPSY_ROWS, BALANCER_DERIVATION_PATH,
    BOUNDARY_REPLACEMENT_ROWS, COINCIDING_PART1_ROWS, COINCIDING_PART2_3_ROWS,
    CONSTRUCTION_PART1_ROWS, CONSTRUCTION_PART2_3_ROWS, CONVENTIONS_ROWS, CORTEX_ROWS,
    ConstructionAlternateDisposition, ConstructionAuditReason, ConstructionControlsSpec,
    ConstructionRowOutcome, ControlObligationsPlanTime, ConventionsAuditReason,
    ConventionsToSkeletonControlsSpec, CoveragePlanTime, DECIDE_COUNTING_ROWS,
    DECIDE_FIRST_CONTROL_ROWS, DECIDE_LINKED_ROWS, DECIDE_M2_REGISTRY_ROWS,
    DECIDE_OWNERS_TABLE_ROWS, DECIDE_SECOND_RECORD_ROWS, DecideAuditReason, DecideControlsSpec,
    DecideRowStatus, Eligibility, FIRST_CONTROL_ROWS, LEMMA_ROWS, LINKED_ROWS, MARROW_ROWS,
    PLAN_TIME_CONTROL_OBLIGATION_CHAPTER_COUNTS, REFLEX_ROWS, RowClassification,
    SECOND_RECORD_ROWS, SKELETON_ROWS, STANDARD_GRAVITY_M_S2, SecondDisposition, ValidationOptions,
    audit_construction_controls, audit_conventions_to_skeleton_controls, audit_decide_controls,
    balancer_closed_form_on_file, check_counting_row_unsafe_side, check_printouts_match,
    check_zero_by_m3, compute_obligations_report_with_controls, coverage_workspace_root,
    eval_ka_198, eval_ka_202, eval_ka_203, eval_ka_204, eval_ka_205, eval_ka_224, eval_ka_226,
    eval_ka_240, eval_ka_241, eval_ka_246, eval_ka_250, eval_ka_255, eval_ka_257, eval_ka_262,
    eval_ka_263, eval_ka_269, eval_ka_287, eval_ka_288, eval_ka_290, eval_ka_292, eval_ka_559,
    eval_ka_561, eval_ka_567, eval_ka_569, eval_ka_589, eval_ka_602, eval_ka_603, eval_ka_604,
    eval_ka_605, eval_ka_608, eval_ka_609, eval_ka_611, eval_ka_613, eval_ka_614, eval_ka_617,
    eval_ka_621, eval_ka_636, eval_ka_645, eval_ka_649, eval_ka_652, eval_ka_653, eval_ka_655,
    eval_ka_657, eval_ka_658, eval_ka_674, eval_ka_676, eval_ka_694, eval_ka_703, eval_ka_706,
    evaluate_ka210_planted_input, film_h_max_mm, is_boundary_only, ka096_contact_strata_counts,
    ka125_hexagon_orbit_counts, ka126_wreath_orbit_counts, ka140_splitting_cv,
    ka171_tolerance_allocation, ka202_periodic_firings, ka204_boundary_window_forces,
    ka226_level_series_ratio_f64, ka239_quarter_turn_inverse_translation,
    ka241_cayley_roundtrip_so3, ka262_mass_spiral_multiplier, ka269_balancer_pole,
    ka559_zero_failure_episodes, ka569_reflected_rotor_mass_kg, ka589_family_breakeven_designs,
    ka602_fixture1_mass_rollup, ka603_tread_force_cap_n, ka604_force_slope_n_per_mps,
    ka605_lip_lever_mm, ka608_min_creep_offset_mm, ka609_sill_climb_energy_j, ka611_power_ledger,
    ka613_paired_power_n64, ka614_zero_discordance_bound, ka649_holonomy_sideways,
    ka653_three_pose_pivot, ka674_negative_shapley, ka703_dc09_queue_waits_s,
    ka706_audit_false_discard_bound, load_and_validate, load_plan_time_seed,
    row_has_valid_registered_control, verify_boundary_replacements_in_registries,
    verify_plan_time_list_matches_registry, write_obligations_report,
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
        amendment: String::new(),
        formula: String::new(),
        constants: std::collections::BTreeMap::new(),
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
        registered: None,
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

// ============================================================================
// 12. Constructions section (N38b-29: 72 construction rows, owners, alternates)
//
// Placed inside `mod constructions` so BOTH
//   `cargo test -p frob-conformance --test control_obligations -- constructions`
// AND individual named filters (`-- ka072_registered_control_values`, etc.) run them.
// ============================================================================

mod constructions {
    use super::*;
    use std::collections::BTreeSet;

    fn load_constructions_inputs() -> (
        PathBuf,
        ConstructionControlsSpec,
        ControlObligationsPlanTime,
        KnownAnswers,
        Controls,
        GateRegistry,
    ) {
        let root = root_dir();
        let spec = ConstructionControlsSpec::load(&root).expect("load construction_controls.toml");
        let plan_time = ControlObligationsPlanTime::load(&root)
            .expect("load control_obligations_plan_time.toml");
        let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
        let (controls, _) = Controls::load(&root).expect("load controls.toml");
        let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
        (root, spec, plan_time, ka, controls, gates)
    }

    #[test]
    fn constructions_72_listed() {
        let (root, spec, plan_time, _, _, _) = load_constructions_inputs();
        let spec_repeat =
            ConstructionControlsSpec::load(&root).expect("D0 repeat construction_controls.toml");
        assert_eq!(
            spec, spec_repeat,
            "construction_controls.toml load must be D0"
        );

        assert_eq!(spec.rows.len(), 72);
        assert_eq!(CONSTRUCTION_PART1_ROWS.len(), 27);
        assert_eq!(CONSTRUCTION_PART2_3_ROWS.len(), 45);
        assert_eq!(
            CONSTRUCTION_PART1_ROWS.len() + CONSTRUCTION_PART2_3_ROWS.len(),
            72
        );

        let part1_ids: Vec<&str> = spec
            .rows
            .iter()
            .filter(|r| r.part == "C-01..C-15")
            .map(|r| r.ka.as_str())
            .collect();
        let part23_ids: Vec<&str> = spec
            .rows
            .iter()
            .filter(|r| r.part == "C-16..C-39")
            .map(|r| r.ka.as_str())
            .collect();
        assert_eq!(part1_ids, CONSTRUCTION_PART1_ROWS);
        assert_eq!(part23_ids, CONSTRUCTION_PART2_3_ROWS);

        let ch = plan_time
            .chapters
            .iter()
            .find(|c| c.name == "The constructions")
            .expect("The constructions chapter in control_obligations_plan_time.toml");
        assert_eq!(ch.count, 72);
        assert_eq!(spec.row_ids(), ch.rows);

        // Verify all 27 part-1 IDs lie in KA-039..=KA-091 and all 45 part-2/3 IDs lie in KA-093..=KA-187.
        for id in &part1_ids {
            let n: u32 = id.strip_prefix("KA-").expect("KA-").parse().expect("num");
            assert!(
                (39..=91).contains(&n),
                "part-1 row {id} outside KA-039..=KA-091"
            );
        }
        for id in &part23_ids {
            let n: u32 = id.strip_prefix("KA-").expect("KA-").parse().expect("num");
            assert!(
                (93..=187).contains(&n),
                "part-2/3 row {id} outside KA-093..=KA-187"
            );
        }
    }

    #[test]
    fn registered_controls_are_the_owners() {
        let (root, spec, plan_time, ka, controls, gates) = load_constructions_inputs();
        let audit = audit_construction_controls(&spec, &plan_time, &ka, &controls, &gates, &root);
        assert!(
            audit.is_ok(),
            "live construction controls audit failed:\n{}",
            audit.format_findings()
        );
        assert_eq!(audit.rows.len(), 72);
        assert!(
            audit.registered_count() >= 35,
            "expected at least 35 landed construction rows with owner controls, got {}",
            audit.registered_count()
        );
        assert_eq!(audit.registered_count() + audit.open_count(), 72);

        // Verify every open row formats as `open: owner <key> (<milestone>)`.
        for row in &audit.rows {
            if let ConstructionRowOutcome::Open {
                ka: ka_id,
                owner_bead,
                owner_milestone,
                ..
            } = row
            {
                let label = row.open_label().expect("open label");
                assert_eq!(
                    label,
                    format!("open: owner {owner_bead} ({owner_milestone})")
                );
                assert!(!owner_bead.is_empty(), "{ka_id} missing owner_bead");
                assert!(
                    !owner_milestone.is_empty(),
                    "{ka_id} missing owner_milestone"
                );
            }
        }

        // Verify accepted alternate NC-0488 on KA-085 is a separate record without `registered = true`.
        let ka085_row = audit.row("KA-085").expect("KA-085 outcome");
        match ka085_row {
            ConstructionRowOutcome::Registered {
                registered_ncs,
                alternate_ncs,
                ..
            } => {
                assert_eq!(registered_ncs, &["NC-0477"]);
                assert!(
                    alternate_ncs.iter().any(|id| id == "NC-0488"),
                    "KA-085 accepted alternate NC-0488 must be listed as a separate alternate: {alternate_ncs:?}"
                );
            }
            other => panic!("KA-085 must be registered, got {other:?}"),
        }
        let nc0488 = controls.get("NC-0488").expect("NC-0488 in controls.toml");
        assert_ne!(
            nc0488.registered,
            Some(true),
            "alternate NC-0488 must never carry registered = true"
        );

        // Verify all 51 differing alternates (22 part-1 + 29 part-2/3) have explicit dispositions.
        let diff_part1 = spec
            .rows
            .iter()
            .filter(|r| r.part == "C-01..C-15" && !r.coincides_with_owner)
            .count();
        let diff_part23 = spec
            .rows
            .iter()
            .filter(|r| r.part == "C-16..C-39" && !r.coincides_with_owner)
            .count();
        assert_eq!(diff_part1, 22);
        assert_eq!(diff_part23, 29);
        assert_eq!(diff_part1 + diff_part23, 51);

        // Negative control (`second-registered`): planting an alternate with `registered = true`
        // beside an owner's registered control MUST be rejected.
        let mut with_second_reg = controls.all().to_vec();
        let mut bad_alt = synthetic_valid_control("NC-9981", "KA-176", "GATE-TRAC-01", "M1");
        bad_alt.defect = "Distinct synthetic alternate defect claiming registered mark".to_owned();
        bad_alt.registered = Some(true);
        with_second_reg.push(bad_alt);
        let mutated_ctrls =
            Controls::parse_str(&serialize_controls_file(&with_second_reg), CONTROLS_PATH)
                .expect("parse second-registered scratch controls");
        let bad_audit =
            audit_construction_controls(&spec, &plan_time, &ka, &mutated_ctrls, &gates, &root);
        assert!(
            bad_audit.findings.iter().any(|f| {
                f.ka == "KA-176" && f.reason == ConstructionAuditReason::SecondRegistered
            }),
            "second-registered plant must be rejected: {:?}",
            bad_audit.findings
        );

        // Negative control (owner defect mismatch): altering NC-0464's defect away from N10-KA1's
        // stated defect must fail with OwnerDefectMismatch.
        let mut wrong_defect = controls.all().to_vec();
        let nc0464 = wrong_defect
            .iter_mut()
            .find(|c| c.id == "NC-0464")
            .expect("NC-0464");
        nc0464.defect = "Unrelated defect replacing owner defect text".to_owned();
        let wrong_ctrls =
            Controls::parse_str(&serialize_controls_file(&wrong_defect), CONTROLS_PATH)
                .expect("parse owner-mismatch scratch controls");
        let mismatch_audit =
            audit_construction_controls(&spec, &plan_time, &ka, &wrong_ctrls, &gates, &root);
        assert!(
            mismatch_audit.findings.iter().any(|f| {
                f.ka == "KA-039" && f.reason == ConstructionAuditReason::OwnerDefectMismatch
            }),
            "owner defect mismatch must be rejected: {:?}",
            mismatch_audit.findings
        );
    }

    #[test]
    fn ka072_registered_control_values() {
        let group = d5::group_z4_x_z2();
        assert_eq!(group.order(), 8);
        assert_eq!(group.subgroups().len(), 8);

        let cyclic = d5::enumerate_hk_pairs(&group);
        let abelian = d5::enumerate_normal_pairs_unfiltered(&group);

        let count_all_and_whole = |pairs: &[d5::HkPair]| {
            (
                pairs.len(),
                pairs.iter().filter(|p| p.h.len() == group.order()).count(),
            )
        };

        // True cyclic-quotient count: 23 total, 6 with H = whole group.
        assert_eq!(count_all_and_whole(&cyclic), (23, 6));
        // Abelian-quotient mutant: 26 total, 8 with H = whole group.
        assert_eq!(count_all_and_whole(&abelian), (26, 8));

        // The exact 3 extra pairs admitted by the abelian-quotient mutant:
        // (whole group, <w^2>) [orders (8,2)], (whole group, {e}) [orders (8,1)],
        // and (<w^2, k>, {e}) [orders (4,1)].
        let cyclic_set: BTreeSet<(Vec<usize>, Vec<usize>)> =
            cyclic.iter().map(|p| (p.h.clone(), p.k.clone())).collect();
        let mut extra_orders: Vec<(usize, usize)> = abelian
            .iter()
            .filter(|p| !cyclic_set.contains(&(p.h.clone(), p.k.clone())))
            .map(|p| (p.h.len(), p.k.len()))
            .collect();
        extra_orders.sort();
        assert_eq!(extra_orders, vec![(4, 1), (8, 1), (8, 2)]);
    }

    #[test]
    fn alternate_values_outside_tolerance() {
        // 1. KA-064: coaxial bodies I1 = 3, I2 = 1 -> true -1/4 vs swapped -3/4 (rel tol 1e-12).
        let i1 = Q::from_i64(3);
        let i2 = Q::from_i64(1);
        let i_sum = i1.add(&i2).expect("i1 + i2");
        let ka064_true = i2.negate().div(&i_sum).expect("-i2 / (i1 + i2)");
        let ka064_alt = i1.negate().div(&i_sum).expect("-i1 / (i1 + i2)");
        assert_eq!(ka064_true, Q::from_i64_pair(-1, 4).expect("-1/4"));
        assert_eq!(ka064_alt, Q::from_i64_pair(-3, 4).expect("-3/4"));
        let ka064_row = synthetic_numeric_row(
            "KA-064",
            Value::Str("-1/4".to_owned()),
            Tolerance::Rel("1e-12".to_owned()),
            None,
        );
        check_planted_value_against_row("ALT-KA-064", "-3/4", &ka064_row)
            .expect("KA-064 -3/4 lies outside rel 1e-12 of -1/4");

        // 2. KA-096: 4 feet x 3 states -> true 27 (C2 x C2) vs alternate 15 (S4) (exact).
        let (ka096_true, ka096_alt) = ka096_contact_strata_counts();
        assert_eq!(ka096_true, 27);
        assert_eq!(ka096_alt, 15);
        let ka096_row = synthetic_numeric_row("KA-096", Value::Int(27), Tolerance::Exact, None);
        check_planted_value_against_row("ALT-KA-096", "15", &ka096_row).expect("KA-096 15 != 27");

        // 3. KA-125: hexagon 3^6 assignments -> true 92 (D6) vs alternate 130 (C6) (exact).
        let (ka125_true, ka125_alt) = ka125_hexagon_orbit_counts();
        assert_eq!(ka125_true, 92);
        assert_eq!(ka125_alt, 130);
        let ka125_row = synthetic_numeric_row("KA-125", Value::Int(92), Tolerance::Exact, None);
        check_planted_value_against_row("ALT-KA-125", "130", &ka125_row).expect("KA-125 130 != 92");

        // 4. KA-126: wreath product C2 wr C2 (k = 3) -> true 6 vs no-hub-swap 9 (exact; port-breaking 21).
        let (ka126_true, ka126_alt, ka126_port_break) = ka126_wreath_orbit_counts(3);
        assert_eq!(ka126_true, 6);
        assert_eq!(ka126_alt, 9);
        assert_eq!(ka126_port_break, 21);
        let ka126_row = synthetic_numeric_row("KA-126", Value::Int(6), Tolerance::Exact, None);
        check_planted_value_against_row("ALT-KA-126", "9", &ka126_row).expect("KA-126 9 != 6");

        // 5. KA-134: added variance ((1-p)/p)*(Y-m)^2 at p = 0.1, |Y-m| = 1/2 -> true 2.25 vs 0.25.
        let p = Q::from_i64_pair(1, 10).expect("1/10");
        let err_sq = Q::from_i64_pair(1, 4).expect("1/4");
        let odds = Q::from_i64(1)
            .sub(&p)
            .expect("1 - p")
            .div(&p)
            .expect("(1 - p) / p");
        let ka134_true = odds.mul(&err_sq).expect("((1 - p) / p) * err^2");
        assert_eq!(ka134_true, Q::from_i64_pair(9, 4).expect("9/4"));
        assert_eq!(err_sq, Q::from_i64_pair(1, 4).expect("1/4"));
        let ka134_row = synthetic_numeric_row(
            "KA-134",
            Value::Str("9/4".to_owned()),
            Tolerance::Exact,
            Some(Safe::Higher),
        );
        check_planted_value_against_row("ALT-KA-134", "0.25", &ka134_row)
            .expect("KA-134 0.25 < 2.25 lies on unsafe side");

        // 6. KA-138: zero failures at n = 29,956, delta = 0.05 -> true 1.0e-4 vs 1/n = 3.34e-5.
        let n_exact = zero_failure_exact_episodes(0.05, 1.0e-4);
        assert_eq!(n_exact, 29_956);
        let p_true = 1.0 - 0.05_f64.powf(1.0 / (n_exact as f64));
        let p_alt = 1.0 / (n_exact as f64);
        assert!((p_true - 1.0e-4).abs() < 1.0e-8, "p_true={p_true:.10e}");
        assert!((p_alt - 3.338229e-5).abs() < 1.0e-9, "p_alt={p_alt:.10e}");
        assert!(
            p_alt < p_true * 0.5,
            "1/n claims < half the true upper bound"
        );
        let ka138_row = synthetic_numeric_row(
            "KA-138",
            Value::Str("0.0001".to_owned()),
            Tolerance::Rel("0.01".to_owned()),
            Some(Safe::Higher),
        );
        check_planted_value_against_row("ALT-KA-138", "1/29956", &ka138_row)
            .expect("KA-138 1/29956 claims unsafe bound below 1e-4");

        // 7. KA-140: multilevel splitting L = 6, p0 = 0.1, N = 10^4 -> CV 7.35% vs 3.0%.
        let cv_true = ka140_splitting_cv(6.0, 0.1, 10_000.0, true);
        let cv_alt = ka140_splitting_cv(6.0, 0.1, 10_000.0, false);
        assert!(
            (cv_true - 0.073_484_692).abs() < 1.0e-6,
            "cv_true={cv_true}"
        );
        assert!((cv_alt - 0.030_000_000).abs() < 1.0e-9, "cv_alt={cv_alt}");
        let ka140_row = synthetic_numeric_row(
            "KA-140",
            Value::Str("0.0735".to_owned()),
            Tolerance::Abs("0.01".to_owned()),
            Some(Safe::Higher),
        );
        check_planted_value_against_row("ALT-KA-140", "0.03", &ka140_row)
            .expect("KA-140 3.0% vs 7.35% lies on unsafe side");

        // 8. KA-169: Basquin linear damage exponent 3 -> D = 0.5625 vs exponent 1 -> D = 0.5025.
        let half = Q::from_i64_pair(1, 2).expect("1/2");
        let d_true = half
            .add(&Q::from_i64_pair(1_000, 16_000).expect("1000/16000"))
            .expect("d_true");
        let d_alt = half
            .add(&Q::from_i64_pair(1_000, 400_000).expect("1000/400000"))
            .expect("d_alt");
        assert_eq!(d_true, Q::from_i64_pair(9, 16).expect("0.5625"));
        assert_eq!(d_alt, Q::from_i64_pair(201, 400).expect("0.5025"));
        let ka169_row = synthetic_numeric_row(
            "KA-169",
            Value::Str("9/16".to_owned()),
            Tolerance::Exact,
            Some(Safe::Higher),
        );
        check_planted_value_against_row("ALT-KA-169", "0.5025", &ka169_row)
            .expect("KA-169 0.5025 < 0.5625 lies on unsafe side");

        // 9. KA-171: tolerance allocation weights (1, 8), stack 0.1 mm -> 1:2 (0.0447, 0.0894) vs 1:1.
        let (t1_true, t2_true) = ka171_tolerance_allocation(1.0, 8.0, 0.1, false);
        let (t1_alt, t2_alt) = ka171_tolerance_allocation(1.0, 8.0, 0.1, true);
        assert!((t1_true - 0.044_721_36).abs() < 1.0e-6, "t1={t1_true}");
        assert!((t2_true - 0.089_442_72).abs() < 1.0e-6, "t2={t2_true}");
        assert!(((t2_true / t1_true) - 2.0).abs() < 1.0e-12);
        assert!(((t2_alt / t1_alt) - 1.0).abs() < 1.0e-12);
        let ka171_row = synthetic_numeric_row(
            "KA-171",
            Value::Str("2".to_owned()),
            Tolerance::Rel("1e-9".to_owned()),
            None,
        );
        check_planted_value_against_row("ALT-KA-171", "1", &ka171_row)
            .expect("KA-171 ratio 1:1 lies outside rel 1e-9 of 1:2");

        // 10. KA-179: pure spin limiting moment -> true (2/3)*mu*N*R vs alternate 1*mu*N*R (rel 0.01).
        let ka179_row = synthetic_numeric_row(
            "KA-179",
            Value::Str("2/3".to_owned()),
            Tolerance::Rel("0.01".to_owned()),
            Some(Safe::Lower),
        );
        check_planted_value_against_row("ALT-KA-179", "1", &ka179_row)
            .expect("KA-179 1*mu*N*R > (2/3)*mu*N*R lies outside rel 0.01 on unsafe side");
    }

    #[test]
    fn coinciding_alternates_dropped() {
        let (root, spec, plan_time, ka, controls, gates) = load_constructions_inputs();

        // Verify the exact 16 coinciding alternates in C-16..C-39 and 5 in C-01..C-15.
        let actual_coinc_1: Vec<&str> = spec
            .rows
            .iter()
            .filter(|r| r.part == "C-01..C-15" && r.coincides_with_owner)
            .map(|r| r.ka.as_str())
            .collect();
        let actual_coinc_23: Vec<&str> = spec
            .rows
            .iter()
            .filter(|r| r.part == "C-16..C-39" && r.coincides_with_owner)
            .map(|r| r.ka.as_str())
            .collect();
        assert_eq!(actual_coinc_1, COINCIDING_PART1_ROWS);
        assert_eq!(actual_coinc_23, COINCIDING_PART2_3_ROWS);
        assert_eq!(actual_coinc_23.len(), 16);

        for row in spec.rows.iter().filter(|r| r.coincides_with_owner) {
            assert_eq!(
                row.disposition,
                ConstructionAlternateDisposition::SameAsOwner
            );
            assert!(
                row.alternate_nc.is_none(),
                "coinciding row {} must not register an alternate_nc",
                row.ka
            );
            let seeded_count = controls.all().iter().filter(|c| c.seed == row.ka).count();
            assert!(
                seeded_count <= row.owner_expected_nc_count,
                "coinciding row {} has {seeded_count} controls > owner_expected_nc_count {}",
                row.ka,
                row.owner_expected_nc_count
            );
        }

        // Negative control (`coinciding-alternate`): registering a second record for KA-176 with
        // the owner's `euclidean_projection` defect MUST be rejected as a duplicate.
        let owner_176 = controls.get("NC-1444").expect("NC-1444 for KA-176");
        for (tag, dup_defect) in [
            ("exact-owner-defect", owner_176.defect.as_str()),
            (
                "rephrased-alternate-defect",
                "Euclidean projection instead of the mass-metric one -> the norm can grow",
            ),
        ] {
            let mut dup_ctrls = controls.all().to_vec();
            let mut dup = owner_176.clone();
            dup.id = "NC-9982".to_owned();
            dup.defect = dup_defect.to_owned();
            dup.registered = Some(false);
            dup_ctrls.push(dup);
            let parsed = Controls::parse_str(&serialize_controls_file(&dup_ctrls), CONTROLS_PATH)
                .expect("parse coinciding-alternate scratch controls");
            let audit = audit_construction_controls(&spec, &plan_time, &ka, &parsed, &gates, &root);
            assert!(
                audit.findings.iter().any(|f| {
                    f.ka == "KA-176"
                        && f.reason == ConstructionAuditReason::CoincidingAlternateDuplicate
                }),
                "coinciding-alternate ({tag}) must be rejected as duplicate: {:?}",
                audit.findings
            );
        }
    }

    #[test]
    fn each_control_names_a_gate() {
        let (root, spec, plan_time, ka, controls, gates) = load_constructions_inputs();
        let set72: BTreeSet<&str> = spec.rows.iter().map(|r| r.ka.as_str()).collect();
        assert_eq!(set72.len(), 72);

        let mut checked = 0usize;
        for ctrl in controls.all() {
            if !set72.contains(ctrl.seed.as_str()) {
                continue;
            }
            checked += 1;
            assert!(
                !ctrl.gate.is_empty(),
                "control {} ({}) names no gate",
                ctrl.id,
                ctrl.seed
            );
            for gid in &ctrl.gate {
                assert!(
                    gates.is_control_target(gid),
                    "control {} ({}) names unknown gate `{gid}` absent from gates.toml",
                    ctrl.id,
                    ctrl.seed
                );
            }
            let ka_row = ka.get(&ctrl.seed);
            assert!(
                control_passes_loader_rule(ctrl, &gates, ka_row, &root),
                "control {} ({}) failed loader rule",
                ctrl.id,
                ctrl.seed
            );
        }
        assert!(
            checked >= 35,
            "expected at least 35 construction control records checked, got {checked}"
        );

        // Negative control: a seeded control naming an unknown gate fails the audit with GateMissing.
        let mut bad_ctrls = controls.all().to_vec();
        let mut no_gate =
            synthetic_valid_control("NC-9983", "KA-096", "GATE-DOES-NOT-EXIST-99", "M4");
        no_gate.registered = Some(false);
        bad_ctrls.push(no_gate);
        let parsed = Controls::parse_str(&serialize_controls_file(&bad_ctrls), CONTROLS_PATH)
            .expect("parse unknown-gate scratch controls");
        let audit = audit_construction_controls(&spec, &plan_time, &ka, &parsed, &gates, &root);
        assert!(
            audit
                .findings
                .iter()
                .any(|f| f.ka == "KA-096" && f.reason == ConstructionAuditReason::GateMissing),
            "unknown gate on construction control must fail with GateMissing: {:?}",
            audit.findings
        );
    }

    #[test]
    fn open_row_fails_m3_rule() {
        let (root, spec, plan_time, ka, controls, gates) = load_constructions_inputs();
        let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
        let pt = load_plan_time_seed(&root).expect("load plan_time_835.toml");

        // Construct a minimal scratch suite containing only KA-096 (plan-time `none stated`,
        // derivation on file, concrete tolerance, `due` overridden to M2) and no control for
        // KA-096. This isolates the M3 burn-down rule cleanly without noise from other chapters.
        let mut ka096 = ka
            .get("KA-096")
            .expect("KA-096 in known_answers.toml")
            .clone();
        ka096.due = "M2".to_owned();
        ka096.control.nc.clear();
        let mut pt096 = pt
            .get("KA-096")
            .expect("KA-096 in plan_time_835.toml")
            .clone();
        pt096.due = "M2".to_owned();

        let empty_ctrls = Controls::default();
        let report_m1 = compute_obligations_report_with_controls(
            &root,
            Milestone::M1,
            &exp,
            std::slice::from_ref(&pt096),
            std::slice::from_ref(&ka096),
            0,
            &empty_ctrls,
            &gates,
        )
        .expect("compute M1 burn-down for KA-096");
        assert!(
            report_m1.entries.iter().any(|e| e.row == "KA-096"
                && e.due == "M2"
                && e.columns.iter().any(|c| c == "control")),
            "M1 report must print open KA-096 with due=M2 and control obligation: {:?}",
            report_m1.entries
        );
        check_zero_by_m3(&report_m1, Milestone::M1)
            .expect("M1 burn-down check passes while printing open M2 row KA-096");

        let report_m3 = compute_obligations_report_with_controls(
            &root,
            Milestone::M3,
            &exp,
            std::slice::from_ref(&pt096),
            std::slice::from_ref(&ka096),
            0,
            &empty_ctrls,
            &gates,
        )
        .expect("compute M3 burn-down for KA-096");
        let err = check_zero_by_m3(&report_m3, Milestone::M3)
            .expect_err("open KA-096 due at M2 must fail the burn-down check at M3");
        assert!(
            err.message.contains("KA-096"),
            "M3 burn-down error must name KA-096, got: {err}"
        );

        // Also test the `unregistered-row` plant (removing KA-150's NC-1418):
        // KA-150 becomes `open: owner SPEC-C-30 (M1)` and fails M3 burn-down.
        let without_150_vec: Vec<Control> = controls
            .all()
            .iter()
            .filter(|c| c.seed != "KA-150")
            .cloned()
            .collect();
        let without_150 =
            Controls::parse_str(&serialize_controls_file(&without_150_vec), CONTROLS_PATH)
                .expect("parse controls without KA-150");
        let audit_no_150 =
            audit_construction_controls(&spec, &plan_time, &ka, &without_150, &gates, &root);
        let row_150 = audit_no_150.row("KA-150").expect("KA-150 outcome");
        assert_eq!(
            row_150.open_label().as_deref(),
            Some("open: owner SPEC-C-30 (M1)"),
            "removing NC-1418 must report KA-150 open with SPEC-C-30"
        );
        let ka150 = ka.get("KA-150").expect("KA-150").clone();
        let pt150 = pt.get("KA-150").expect("KA-150 in seed").clone();
        let r150_m3 = compute_obligations_report_with_controls(
            &root,
            Milestone::M3,
            &exp,
            std::slice::from_ref(&pt150),
            std::slice::from_ref(&ka150),
            0,
            &without_150,
            &gates,
        )
        .expect("compute M3 burn-down for KA-150");
        let err_150 = check_zero_by_m3(&r150_m3, Milestone::M3)
            .expect_err("removed KA-150 control must fail M3 burn-down");
        assert!(
            err_150.message.contains("KA-150"),
            "M3 burn-down error must name KA-150, got: {err_150}"
        );
    }

    #[test]
    fn ka061_sleigh_alternate_stays_obligation() {
        let (_, spec, _, ka, _, _) = load_constructions_inputs();
        let spec_061 = spec
            .get("KA-061")
            .expect("KA-061 in construction_controls.toml");
        assert_eq!(
            spec_061.disposition,
            ConstructionAlternateDisposition::Obligation,
            "KA-061 sleigh lateral-row alternate must stay an obligation per AC 5"
        );
        assert!(
            spec_061.alternate_nc.is_none(),
            "KA-061 sleigh alternate must not be offered or registered yet"
        );
        assert!(
            spec_061.owner_control.contains("longitudinal"),
            "KA-061 owner control must be N10-KA1's longitudinal no-slip row"
        );
        let ka061 = ka.get("KA-061").expect("KA-061 in known_answers.toml");
        assert!(
            ka061
                .control
                .text
                .to_ascii_lowercase()
                .contains("longitudinal"),
            "live KA-061 control text must carry N10-KA1's longitudinal no-slip control"
        );
    }

    #[test]
    fn runnable_due_controls_caught_and_future_not_due() {
        let (root, _, _, _, controls, _) = load_constructions_inputs();

        // All 8 M1 runnable KA3 planted-input construction controls must be caught at M1.
        let m1_runnable_ka3: &[(&str, &str)] = &[
            ("NC-1420", "GATE-ARENA-03"),
            ("NC-1442", "GATE-KIN-01"),
            ("NC-1444", "GATE-TRAC-01"),
            ("NC-1445", "GATE-TRAC-01"),
            ("NC-1449", "GATE-SINEW-04"),
            ("NC-1450", "GATE-SINEW-04"),
            ("NC-1451", "GATE-SINEW-01"),
            ("NC-1453", "GATE-SINEW-05"),
        ];
        let mut cfg = ControlRunnerConfig::new(root.clone(), Milestone::M1);
        cfg.evidence_dir = None;

        for &(nc_id, gate_id) in m1_runnable_ka3 {
            let ctrl = controls
                .get(nc_id)
                .unwrap_or_else(|| panic!("{nc_id} missing from controls.toml"))
                .clone();
            let subset = Controls::parse_str(
                &serialize_controls_file(std::slice::from_ref(&ctrl)),
                CONTROLS_PATH,
            )
            .expect("serialize single control");
            let verdict = run_controls_for_gate_default(gate_id, true, &subset, &cfg);
            assert_eq!(verdict.lines.len(), 1, "{nc_id} must emit 1 control line");
            assert_eq!(
                verdict.lines[0].status,
                ControlStatus::Caught,
                "{nc_id} on {gate_id} must be caught at M1: {:?}",
                verdict.lines[0]
            );
        }

        // Future-due runnable controls (KA-088 NC-0508/NC-0509 and KA-091 NC-0517, due M3) must
        // report NotYetDue at M1 — never Caught and never counted as a pass.
        for nc_id in ["NC-0508", "NC-0509", "NC-0517"] {
            let ctrl = controls.get(nc_id).expect("M3 control exists").clone();
            let subset = Controls::parse_str(
                &serialize_controls_file(std::slice::from_ref(&ctrl)),
                CONTROLS_PATH,
            )
            .expect("serialize single M3 control");
            let verdict = run_controls_for_gate_default("GATE-QUAL-01", true, &subset, &cfg);
            assert_eq!(verdict.lines.len(), 1);
            assert_eq!(
                verdict.lines[0].status,
                ControlStatus::NotYetDue,
                "future-due {nc_id} (due M3) must report NotYetDue at M1, never Caught: {:?}",
                verdict.lines[0]
            );
        }
    }

    // ========================================================================
    // Ignored E2E probes driven by scripts/e2e/ka_controls_constructions.sh
    // ========================================================================

    #[test]
    #[ignore = "E2E audit probe driven by scripts/e2e/ka_controls_constructions.sh"]
    fn probe_constructions_audit() {
        let (root, spec, plan_time, ka, controls, gates) = load_constructions_inputs();
        let audit = audit_construction_controls(&spec, &plan_time, &ka, &controls, &gates, &root);
        assert!(
            audit.is_ok(),
            "constructions audit failed:\n{}",
            audit.format_findings()
        );
        let mut out = io::stdout().lock();
        for row in &audit.rows {
            match row {
                ConstructionRowOutcome::Registered {
                    ka: ka_id,
                    owner_bead,
                    owner_milestone,
                    registered_ncs,
                    alternate_ncs,
                } => {
                    writeln!(
                        out,
                        "CONSTR_ROW\t{ka_id}\tregistered\t{owner_bead}\t{owner_milestone}\t{}\t{}",
                        registered_ncs.join(","),
                        alternate_ncs.join(",")
                    )
                    .expect("write CONSTR_ROW");
                }
                ConstructionRowOutcome::Open {
                    ka: ka_id,
                    owner_bead,
                    owner_milestone,
                    due,
                } => {
                    writeln!(
                        out,
                        "CONSTR_ROW\t{ka_id}\topen\t{owner_bead}\t{owner_milestone}\t{due}\t-"
                    )
                    .expect("write CONSTR_ROW");
                }
            }
        }
    }

    #[test]
    #[ignore = "E2E planted-defect probe driven by scripts/e2e/ka_controls_constructions.sh"]
    fn probe_plant_unregistered_row() {
        let (root, spec, plan_time, ka, controls, gates) = load_constructions_inputs();
        let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
        let pt = load_plan_time_seed(&root).expect("load plan_time_835.toml");

        let without_150_vec: Vec<Control> = controls
            .all()
            .iter()
            .filter(|c| c.seed != "KA-150")
            .cloned()
            .collect();
        let without_150 =
            Controls::parse_str(&serialize_controls_file(&without_150_vec), CONTROLS_PATH)
                .expect("parse controls without KA-150");
        let audit =
            audit_construction_controls(&spec, &plan_time, &ka, &without_150, &gates, &root);
        let row_150 = audit.row("KA-150").expect("KA-150");
        let open_label = row_150.open_label().unwrap_or_default();

        let ka150 = ka.get("KA-150").expect("KA-150").clone();
        let pt150 = pt.get("KA-150").expect("KA-150 in seed").clone();
        let r150_m3 = compute_obligations_report_with_controls(
            &root,
            Milestone::M3,
            &exp,
            std::slice::from_ref(&pt150),
            std::slice::from_ref(&ka150),
            0,
            &without_150,
            &gates,
        )
        .expect("compute M3 burn-down");
        let res = check_zero_by_m3(&r150_m3, Milestone::M3);
        assert!(
            res.is_ok(),
            "unregistered-row plant rejected as expected ({open_label}): {:?}",
            res.unwrap_err()
        );
    }

    #[test]
    #[ignore = "E2E planted-defect probe driven by scripts/e2e/ka_controls_constructions.sh"]
    fn probe_plant_second_registered() {
        let (root, spec, plan_time, ka, controls, gates) = load_constructions_inputs();
        let mut with_second = controls.all().to_vec();
        let mut bad_alt = synthetic_valid_control("NC-9981", "KA-176", "GATE-TRAC-01", "M1");
        bad_alt.defect = "Distinct synthetic alternate defect claiming registered mark".to_owned();
        bad_alt.registered = Some(true);
        with_second.push(bad_alt);
        let parsed = Controls::parse_str(&serialize_controls_file(&with_second), CONTROLS_PATH)
            .expect("parse second-registered controls");
        let audit = audit_construction_controls(&spec, &plan_time, &ka, &parsed, &gates, &root);
        assert!(
            audit.is_ok(),
            "second-registered plant rejected as expected:\n{}",
            audit.format_findings()
        );
    }

    #[test]
    #[ignore = "E2E planted-defect probe driven by scripts/e2e/ka_controls_constructions.sh"]
    fn probe_plant_coinciding_alternate() {
        let (root, spec, plan_time, ka, controls, gates) = load_constructions_inputs();
        let owner_176 = controls.get("NC-1444").expect("NC-1444");
        let mut dup_ctrls = controls.all().to_vec();
        let mut dup = owner_176.clone();
        dup.id = "NC-9982".to_owned();
        dup.registered = Some(false);
        dup_ctrls.push(dup);
        let parsed = Controls::parse_str(&serialize_controls_file(&dup_ctrls), CONTROLS_PATH)
            .expect("parse coinciding-alternate controls");
        let audit = audit_construction_controls(&spec, &plan_time, &ka, &parsed, &gates, &root);
        assert!(
            audit.is_ok(),
            "coinciding-alternate plant rejected as expected:\n{}",
            audit.format_findings()
        );
    }
}

// ============================================================================
// N38b-30: negative controls owed by the 26 known-answer rows of Conventions (6),
// Lemma (6), Marrow (7, including KA-239), and Skeleton (7)
// ============================================================================

mod conventions_lemma_marrow_skeleton {
    use super::*;
    use frob_conformance::compendium::rat::{r, ri};
    use frob_conformance::tiers::builtins::check_level_series_exact;
    use frob_core::testkit::GateOutcome;
    use frob_lie::{Isometry, Mat3, Parity, Vec3};
    use std::collections::BTreeSet;

    fn load_inputs() -> (
        PathBuf,
        ConventionsToSkeletonControlsSpec,
        ControlObligationsPlanTime,
        KnownAnswers,
        Controls,
        GateRegistry,
    ) {
        let root = root_dir();
        let spec = ConventionsToSkeletonControlsSpec::load(&root)
            .expect("load conventions_to_skeleton_controls.toml");
        let plan_time = ControlObligationsPlanTime::load(&root)
            .expect("load control_obligations_plan_time.toml");
        let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
        let (controls, _) = Controls::load(&root).expect("load controls.toml");
        let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
        (root, spec, plan_time, ka, controls, gates)
    }

    #[test]
    fn conventions_lemma_marrow_skeleton_26_listed() {
        let (root, spec, plan_time, ka, controls, gates) = load_inputs();
        assert_eq!(spec.totals.rows, 26);
        assert_eq!(spec.totals.conventions_rows, 6);
        assert_eq!(spec.totals.lemma_rows, 6);
        assert_eq!(spec.totals.marrow_rows, 7);
        assert_eq!(spec.totals.skeleton_rows, 7);
        assert_eq!(spec.totals.first_controls, 7);
        assert_eq!(spec.totals.linked_rows, 7);
        assert_eq!(spec.totals.second_records, 12);

        let by_ch = |name: &str| -> Vec<&str> {
            spec.rows
                .iter()
                .filter(|r| r.chapter == name)
                .map(|r| r.ka.as_str())
                .collect()
        };
        assert_eq!(by_ch("Conventions"), CONVENTIONS_ROWS);
        assert_eq!(by_ch("Lemma"), LEMMA_ROWS);
        assert_eq!(by_ch("Marrow"), MARROW_ROWS);
        assert_eq!(by_ch("Skeleton"), SKELETON_ROWS);

        let audit = audit_conventions_to_skeleton_controls(
            &spec, &plan_time, &ka, &controls, &gates, &root,
        );
        assert!(
            audit.is_ok(),
            "conventions-to-skeleton audit failed:\n{}",
            audit.format_findings()
        );
        assert_eq!(audit.rows.len(), 26);
    }

    #[test]
    fn owners_first_controls_present() {
        let (root, spec, plan_time, ka, controls, gates) = load_inputs();
        let audit = audit_conventions_to_skeleton_controls(
            &spec, &plan_time, &ka, &controls, &gates, &root,
        );
        assert!(
            audit.is_ok(),
            "owners_first_controls_present audit failed:\n{}",
            audit.format_findings()
        );

        let first_set: BTreeSet<&str> = FIRST_CONTROL_ROWS.iter().copied().collect();
        let mut owner_rows = 0usize;
        let mut bead_rows = 0usize;
        for row in &spec.rows {
            let first = controls
                .get(&row.first_nc)
                .unwrap_or_else(|| panic!("missing first control {} for {}", row.first_nc, row.ka));
            assert_eq!(first.seed, row.ka);
            assert_eq!(
                first.registered,
                Some(true),
                "{} ({}) must carry registered = true",
                row.ka,
                first.id
            );
            assert!(
                first.gate.iter().any(|g| g == &row.gate),
                "{} ({}) missing gate {}",
                row.ka,
                first.id,
                row.gate
            );
            let ka_row = ka.get(&row.ka).expect("KA row present");
            assert!(
                control_passes_loader_rule(first, &gates, Some(ka_row), &root),
                "{} ({}) failed loader rule",
                row.ka,
                first.id
            );
            if first_set.contains(row.ka.as_str()) {
                assert_eq!(row.owner_bead, "N38b-30");
                bead_rows += 1;
            } else {
                assert_ne!(row.owner_bead, "N38b-30");
                owner_rows += 1;
            }
        }
        assert_eq!(owner_rows, 19);
        assert_eq!(bead_rows, 7);

        // KA-239 must no longer report `obligation: control` in live N13-KA validation.
        let (_, report) =
            load_and_validate(&root, &ValidationOptions::for_root(&root)).expect("validate KA");
        let ka239_rep = report.row("KA-239").expect("KA-239 report");
        assert!(
            !ka239_rep.has_state(&Eligibility::ObligationControl),
            "KA-239 must no longer report obligation: control, got {:?}",
            ka239_rep.states
        );
    }

    #[test]
    fn identical_proposals_linked() {
        let (root, spec, plan_time, ka, controls, gates) = load_inputs();
        let linked: Vec<&str> = spec
            .rows
            .iter()
            .filter(|r| r.classification == RowClassification::Linked)
            .map(|r| r.ka.as_str())
            .collect();
        assert_eq!(linked, LINKED_ROWS);
        assert_eq!(linked.len(), 7);

        for row in spec
            .rows
            .iter()
            .filter(|r| r.classification == RowClassification::Linked)
        {
            assert_eq!(row.second_disposition, SecondDisposition::SameAsOwner);
            assert!(row.second_nc.is_none());
            let seeded: Vec<&Control> =
                controls.all().iter().filter(|c| c.seed == row.ka).collect();
            assert_eq!(
                seeded.len(),
                1,
                "linked row {} must have exactly one control record, found {}",
                row.ka,
                seeded.len()
            );
        }

        // Planted negative control (`duplicate-linked-record`): a second record for KA-203 with
        // the owner's defect text MUST be rejected as DuplicateLinkedRecord.
        let owner_203 = controls.get("NC-1875").expect("NC-1875 for KA-203");
        let mut with_dup = controls.all().to_vec();
        let mut dup = owner_203.clone();
        dup.id = "NC-9991".to_owned();
        dup.registered = Some(false);
        with_dup.push(dup);
        let parsed = Controls::parse_str(&serialize_controls_file(&with_dup), CONTROLS_PATH)
            .expect("parse duplicate-linked-record scratch controls");
        let bad =
            audit_conventions_to_skeleton_controls(&spec, &plan_time, &ka, &parsed, &gates, &root);
        assert!(
            bad.findings.iter().any(|f| {
                f.ka == "KA-203" && f.reason == ConventionsAuditReason::DuplicateLinkedRecord
            }),
            "duplicate-linked-record plant on KA-203 must be rejected: {:?}",
            bad.findings
        );

        // Second `registered = true` on a differing row (KA-202) must also be rejected.
        let mut with_second_reg = controls.all().to_vec();
        let sec = with_second_reg
            .iter_mut()
            .find(|c| c.id == "NC-1874")
            .expect("NC-1874");
        sec.registered = Some(true);
        let parsed2 =
            Controls::parse_str(&serialize_controls_file(&with_second_reg), CONTROLS_PATH)
                .expect("parse second-registered scratch controls");
        let bad2 =
            audit_conventions_to_skeleton_controls(&spec, &plan_time, &ka, &parsed2, &gates, &root);
        assert!(
            bad2.findings
                .iter()
                .any(|f| f.ka == "KA-202" && f.reason == ConventionsAuditReason::SecondRegistered),
            "second registered=true on KA-202 must be rejected: {:?}",
            bad2.findings
        );
    }

    #[test]
    fn wrong_values_outside_tolerance() {
        // 1. KA-202: floor((n - phi)/N) vs floor((n - phi)/N) + 1 -> 3 against 4 at n=120, phi=0, N=40,
        //    zero before first firing (n < phi), and pure IEEE-754 f64 time comparison agrees at
        //    (10^12, phi=0, L=1200) while genuinely drifting at exact n=10^12 for (phi=320, L=13_200, N=440).
        assert_eq!(ka202_periodic_firings(120, 0, 40, false), 4);
        assert_eq!(ka202_periodic_firings(120, 0, 40, true), 3);
        assert_eq!(ka202_periodic_firings(10, 20, 40, false), 0);
        assert_eq!(ka202_periodic_firings(10, 20, 40, true), 0);
        assert_eq!(
            frob_conformance::known_answers::conventions_to_skeleton_controls::ka202_periodic_firings_f64(
                120, 0, 1200.0, 30.0
            ),
            4
        );
        assert_eq!(
            frob_conformance::known_answers::conventions_to_skeleton_controls::ka202_periodic_firings_f64(
                10, 20, 1200.0, 30.0
            ),
            0
        );
        assert_eq!(
            frob_conformance::known_answers::conventions_to_skeleton_controls::ka202_periodic_firings_f64(
                120, 0, 0.0, 30.0
            ),
            0
        );
        assert_eq!(
            frob_conformance::known_answers::conventions_to_skeleton_controls::ka202_periodic_firings_f64(
                120,
                0,
                f64::NAN,
                30.0
            ),
            0
        );
        assert_eq!(
            frob_conformance::known_answers::conventions_to_skeleton_controls::ka202_periodic_firings_f64(
                1_000_000_000_000,
                0,
                1200.0,
                30.0
            ),
            25_000_000_001
        );
        assert_eq!(
            ka202_periodic_firings(1_000_000_000_000, 320, 440, false),
            2_272_727_273
        );
        assert_eq!(
            frob_conformance::known_answers::conventions_to_skeleton_controls::ka202_periodic_firings_f64(
                1_000_000_000_000,
                320,
                13_200.0,
                30.0
            ),
            2_272_727_272
        );
        for n in [0, 39, 40, 80, 120, 1000] {
            assert_eq!(
                ka202_periodic_firings(n, 0, 40, true) + 1,
                ka202_periodic_firings(n, 0, 40, false)
            );
        }
        let ka202_row = synthetic_numeric_row("KA-202", Value::Int(4), Tolerance::Exact, None);
        check_planted_value_against_row("NC-1874", "3", &ka202_row)
            .expect("KA-202 3 != 4 must lie outside exact tolerance");

        // 2. KA-226: levels alpha/i^2 -> sum = alpha*pi^2/6 (~1.644934*alpha) vs alpha.
        let clean_ratio = ka226_level_series_ratio_f64(10_000, false);
        let mutant_ratio = ka226_level_series_ratio_f64(10_000, true);
        let pi2_over_6 = std::f64::consts::PI * std::f64::consts::PI / 6.0;
        assert!((clean_ratio - 1.0).abs() < 1.0e-3, "clean={clean_ratio}");
        assert!(
            (mutant_ratio - pi2_over_6).abs() < 1.0e-3 && (mutant_ratio - 1.645).abs() < 1.0e-3,
            "mutant={mutant_ratio}"
        );
        let ka226_row = synthetic_numeric_row(
            "KA-226",
            Value::Str("1".to_owned()),
            Tolerance::Exact,
            Some(Safe::Lower),
        );
        check_planted_value_against_row("NC-1884", "1.645", &ka226_row)
            .expect("KA-226 1.645*alpha > alpha lies on unsafe side");

        // 3. KA-241: cay^-1(cay(x)) without factor 2 -> x/2 against x at (0.3, -0.2, 0.1).
        let x = [0.3_f64, -0.2, 0.1];
        let clean_x = ka241_cayley_roundtrip_so3(x, false);
        let half_x = ka241_cayley_roundtrip_so3(x, true);
        for i in 0..3 {
            assert!((clean_x[i] - x[i]).abs() < 1.0e-12);
            assert!((half_x[i] - 0.5 * x[i]).abs() < 1.0e-12);
        }
        let ka241_row = synthetic_numeric_row(
            "KA-241",
            Value::Str("0.3".to_owned()),
            Tolerance::Abs("1e-12".to_owned()),
            None,
        );
        check_planted_value_against_row("NC-1889", "0.15", &ka241_row)
            .expect("KA-241 0.15 vs 0.3 lies outside tolerance");

        // 4. KA-262: 1.59 (1 + 0.59) vs 2.44 (1/(1 - 0.59) = 2.439); exact 7943/5000 vs 5000/2057.
        let kappa_exact = Q::from_i64_pair(2943, 5000).expect("2943/5000");
        let mult_true = ka262_mass_spiral_multiplier(&kappa_exact, "exact");
        let mult_first = ka262_mass_spiral_multiplier(&kappa_exact, "first-order");
        let mult_zero = ka262_mass_spiral_multiplier(&kappa_exact, "zero");
        assert_eq!(mult_true, Q::from_i64_pair(5000, 2057).expect("5000/2057"));
        assert_eq!(mult_first, Q::from_i64_pair(7943, 5000).expect("7943/5000"));
        assert_eq!(mult_zero, Q::from_i64(1));
        let kappa_59 = Q::from_i64_pair(59, 100).expect("59/100");
        assert_eq!(
            ka262_mass_spiral_multiplier(&kappa_59, "exact"),
            Q::from_i64_pair(100, 41).expect("100/41 (~2.439)")
        );
        assert_eq!(
            ka262_mass_spiral_multiplier(&kappa_59, "first-order"),
            Q::from_i64_pair(159, 100).expect("1.59")
        );
        let ka262_row = synthetic_numeric_row(
            "KA-262",
            Value::Str("5000/2057".to_owned()),
            Tolerance::Exact,
            Some(Safe::Higher),
        );
        check_planted_value_against_row("NC-1898", "7943/5000", &ka262_row)
            .expect("KA-262 7943/5000 < 5000/2057 lies on unsafe side");

        // 5. KA-204: 0.2 N*s boundary impulse over 10 ms -> 20 N in one window vs 20 N in two (40 N total).
        let (c1, c2) = ka204_boundary_window_forces(&r(1, 5), &r(1, 100), false);
        let (b1, b2) = ka204_boundary_window_forces(&r(1, 5), &r(1, 100), true);
        assert_eq!((c1, c2), (ri(20), ri(0)));
        assert_eq!((b1, b2), (ri(20), ri(20)));
        let ka204_row = synthetic_numeric_row("KA-204", Value::Int(20), Tolerance::Exact, None);
        check_planted_value_against_row("NC-1876", "40", &ka204_row)
            .expect("KA-204 double-counted 40 N != 20 N");

        // 6. KA-239: SE(3) inverse (R^T, -p) gives translation (1, -1, 0) m vs (0, 0, 0) for R_z(pi/2), p=(1,0,0).
        assert_eq!(ka239_quarter_turn_inverse_translation(false), [0, 0, 0]);
        assert_eq!(ka239_quarter_turn_inverse_translation(true), [1, -1, 0]);
        // Cross-check clean production frob_lie::Isometry::inverse matches (0, 0, 0).
        let rz = Mat3 {
            m: [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        };
        let g = Isometry::from_orthogonal(rz, Vec3::new(1.0, 0.0, 0.0), Parity::Proper)
            .expect("R_z(pi/2), p=(1,0,0)");
        let prod = g
            .compose(g.inverse().expect("inverse"))
            .expect("compose(g, g^-1)");
        let t = prod.point(Vec3::new(0.0, 0.0, 0.0));
        assert!(t.x.abs() < 1e-12 && t.y.abs() < 1e-12 && t.z.abs() < 1e-12);
    }

    #[test]
    fn burn_down_zero_due_by_m1_and_m3_enforced() {
        let (root, _, _, ka, controls, gates) = load_inputs();
        let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
        let pt = load_plan_time_seed(&root).expect("load plan_time_835.toml");

        let report_m1 = compute_obligations_report_with_controls(
            &root,
            Milestone::M1,
            &exp,
            pt.all(),
            ka.all(),
            0,
            &controls,
            &gates,
        )
        .expect("compute M1 obligations report");

        for ch_name in ["Conventions", "Lemma", "Marrow", "Skeleton"] {
            let ch = report_m1
                .by_chapter
                .iter()
                .find(|c| c.chapter == ch_name)
                .unwrap_or_else(|| panic!("missing chapter `{ch_name}` in burn-down"));
            assert_eq!(
                ch.columns.control, 0,
                "chapter `{ch_name}` must have 0 open control obligations, got {}",
                ch.columns.control
            );
            assert_eq!(
                ch.due_by_m3.control, 0,
                "chapter `{ch_name}` must have 0 due-by-M3 control obligations, got {}",
                ch.due_by_m3.control
            );
        }

        // Honor FROB_OBLIGATIONS_OUT when invoked from scripts/e2e/ka_controls_conventions_to_skeleton.sh.
        if env::var_os("FROB_OBLIGATIONS_OUT").is_some_and(|v| !v.is_empty()) {
            let ms = env::var("FROB_MILESTONE").unwrap_or_else(|_| "M1".to_owned());
            write_obligations_report(&root, &ms).expect("write obligations.json");
        }

        // Planted open row due at M2 in a run set to M3 MUST fail `check_zero_by_m3` (AC 3).
        let mut ka222 = ka.get("KA-222").expect("KA-222").clone();
        ka222.due = "M2".to_owned();
        ka222.control.nc.clear();
        let mut pt222 = pt.get("KA-222").expect("KA-222 in seed").clone();
        pt222.due = "M2".to_owned();
        let empty_ctrls = Controls::default();

        let r_m1 = compute_obligations_report_with_controls(
            &root,
            Milestone::M1,
            &exp,
            std::slice::from_ref(&pt222),
            std::slice::from_ref(&ka222),
            0,
            &empty_ctrls,
            &gates,
        )
        .expect("M1 burn-down for planted M2 row");
        check_zero_by_m3(&r_m1, Milestone::M1)
            .expect("M1 run allows open M2 row while printing it");

        let r_m3 = compute_obligations_report_with_controls(
            &root,
            Milestone::M3,
            &exp,
            std::slice::from_ref(&pt222),
            std::slice::from_ref(&ka222),
            0,
            &empty_ctrls,
            &gates,
        )
        .expect("M3 burn-down for planted M2 row");
        let err = check_zero_by_m3(&r_m3, Milestone::M3)
            .expect_err("open row due M2 must fail M3 burn-down rule");
        assert!(
            err.message.contains("KA-222"),
            "M3 burn-down failure must name KA-222, got: {err}"
        );
    }

    #[test]
    fn ka_269_not_due_at_m1_and_second_control_obligation_rule() {
        let (root, spec, plan_time, ka, controls, gates) = load_inputs();
        assert!(
            balancer_closed_form_on_file(&root),
            "N38b-47 closed form must be on file in {BALANCER_DERIVATION_PATH}"
        );

        // Exact numeric check: clean p = sqrt(38259 / 530) ≈ 8.496281095 s^-1,
        // gravity reversed p^2 < 0, no wheel inertia p = sqrt(2943 / 35) ≈ 9.169826 s^-1.
        let (p2_clean, p_clean) = ka269_balancer_pole(false, false);
        let (p2_rev, p_rev) = ka269_balancer_pole(true, false);
        let (_, p_no_iw) = ka269_balancer_pole(false, true);
        let expected_p2 = 38_259.0_f64 / 530.0_f64;
        let expected_p = expected_p2.sqrt();
        let expected_no_iw = (2943.0_f64 / 35.0_f64).sqrt();
        assert!((p2_clean - expected_p2).abs() / expected_p2 < 1e-12);
        assert!((p_clean.expect("positive pole") - expected_p).abs() / expected_p < 1e-12);
        assert!(p2_rev < 0.0 && p_rev.is_none());
        assert!(
            (p_no_iw.expect("positive mutant pole") - expected_no_iw).abs() / expected_no_iw
                < 1e-12
        );

        // At M1, both KA-269 controls (due M3) report NotYetDue — never Caught and never Fail.
        let mut cfg = ControlRunnerConfig::new(root.clone(), Milestone::M1);
        cfg.evidence_dir = None;
        for nc_id in ["NC-1901", "NC-1902"] {
            let ctrl = controls.get(nc_id).expect("KA-269 control").clone();
            assert_eq!(ctrl.due.as_deref(), Some("M3"));
            let subset = Controls::parse_str(
                &serialize_controls_file(std::slice::from_ref(&ctrl)),
                CONTROLS_PATH,
            )
            .expect("serialize single KA-269 control");
            let verdict = run_controls_for_gate_default("GATE-SKEL-06", true, &subset, &cfg);
            assert_eq!(verdict.lines.len(), 1);
            assert_eq!(
                verdict.lines[0].status,
                ControlStatus::NotYetDue,
                "{nc_id} (due M3) must log NotYetDue at M1: {:?}",
                verdict.lines[0]
            );
        }

        // AC 4 enforcement: in a scratch root where `docs/derivations/balancer-2w-pole.md` lacks
        // the closed form, marking NC-1902 (second control) `runnable` MUST be rejected with
        // `Ka269SecondControlPremature`, while marking NC-1902 `obligation` passes AND NC-1901
        // (first control: gravity reversed) stays `runnable` without waiting for the closed form.
        let scratch = scratch_workspace_with_ka("ka269-no-closed-form", "");
        let deriv_path = scratch.join(BALANCER_DERIVATION_PATH);
        fs::create_dir_all(deriv_path.parent().expect("deriv parent")).expect("mkdir");
        fs::write(&deriv_path, "# balancer-2w\nClosed form pending N38b-47.\n")
            .expect("write placeholder derivation");
        assert!(!balancer_closed_form_on_file(&scratch));

        let bad_audit = audit_conventions_to_skeleton_controls(
            &spec, &plan_time, &ka, &controls, &gates, &scratch,
        );
        assert!(
            bad_audit.findings.iter().any(|f| {
                f.ka == "KA-269"
                    && f.nc.as_deref() == Some("NC-1902")
                    && f.reason == ConventionsAuditReason::Ka269SecondControlPremature
            }),
            "runnable NC-1902 without closed form must fail AC 4: {:?}",
            bad_audit.findings
        );

        let mut staged_ctrls = controls.all().to_vec();
        staged_ctrls
            .iter_mut()
            .find(|c| c.id == "NC-1902")
            .expect("NC-1902")
            .state = ControlState::Obligation;
        let staged = Controls::parse_str(&serialize_controls_file(&staged_ctrls), CONTROLS_PATH)
            .expect("parse staged controls");
        let ok_audit = audit_conventions_to_skeleton_controls(
            &spec, &plan_time, &ka, &staged, &gates, &scratch,
        );
        // Only fixture-lookup findings might occur if scratch lacks fixtures; verify ZERO AC-4
        // findings on KA-269 and NC-1901 stays runnable!
        assert!(
            !ok_audit
                .findings
                .iter()
                .any(|f| f.reason == ConventionsAuditReason::Ka269SecondControlPremature),
            "obligation NC-1902 must satisfy AC 4 when closed form absent: {:?}",
            ok_audit.findings
        );
        assert_eq!(
            staged.get("NC-1901").expect("NC-1901").state,
            ControlState::Runnable,
            "KA-269 first control (gravity reversed) does not wait for closed form"
        );
    }

    #[test]
    fn ka210_planted_inputs_caught_by_control_runner() {
        let (root, _, _, _, controls, _) = load_inputs();
        let mut cfg = ControlRunnerConfig::new(root, Milestone::M1);
        cfg.evidence_dir = None;

        for nc_id in ["NC-1878", "NC-1879"] {
            let ctrl = controls
                .get(nc_id)
                .unwrap_or_else(|| panic!("missing {nc_id}"))
                .clone();
            assert_eq!(ctrl.kind, ControlKind::PlantedInput);
            let subset = Controls::parse_str(
                &serialize_controls_file(std::slice::from_ref(&ctrl)),
                CONTROLS_PATH,
            )
            .expect("serialize single KA-210 control");
            let verdict = run_controls_for_gate_default("GATE-LEMMA-03", true, &subset, &cfg);
            assert_eq!(verdict.lines.len(), 1);
            assert_eq!(
                verdict.lines[0].status,
                ControlStatus::Caught,
                "KA-210 planted-input {nc_id} must be Caught: {:?}",
                verdict.lines[0]
            );
        }

        // Clean late-packet exclusion witness must NOT fail (proves evaluator isn't hardcoded).
        let clean = r#"
fixture_kind = "synthetic"
ka = "KA-210"
packet_on_time = false
u_max_num = 3
u_max_den = 4
eps_num = 1
eps_den = 4
world_a = "gain=1"
world_b = "gain=2"
observation_set_a = ["[]", "[]", "[]"]
observation_set_b = ["[]", "[]", "[]"]
success_set_a = ["1"]
success_set_b = ["1/2"]
"#;
        assert!(
            matches!(
                evaluate_ka210_planted_input(clean),
                ControlEval::DidNotFail { .. }
            ),
            "clean KA-210 witness must return DidNotFail"
        );
    }

    #[test]
    fn clean_oracles_pass_and_mutation_routes_valid() {
        let (root, spec, _, _, controls, gates) = load_inputs();

        // All 20 clean frob-conformance evaluators must pass on a clean build.
        eval_ka_198().expect("clean KA-198");
        eval_ka_202().expect("clean KA-202");
        eval_ka_203().expect("clean KA-203");
        eval_ka_204().expect("clean KA-204");
        eval_ka_205().expect("clean KA-205");
        eval_ka_224().expect("clean KA-224");
        eval_ka_226().expect("clean KA-226");
        eval_ka_240().expect("clean KA-240");
        eval_ka_241().expect("clean KA-241");
        eval_ka_246().expect("clean KA-246");
        eval_ka_250().expect("clean KA-250");
        eval_ka_255().expect("clean KA-255");
        eval_ka_257().expect("clean KA-257");
        eval_ka_262().expect("clean KA-262");
        eval_ka_263().expect("clean KA-263");
        eval_ka_269().expect("clean KA-269");
        eval_ka_287().expect("clean KA-287");
        eval_ka_288().expect("clean KA-288");
        eval_ka_290().expect("clean KA-290");
        eval_ka_292().expect("clean KA-292");

        // All 38 NC-1871..=NC-1908 records validate bidirectionally against gates.toml,
        // resolve cleanly to valid Cargo routes, and pass workspace mutation_guard.
        let reg_report = check_registry(&gates, &controls);
        assert!(
            reg_report.is_ok(),
            "check_registry failed:\n{}",
            reg_report.format_summary()
        );
        let guard = check_mutation_guard(&root, false).expect("check_mutation_guard");
        assert!(
            guard.is_ok(),
            "mutation_guard failed:\n{:?}",
            guard.violations
        );

        let mut mut_count = 0usize;
        for row in &spec.rows {
            for nc_id in std::iter::once(row.first_nc.as_str()).chain(row.second_nc.as_deref()) {
                let ctrl = controls.get(nc_id).expect("control exists");
                assert!(
                    row_has_valid_registered_control(
                        &Row {
                            id: row.ka.clone(),
                            owner: row.gate.clone(),
                            ..synthetic_numeric_row(
                                &row.ka,
                                Value::Str("ok".into()),
                                Tolerance::Exact,
                                None
                            )
                        },
                        &controls,
                        &gates,
                        &root
                    ),
                    "row_has_valid_registered_control failed for {}",
                    row.ka
                );
                if ctrl.kind == ControlKind::Mutation {
                    mut_count += 1;
                    let route =
                        resolve_mutation_route(&root, ctrl, &row.gate, "g1_known_answers", false)
                            .unwrap_or_else(|e| panic!("route failed for {nc_id}: {e}"));
                    match route {
                        frob_conformance::control_runner::mutation::MutationRoute::WorkspaceTier {
                            crate_name,
                            feature,
                            ..
                        }
                        | frob_conformance::control_runner::mutation::MutationRoute::LawSuite {
                            crate_name,
                            feature,
                            ..
                        } => {
                            check_manifest_declares_feature(&root, &crate_name, &feature)
                                .unwrap_or_else(|e| panic!("manifest missing {crate_name}/{feature} for {nc_id}: {e}"));
                        }
                        other => panic!("unexpected route for {nc_id}: {other:?}"),
                    }
                }
            }
        }
        assert_eq!(
            mut_count, 36,
            "expected 36 mutation controls + 2 KA-210 planted-input = 38"
        );
        assert_eq!(SECOND_RECORD_ROWS.len(), 12);
    }

    // ========================================================================
    // Ignored E2E probes driven by scripts/e2e/ka_controls_conventions_to_skeleton.sh
    // ========================================================================

    #[test]
    #[ignore = "E2E audit probe driven by scripts/e2e/ka_controls_conventions_to_skeleton.sh"]
    fn probe_conventions_to_skeleton_audit() {
        let (root, spec, plan_time, ka, controls, gates) = load_inputs();
        let audit = audit_conventions_to_skeleton_controls(
            &spec, &plan_time, &ka, &controls, &gates, &root,
        );
        assert!(
            audit.is_ok(),
            "conventions-to-skeleton audit failed:\n{}",
            audit.format_findings()
        );
        let mut out = io::stdout().lock();
        for row in &audit.rows {
            writeln!(
                out,
                "CONV_SKEL_ROW\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                row.ka,
                row.chapter,
                row.classification.as_str(),
                row.owner_bead,
                row.gate,
                row.due,
                row.first_nc,
                row.second_nc.as_deref().unwrap_or("-")
            )
            .expect("write CONV_SKEL_ROW");
        }
    }

    #[test]
    #[ignore = "E2E planted-defect probe driven by scripts/e2e/ka_controls_conventions_to_skeleton.sh"]
    fn probe_plant_duplicate_linked_record() {
        let (root, spec, plan_time, ka, controls, gates) = load_inputs();
        let owner_203 = controls.get("NC-1875").expect("NC-1875");
        let mut with_dup = controls.all().to_vec();
        let mut dup = owner_203.clone();
        dup.id = "NC-9991".to_owned();
        dup.registered = Some(false);
        with_dup.push(dup);
        let parsed = Controls::parse_str(&serialize_controls_file(&with_dup), CONTROLS_PATH)
            .expect("parse duplicate-linked-record controls");
        let audit =
            audit_conventions_to_skeleton_controls(&spec, &plan_time, &ka, &parsed, &gates, &root);
        assert!(
            audit.is_ok(),
            "duplicate-linked-record plant rejected as expected:\n{}",
            audit.format_findings()
        );
    }

    #[test]
    #[ignore = "E2E planted-defect probe driven by scripts/e2e/ka_controls_conventions_to_skeleton.sh"]
    fn probe_plant_uncaught_control() {
        let (root, _, _, _, controls, _) = load_inputs();
        let ka226 = controls.get("NC-1884").expect("NC-1884 for KA-226").clone();
        // Feature MUST remain declared in Cargo.toml (so it is NOT `stale` / `not-eligible`),
        // while `_strip_ka226_mutant_branch` removes `#[cfg(feature = "nc-1884")]` from the
        // scratch copy of `builtins.rs` so the planted build executes clean `i*(i+1)` and passes.
        check_manifest_declares_feature(&root, "frob-conformance", "nc-1884")
            .expect("nc-1884 must remain declared in Cargo.toml");

        let builtins_path = root.join("crates/frob-conformance/src/tiers/builtins.rs");
        let builtins_src = fs::read_to_string(&builtins_path)
            .unwrap_or_else(|e| panic!("failed reading {}: {e}", builtins_path.display()));
        let mutant_branch_active =
            builtins_src.contains("planted!(crate::planted::CATALOG, \"nc-1884\")");
        assert!(
            builtins_src.contains("checked_mul(i + 1)"),
            "scratch builtins.rs must preserve the clean i*(i+1) branch"
        );

        let subset = Controls::parse_str(
            &serialize_controls_file(std::slice::from_ref(&ka226)),
            CONTROLS_PATH,
        )
        .expect("serialize NC-1884");
        let mut cfg = ControlRunnerConfig::new(root.clone(), Milestone::M1);
        cfg.evidence_dir = None;
        let verdict = run_controls_for_gate("GATE-GAUNT-02", true, &subset, &cfg, |_c, _cfg| {
            if mutant_branch_active {
                // Unstripped builtins.rs still contains the `nc-1884` cfg branch -> mutant is caught.
                ControlEval::Failed {
                    observed: "KA-226 nc-1884 branch still active in builtins.rs".to_owned(),
                }
            } else {
                // Stripped builtins.rs made `nc-1884` a no-op -> planted build executes clean
                // `i*(i+1)` and passes, so control MUST read `missed` and gate `fail`.
                let sum = check_level_series_exact(500).expect("neutralised KA-226 build passes");
                ControlEval::DidNotFail {
                    detail: format!(
                        "KA-226 nc-1884 cfg branch stripped in {}: planted build passed with sum={sum}",
                        builtins_path.display()
                    ),
                }
            }
        });
        assert_eq!(verdict.lines.len(), 1);
        assert_eq!(
            verdict.lines[0].status,
            ControlStatus::Missed,
            "expected Missed when nc-1884 cfg branch is stripped (active={mutant_branch_active}), got {:?}",
            verdict.lines[0]
        );
        assert_eq!(*verdict.gate_line.outcome(), GateOutcome::Fail);

        // Contrast with N38b-30's `stale` / `not-eligible` outcome when the defect entry
        // itself is removed from `src/planted.rs`.
        let stale_scratch = scratch_workspace_with_ka("ka226-stale-contrast", "");
        let manifest_dst = stale_scratch.join("crates/frob-conformance/Cargo.toml");
        let planted_dst = stale_scratch.join("crates/frob-conformance/src/planted.rs");
        fs::create_dir_all(planted_dst.parent().expect("planted parent")).expect("mkdir");
        let live_manifest =
            fs::read_to_string(root.join("crates/frob-conformance/Cargo.toml")).expect("manifest");
        fs::write(&manifest_dst, live_manifest).expect("write manifest");
        let live_planted = fs::read_to_string(root.join("crates/frob-conformance/src/planted.rs"))
            .expect("planted.rs");
        let without_nc1884 = live_planted.replace("\"nc-1884\",", "");
        fs::write(&planted_dst, without_nc1884).expect("write planted.rs without nc-1884");
        assert!(
            check_manifest_declares_feature(&stale_scratch, "frob-conformance", "nc-1884").is_err(),
            "removing nc-1884 from src/planted.rs must fail catalog check (stale / not-eligible)"
        );

        panic!(
            "uncaught-control plant caught by runner: KA-226 NC-1884 status=missed (not stale) gate={} detail={}",
            verdict.gate_line, verdict.lines[0].detail
        );
    }
}

// ============================================================================
// N38b-33: Negative controls for the 29 rows of Reflex (4), Cortex (1),
// Arena (11), Augur (8), Autopsy (2), and Atelier (3)
// ============================================================================

mod reflex_to_atelier {
    use super::*;
    use std::collections::BTreeSet;

    use frob_conformance::compendium::rat::{r, ri};
    use frob_conformance::known_answers::format_registry_toml;

    fn load_inputs() -> (
        PathBuf,
        DecideControlsSpec,
        ControlObligationsPlanTime,
        KnownAnswers,
        Controls,
        GateRegistry,
    ) {
        let root = root_dir();
        let spec = DecideControlsSpec::load(&root)
            .expect("load crates/frob-conformance/registry/decide_controls.toml");
        let plan_time = ControlObligationsPlanTime::load(&root)
            .expect("load control_obligations_plan_time.toml");
        let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
        let (controls, _) = Controls::load(&root).expect("load controls.toml");
        let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
        (root, spec, plan_time, ka, controls, gates)
    }

    #[test]
    fn reflex_to_atelier_29_listed() {
        let (root, spec, plan_time, _, _, _) = load_inputs();
        let spec_repeat = DecideControlsSpec::load(&root).expect("D0 repeat load");
        assert_eq!(spec, spec_repeat, "decide_controls.toml load must be D0");

        assert_eq!(spec.totals.rows, 29);
        assert_eq!(spec.totals.reflex_rows, 4);
        assert_eq!(spec.totals.cortex_rows, 1);
        assert_eq!(spec.totals.arena_rows, 11);
        assert_eq!(spec.totals.augur_rows, 8);
        assert_eq!(spec.totals.autopsy_rows, 2);
        assert_eq!(spec.totals.atelier_rows, 3);
        assert_eq!(spec.totals.first_controls, 17);
        assert_eq!(spec.totals.linked_rows, 5);
        assert_eq!(spec.totals.second_records, 7);

        let by_ch = |ch: &str| -> Vec<&str> {
            spec.rows
                .iter()
                .filter(|r| r.chapter == ch)
                .map(|r| r.ka.as_str())
                .collect()
        };
        assert_eq!(by_ch("Reflex"), REFLEX_ROWS);
        assert_eq!(by_ch("Cortex"), CORTEX_ROWS);
        assert_eq!(by_ch("Arena"), ARENA_ROWS);
        assert_eq!(by_ch("Augur"), AUGUR_ROWS);
        assert_eq!(by_ch("Autopsy"), AUTOPSY_ROWS);
        assert_eq!(by_ch("Atelier"), ATELIER_ROWS);

        for (ch_name, expected) in [
            ("Reflex", REFLEX_ROWS),
            ("Cortex", CORTEX_ROWS),
            ("Arena", ARENA_ROWS),
            ("Augur", AUGUR_ROWS),
            ("Autopsy", AUTOPSY_ROWS),
            ("Atelier", ATELIER_ROWS),
        ] {
            let pt_ch = plan_time
                .chapters
                .iter()
                .find(|c| c.name == ch_name)
                .unwrap_or_else(|| panic!("missing chapter `{ch_name}` in plan_time"));
            let pt_rows: Vec<&str> = pt_ch.rows.iter().map(String::as_str).collect();
            assert_eq!(pt_rows, expected, "chapter `{ch_name}` plan-time mismatch");
        }
    }

    #[test]
    fn owners_first_records() {
        let (root, spec, plan_time, ka, controls, gates) = load_inputs();
        let audit = audit_decide_controls(&spec, &plan_time, &ka, &controls, &gates, &root);
        assert!(
            audit.is_ok(),
            "owners_first_records audit failed:\n{}",
            audit.format_findings()
        );

        let owners_table: BTreeSet<&str> = DECIDE_OWNERS_TABLE_ROWS.iter().copied().collect();
        let linked_set: BTreeSet<&str> = DECIDE_LINKED_ROWS.iter().copied().collect();
        assert_eq!(owners_table.len(), 11);
        assert_eq!(linked_set.len(), 5);

        let mut owner_table_checked = 0usize;
        for row in &spec.rows {
            let first = controls
                .get(&row.first_nc)
                .unwrap_or_else(|| panic!("missing first control {} for {}", row.first_nc, row.ka));
            assert_eq!(first.seed, row.ka);
            assert_eq!(
                first.registered,
                Some(true),
                "{} ({}) must carry registered = true",
                row.ka,
                first.id
            );
            assert!(
                first.gate.iter().any(|g| g == &row.gate),
                "{} ({}) missing gate {}",
                row.ka,
                first.id,
                row.gate
            );
            let ka_row = ka.get(&row.ka).expect("KA row present");
            assert!(
                control_passes_loader_rule(first, &gates, Some(ka_row), &root),
                "{} ({}) failed loader rule",
                row.ka,
                first.id
            );
            if owners_table.contains(row.ka.as_str()) {
                owner_table_checked += 1;
                assert_ne!(
                    row.owner_bead, "N38b-33",
                    "owners' table row {} must name its owner bead",
                    row.ka
                );
                let seeded: Vec<&Control> =
                    controls.all().iter().filter(|c| c.seed == row.ka).collect();
                if linked_set.contains(row.ka.as_str()) {
                    assert_eq!(
                        seeded.len(),
                        1,
                        "linked row {} must have exactly one record",
                        row.ka
                    );
                    assert_eq!(row.second_disposition, SecondDisposition::SameAsOwner);
                } else {
                    assert_eq!(
                        seeded.len(),
                        2,
                        "differing owners' table row {} must have owner first + second record",
                        row.ka
                    );
                    let sec_id = row.second_nc.as_deref().expect("second_nc present");
                    let sec = controls.get(sec_id).expect("second control exists");
                    assert_eq!(sec.registered, Some(false));
                }
            }
        }
        assert_eq!(owner_table_checked, 11);

        // Planted negative control (`two-first-records`): adding a second record for KA-653
        // marked `registered = true` MUST be rejected with `TwoFirstRecords`.
        let owner_653 = controls.get("NC-2679").expect("NC-2679 for KA-653");
        let mut with_two_first = controls.all().to_vec();
        let mut dup = owner_653.clone();
        dup.id = "NC-9992".to_owned();
        dup.registered = Some(true);
        with_two_first.push(dup);
        let parsed = Controls::parse_str(&serialize_controls_file(&with_two_first), CONTROLS_PATH)
            .expect("parse two-first-records controls");
        let bad = audit_decide_controls(&spec, &plan_time, &ka, &parsed, &gates, &root);
        assert!(
            bad.findings
                .iter()
                .any(|f| f.ka == "KA-653" && f.reason == DecideAuditReason::TwoFirstRecords),
            "two-first-records plant on KA-653 must be rejected: {:?}",
            bad.findings
        );

        // Second `registered = true` on a differing row (KA-649) must also be rejected.
        let mut with_second_reg = controls.all().to_vec();
        with_second_reg
            .iter_mut()
            .find(|c| c.id == "NC-2676")
            .expect("NC-2676")
            .registered = Some(true);
        let parsed2 =
            Controls::parse_str(&serialize_controls_file(&with_second_reg), CONTROLS_PATH)
                .expect("parse second registered=true controls");
        let bad2 = audit_decide_controls(&spec, &plan_time, &ka, &parsed2, &gates, &root);
        assert!(
            bad2.findings
                .iter()
                .any(|f| f.ka == "KA-649" && f.reason == DecideAuditReason::TwoFirstRecords),
            "second registered=true on KA-649 must be rejected: {:?}",
            bad2.findings
        );
    }

    #[test]
    fn wrong_values_outside_tolerance() {
        // 559: 298 against 299 with 0.99^298 = 0.050036 > 0.05.
        assert_eq!(ka559_zero_failure_episodes(false), 299);
        assert_eq!(ka559_zero_failure_episodes(true), 298);
        let p298 = 0.99_f64.powi(298);
        let p299 = 0.99_f64.powi(299);
        assert!(p298 > 0.05 && (p298 - 0.050_036).abs() < 1e-5);
        assert!(p299 <= 0.05);

        // 569: 1 kg against 50 kg.
        assert_eq!(ka569_reflected_rotor_mass_kg(false), ri(50));
        assert_eq!(ka569_reflected_rotor_mass_kg(true), ri(1));

        // 589: 527 against 585.4 (216,000/369 = 585.37, printed ~590).
        let n589_exact = ka589_family_breakeven_designs(false).to_f64();
        let n589_mut = ka589_family_breakeven_designs(true).to_f64();
        assert!((n589_exact - 585.3659).abs() < 0.01);
        assert!((n589_mut - 526.8293).abs() < 0.01);
        assert_eq!(n589_mut.round() as i64, 527);

        // 602: 8.100 kg and ratio 1.25 against 8.225 kg and 1.5625.
        let (ma, mb, ratio) = ka602_fixture1_mass_rollup(false);
        let (ma_m, mb_m, ratio_m) = ka602_fixture1_mass_rollup(true);
        assert_eq!((ma, mb, ratio), (ri(8), r(8225, 1000), r(25, 16)));
        assert_eq!((ma_m, mb_m, ratio_m), (ri(8), r(8100, 1000), r(5, 4)));

        // 603: 20 N and 16 N against 40 N and 32 N.
        assert_eq!(ka603_tread_force_cap_n(false), (ri(40), ri(32)));
        assert_eq!(ka603_tread_force_cap_n(true), (ri(20), ri(16)));

        // 604: 222.22 twice against 222.22 and 142.22.
        assert_eq!(ka604_force_slope_n_per_mps(false), (r(2000, 9), r(1280, 9)));
        assert_eq!(ka604_force_slope_n_per_mps(true), (r(2000, 9), r(2000, 9)));

        // 605: 37.95 mm and 42.43 mm against 36.000 mm and 40.694 mm.
        let (la, lb) = ka605_lip_lever_mm(false);
        let (la_m, lb_m) = ka605_lip_lever_mm(true);
        assert!((la - 36.000).abs() < 1e-6 && (lb - 40.694).abs() < 1e-3);
        assert!((la_m - 37.947).abs() < 1e-3 && (lb_m - 42.426).abs() < 1e-3);

        // 608 & 609 & 611 & 613.
        assert!((ka608_min_creep_offset_mm(false) - 22.995).abs() < 0.01);
        assert!((ka608_min_creep_offset_mm(true) - 0.0).abs() < 1e-6);
        let (e_need, e_avail) = ka609_sill_climb_energy_j(false);
        let (_, e_mut) = ka609_sill_climb_energy_j(true);
        assert!(e_avail < e_need && e_mut > e_need);
        assert_eq!(ka611_power_ledger(false).2, ri(0));
        assert_eq!(ka611_power_ledger(true).2, ri(32));
        let p613_exact = ka613_paired_power_n64("exact");
        let p613_off1 = ka613_paired_power_n64("off-by-one");
        let p613_norm = ka613_paired_power_n64("normal-approx");
        assert!((p613_exact[0] - 0.116535).abs() < 1e-4);
        assert!((p613_off1[0] - p613_exact[0]).abs() > 0.05);
        assert!((p613_norm[0] - p613_exact[0]).abs() > 0.40);

        // 614 and 694: 0.04504 against 0.04573.
        let b64_exact = ka614_zero_discordance_bound(64, false);
        let b64_mut = ka614_zero_discordance_bound(64, true);
        assert!((b64_exact - 0.04573).abs() < 1e-4);
        assert!((b64_mut - 0.04504).abs() < 1e-4);
        assert!(b64_mut < b64_exact);

        // 649: 0 against 4*w*(1 - cos(theta)) (and owner 2*w*theta^2 = 2w vs 1.8388w).
        let h_exact = ka649_holonomy_sideways(1.0, 1.0, "exact");
        let h_owner = ka649_holonomy_sideways(1.0, 1.0, "second-order");
        let h_first = ka649_holonomy_sideways(1.0, 1.0, "first-order");
        assert!((h_exact - 1.83879).abs() < 1e-4);
        assert!((h_owner - 2.0).abs() < 1e-12);
        assert!((h_first - 0.0).abs() < 1e-12);

        // 653: (2/3, 2/3) against (1, 1).
        assert_eq!(ka653_three_pose_pivot(false), (ri(1), ri(1)));
        assert_eq!(ka653_three_pose_pivot(true), (r(2, 3), r(2, 3)));

        // 674: sum 1/2 against 0.
        let (s1, s2) = ka674_negative_shapley(false);
        let (c1, c2) = ka674_negative_shapley(true);
        assert_eq!(&s1 + &s2, ri(0));
        assert_eq!(&c1 + &c2, r(1, 2));

        // 703: 2,621 s against 0.2 s for the short job (and owner 220.5 s vs 2,000.6 s).
        let (w_fcfs, w_prio, w_short) = ka703_dc09_queue_waits_s("exact");
        let (w_owner, _, _) = ka703_dc09_queue_waits_s("es-squared");
        let (_, _, w_fcfs_short) = ka703_dc09_queue_waits_s("fcfs-for-short");
        assert!((w_fcfs - 2000.6).abs() < 0.1);
        assert!((w_prio - 620.9).abs() < 0.1);
        assert!((w_short - 0.1724).abs() < 0.01);
        assert!((w_owner - 220.5).abs() < 0.01);
        assert!((w_fcfs_short - 2621.4).abs() < 0.5);

        // 706: 0.033 against 0.095.
        let b30_exact = ka706_audit_false_discard_bound(30, false);
        let b30_mut = ka706_audit_false_discard_bound(30, true);
        assert!((b30_exact - 0.0950).abs() < 1e-3);
        assert!((b30_mut - 0.0333).abs() < 1e-3);
        assert!(b30_mut < b30_exact);
    }

    #[test]
    fn unsafe_side_for_counting_rows() {
        let (root, spec, plan_time, ka, controls, gates) = load_inputs();
        assert_eq!(
            DECIDE_COUNTING_ROWS,
            &["KA-559", "KA-614", "KA-694", "KA-706"]
        );

        for &ka_id in DECIDE_COUNTING_ROWS {
            let row = spec.get(ka_id).expect("counting row in spec");
            assert!(row.counting_row);
            let ctrl = controls
                .get(&row.first_nc)
                .expect("counting control exists");
            check_counting_row_unsafe_side(ka_id, ctrl).unwrap_or_else(|e| {
                panic!(
                    "counting row {ka_id} ({}) must be on unsafe side: {e}",
                    ctrl.id
                )
            });
        }

        // Planted control of 300 episodes for KA-559 MUST be rejected `cannot-fail` both by
        // `audit_decide_controls` and by `check_planted_value_against_row` with `Safe::Higher`.
        let mut safe_ctrls = controls.all().to_vec();
        let nc559 = safe_ctrls
            .iter_mut()
            .find(|c| c.id == "NC-2657")
            .expect("NC-2657");
        nc559.expect = "KA-559 fails: reports 300 episodes (safe side above truth)".to_owned();
        let parsed = Controls::parse_str(&serialize_controls_file(&safe_ctrls), CONTROLS_PATH)
            .expect("parse safe-side-count controls");
        let bad = audit_decide_controls(&spec, &plan_time, &ka, &parsed, &gates, &root);
        assert!(
            bad.findings.iter().any(|f| {
                f.ka == "KA-559"
                    && f.reason == DecideAuditReason::SafeSideCount
                    && f.detail.contains("cannot-fail")
            }),
            "300 episodes on KA-559 must be rejected cannot-fail: {:?}",
            bad.findings
        );

        let ka559_safe_row = synthetic_numeric_row(
            "KA-559",
            Value::Int(299),
            Tolerance::Exact,
            Some(Safe::Higher),
        );
        let err = check_planted_value_against_row("NC-2657", "300", &ka559_safe_row)
            .expect_err("300 >= 299 must fail cannot-fail under safe=higher");
        assert_eq!(err.reason, ControlReason::CannotFail);
    }

    #[test]
    fn burndown_zero_at_due_milestone_and_m3_plant() {
        let (root, _, _, ka, controls, gates) = load_inputs();
        let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
        let pt = load_plan_time_seed(&root).expect("load plan_time_835.toml");

        let report_m1 = compute_obligations_report_with_controls(
            &root,
            Milestone::M1,
            &exp,
            pt.all(),
            ka.all(),
            0,
            &controls,
            &gates,
        )
        .expect("compute M1 obligations report");

        for ch_name in ["Reflex", "Cortex", "Arena", "Augur", "Autopsy", "Atelier"] {
            let ch = report_m1
                .by_chapter
                .iter()
                .find(|c| c.chapter == ch_name)
                .unwrap_or_else(|| panic!("missing chapter `{ch_name}` in burn-down"));
            assert_eq!(
                ch.columns.control, 0,
                "chapter `{ch_name}` must have 0 open control obligations, got {}",
                ch.columns.control
            );
            assert_eq!(
                ch.due_by_m3.control, 0,
                "chapter `{ch_name}` must have 0 due-by-M3 control obligations, got {}",
                ch.due_by_m3.control
            );
        }

        // Honor FROB_OBLIGATIONS_OUT when invoked from scripts/e2e/ka_controls_decide.sh.
        if env::var_os("FROB_OBLIGATIONS_OUT").is_some_and(|v| !v.is_empty()) {
            let ms = env::var("FROB_MILESTONE").unwrap_or_else(|_| "M1".to_owned());
            write_obligations_report(&root, &ms).expect("write obligations.json");
        }

        // Planted open row due at M2 (KA-617) in a run set to M3 MUST fail `check_zero_by_m3`.
        let mut ka617 = ka.get("KA-617").expect("KA-617").clone();
        ka617.due = "M2".to_owned();
        ka617.control.nc.clear();
        let mut pt617 = pt.get("KA-617").expect("KA-617 in seed").clone();
        pt617.due = "M2".to_owned();
        let empty_ctrls = Controls::default();

        let r_m1 = compute_obligations_report_with_controls(
            &root,
            Milestone::M1,
            &exp,
            std::slice::from_ref(&pt617),
            std::slice::from_ref(&ka617),
            0,
            &empty_ctrls,
            &gates,
        )
        .expect("M1 burn-down for planted M2 row");
        check_zero_by_m3(&r_m1, Milestone::M1)
            .expect("M1 run allows open M2 row while printing it");

        let r_m3 = compute_obligations_report_with_controls(
            &root,
            Milestone::M3,
            &exp,
            std::slice::from_ref(&pt617),
            std::slice::from_ref(&ka617),
            0,
            &empty_ctrls,
            &gates,
        )
        .expect("M3 burn-down for planted M2 row");
        let err = check_zero_by_m3(&r_m3, Milestone::M3)
            .expect_err("open row due M2 must fail M3 burn-down rule");
        assert!(
            err.message.contains("KA-617"),
            "M3 burn-down failure must name KA-617, got: {err}"
        );
    }

    #[test]
    fn open_unregistered_m2_rows_reported() {
        let (root, spec, plan_time, ka, controls, gates) = load_inputs();
        // Removing M2-registry rows KA-589, KA-674, KA-676 from a scratch KnownAnswers reports
        // `open: row not registered` cleanly without emitting hard audit errors.
        let m2_set: BTreeSet<&str> = DECIDE_M2_REGISTRY_ROWS.iter().copied().collect();
        let filtered_rows: Vec<Row> = ka
            .all()
            .iter()
            .filter(|r| !m2_set.contains(r.id.as_str()))
            .cloned()
            .collect();
        let filtered_toml = format_registry_toml(&filtered_rows);
        let filtered_ka =
            KnownAnswers::parse_str(&filtered_toml, KNOWN_ANSWERS_PATH).expect("parse filtered KA");
        let audit =
            audit_decide_controls(&spec, &plan_time, &filtered_ka, &controls, &gates, &root);
        assert!(
            audit.is_ok(),
            "omitting M2 rows KA-589/KA-674/KA-676 must not fail audit:\n{}",
            audit.format_findings()
        );
        for &ka_id in DECIDE_M2_REGISTRY_ROWS {
            let summary = audit
                .rows
                .iter()
                .find(|r| r.ka == ka_id)
                .unwrap_or_else(|| panic!("missing summary for {ka_id}"));
            assert_eq!(summary.status, DecideRowStatus::OpenRowNotRegistered);
            assert_eq!(summary.status.as_str(), "open: row not registered");
        }
    }

    #[test]
    fn clean_oracles_pass_and_mutation_routes_valid() {
        let (root, spec, _, ka, controls, gates) = load_inputs();

        // All 29 clean decide-chapter evaluators must pass on a clean build.
        eval_ka_559().expect("clean KA-559");
        eval_ka_561().expect("clean KA-561");
        eval_ka_567().expect("clean KA-567");
        eval_ka_569().expect("clean KA-569");
        eval_ka_589().expect("clean KA-589");
        eval_ka_602().expect("clean KA-602");
        eval_ka_603().expect("clean KA-603");
        eval_ka_604().expect("clean KA-604");
        eval_ka_605().expect("clean KA-605");
        eval_ka_608().expect("clean KA-608");
        eval_ka_609().expect("clean KA-609");
        eval_ka_611().expect("clean KA-611");
        eval_ka_613().expect("clean KA-613");
        eval_ka_614().expect("clean KA-614");
        eval_ka_617().expect("clean KA-617");
        eval_ka_621().expect("clean KA-621");
        eval_ka_636().expect("clean KA-636");
        eval_ka_645().expect("clean KA-645");
        eval_ka_649().expect("clean KA-649");
        eval_ka_652().expect("clean KA-652");
        eval_ka_653().expect("clean KA-653");
        eval_ka_655().expect("clean KA-655");
        eval_ka_657().expect("clean KA-657");
        eval_ka_658().expect("clean KA-658");
        eval_ka_674().expect("clean KA-674");
        eval_ka_676().expect("clean KA-676");
        eval_ka_694().expect("clean KA-694");
        eval_ka_703().expect("clean KA-703");
        eval_ka_706().expect("clean KA-706");

        // All 36 NC-0399 + NC-2657..=NC-2691 records validate bidirectionally against gates.toml,
        // resolve cleanly to valid runtime-planted routes, and pass workspace mutation_guard.
        let reg_report = check_registry(&gates, &controls);
        assert!(
            reg_report.is_ok(),
            "check_registry failed:\n{}",
            reg_report.format_summary()
        );
        let guard = check_mutation_guard(&root, false).expect("check_mutation_guard");
        assert!(
            guard.is_ok(),
            "mutation_guard failed:\n{:?}",
            guard.violations
        );

        let mut total_ctrls = 0usize;
        let mut not_due_at_m1 = 0usize;
        let mut cfg = ControlRunnerConfig::new(root.clone(), Milestone::M1);
        cfg.evidence_dir = None;

        for row in &spec.rows {
            let live_row = ka.get(&row.ka).expect("KA row in live registry");
            assert!(
                row_has_valid_registered_control(live_row, &controls, &gates, &root),
                "row_has_valid_registered_control failed for {}",
                row.ka
            );
            for nc_id in std::iter::once(row.first_nc.as_str()).chain(row.second_nc.as_deref()) {
                total_ctrls += 1;
                let ctrl = controls.get(nc_id).expect("control exists");
                let route =
                    resolve_mutation_route(&root, ctrl, &row.gate, "g1_known_answers", false)
                        .unwrap_or_else(|e| panic!("route failed for {nc_id}: {e}"));
                match route {
                    frob_conformance::control_runner::mutation::MutationRoute::WorkspaceTier {
                        crate_name,
                        feature,
                        ..
                    } => {
                        check_manifest_declares_feature(&root, &crate_name, &feature)
                            .unwrap_or_else(|e| {
                                panic!("catalog missing {crate_name}/{feature} for {nc_id}: {e}")
                            });
                    }
                    other => panic!("unexpected route for {nc_id}: {other:?}"),
                }
                if row.due != "M1" {
                    not_due_at_m1 += 1;
                    let subset = Controls::parse_str(
                        &serialize_controls_file(std::slice::from_ref(ctrl)),
                        CONTROLS_PATH,
                    )
                    .expect("serialize single later-milestone control");
                    let verdict = run_controls_for_gate_default(&row.gate, true, &subset, &cfg);
                    assert_eq!(verdict.lines.len(), 1);
                    assert_eq!(
                        verdict.lines[0].status,
                        ControlStatus::NotYetDue,
                        "{nc_id} ({}, due {}) must log NotYetDue at M1: {:?}",
                        row.ka,
                        row.due,
                        verdict.lines[0]
                    );
                }
            }
        }
        assert_eq!(total_ctrls, 36);
        assert_eq!(not_due_at_m1, 19);
        assert_eq!(DECIDE_FIRST_CONTROL_ROWS.len(), 17);
        assert_eq!(DECIDE_SECOND_RECORD_ROWS.len(), 7);
    }

    // ========================================================================
    // Ignored E2E probes driven by scripts/e2e/ka_controls_decide.sh
    // ========================================================================

    #[test]
    #[ignore = "E2E audit probe driven by scripts/e2e/ka_controls_decide.sh"]
    fn probe_decide_controls_audit() {
        let (root, spec, plan_time, ka, controls, gates) = load_inputs();
        let audit = audit_decide_controls(&spec, &plan_time, &ka, &controls, &gates, &root);
        assert!(
            audit.is_ok(),
            "decide controls audit failed:\n{}",
            audit.format_findings()
        );
        let mut out = io::stdout().lock();
        for row in &audit.rows {
            writeln!(
                out,
                "DECIDE_ROW\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                row.ka,
                row.chapter,
                row.classification.as_str(),
                row.owner_bead,
                row.gate,
                row.due,
                row.first_nc,
                row.second_nc.as_deref().unwrap_or("-"),
                row.status.as_str()
            )
            .expect("write DECIDE_ROW");
        }
    }

    #[test]
    #[ignore = "E2E planted-defect probe driven by scripts/e2e/ka_controls_decide.sh"]
    fn probe_plant_safe_side_count() {
        let (root, spec, plan_time, ka, controls, gates) = load_inputs();
        let mut safe_ctrls = controls.all().to_vec();
        safe_ctrls
            .iter_mut()
            .find(|c| c.id == "NC-2657")
            .expect("NC-2657")
            .expect = "KA-559 fails: reports 300 episodes (safe side above truth)".to_owned();
        let parsed = Controls::parse_str(&serialize_controls_file(&safe_ctrls), CONTROLS_PATH)
            .expect("parse safe-side-count controls");
        let audit = audit_decide_controls(&spec, &plan_time, &ka, &parsed, &gates, &root);
        assert!(
            audit.is_ok(),
            "safe-side-count plant rejected as expected:\n{}",
            audit.format_findings()
        );
    }

    #[test]
    #[ignore = "E2E planted-defect probe driven by scripts/e2e/ka_controls_decide.sh"]
    fn probe_plant_two_first_records() {
        let (root, spec, plan_time, ka, controls, gates) = load_inputs();
        let owner_653 = controls.get("NC-2679").expect("NC-2679");
        let mut with_two_first = controls.all().to_vec();
        let mut dup = owner_653.clone();
        dup.id = "NC-9992".to_owned();
        dup.registered = Some(true);
        with_two_first.push(dup);
        let parsed = Controls::parse_str(&serialize_controls_file(&with_two_first), CONTROLS_PATH)
            .expect("parse two-first-records controls");
        let audit = audit_decide_controls(&spec, &plan_time, &ka, &parsed, &gates, &root);
        assert!(
            audit.is_ok(),
            "two-first-records plant rejected as expected:\n{}",
            audit.format_findings()
        );
    }
}

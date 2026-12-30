#![deny(unsafe_code)]

//! Unit and integration tests for the negative-control runner and the five rules
//! of the negative-control registry (`N38b-04`).
//!
//! Uses real scratch Cargo workspaces, real `cargo` builds (via PATH/`rch` with
//! isolated `CARGO_TARGET_DIR`), real physics/math evaluators for all five kinds,
//! and real fixtures. Never deletes files or directories (COMMON.md 9b).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::compendium::rat::r;
use frob_conformance::control_runner::{
    CONTROL_REVIEWS_PATH, ControlEval, ControlHistoryEntry, ControlLine, ControlReviews,
    ControlRunnerConfig, ControlStatus, DRIVERS, DesignVerdict, Disposition, MutationRoute,
    SuspectCause, admit_fixed_n_study, append_history_entry, build_suspect_report,
    check_mutation_guard, classify_cart_design, docking_three_gains_min_worst_error,
    docking_two_gains_admitted, enumerate_fixed_n_rule, evaluate_aa_campaign,
    evaluate_wheel_loop_host_row, expect_matches, inspect_cargo_args, paired_lower_bound_95,
    parse_history_ndjson, resolve_mutation_route, resolve_review_milestone, run_controls_for_gate,
    run_controls_for_gate_default, verify_release_build_fails,
    verify_transported_docking_certificate, wheel_loop_spectral_radius_active,
    wheel_loop_spectral_radius_euler_mutant, wheel_loop_spectral_radius_exact,
    wheel_loop_spectral_radius_r_iref,
};
use frob_conformance::controls::{CONTROLS_PATH, ControlReason, load_and_validate};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::reasons::workspace_root;
use frob_conformance::tiers::Milestone;
use frob_core::testkit::registry::{Control, Controls};
use frob_core::testkit::{GateOutcome, NotEligibleReason};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);
static DRIVER_TEST_LOCK: Mutex<()> = Mutex::new(());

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
        .join("frob-WindyDog")
        .join(format!("control_runner-{label}-{nanos}-{seq}"));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn isolated_target_dir(label: &str) -> PathBuf {
    let base = env::var_os("RCH_TARGET_BASE")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base.join(format!("frob-n38b-04-{label}-{}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create target dir");
    dir
}

fn shared_planted_target_dir(label: &str) -> PathBuf {
    if let Some(dir) = env::var_os("FROB_PLANTED_TARGET_DIR").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(dir);
        fs::create_dir_all(&p).expect("create shared planted target dir");
        if let Some(prod) = env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty()) {
            let prod_p = PathBuf::from(prod);
            let p_canon = p.canonicalize().unwrap_or_else(|_| p.clone());
            let prod_canon = prod_p.canonicalize().unwrap_or(prod_p);
            assert_ne!(
                p_canon, prod_canon,
                "FROB_PLANTED_TARGET_DIR must not share the product run's CARGO_TARGET_DIR"
            );
        }
        return p;
    }
    isolated_target_dir(label)
}

/// Build a tiny self-contained std-only scratch Cargo workspace with `frob-conformance`
/// (having `gauntlet-mutations` and a `g1_known_answers` test target) and one owning
/// crate `<crate_name>` declaring `<feature_block>` and `<lib_rs>`.
fn create_scratch_mutation_workspace(
    label: &str,
    crate_name: &str,
    feature_block: &str,
    lib_rs: &str,
    tier_test_rs: &str,
    controls_toml: &str,
) -> PathBuf {
    let ws = scratch_dir(label);
    let crate_dir = ws.join("crates").join(crate_name);
    let conf_dir = ws.join("crates/frob-conformance");
    fs::create_dir_all(crate_dir.join("src")).expect("mkdir crate src");
    fs::create_dir_all(conf_dir.join("src")).expect("mkdir conf src");
    fs::create_dir_all(conf_dir.join("tests")).expect("mkdir conf tests");
    fs::create_dir_all(conf_dir.join("registry")).expect("mkdir conf registry");

    fs::write(
        ws.join("franken-stack.lock"),
        "schema = \"frob.stack.lock/1\"\n",
    )
    .expect("write lock");
    fs::write(
        ws.join("Cargo.toml"),
        format!(
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/{crate_name}\", \"crates/frob-conformance\"]\n"
        ),
    )
    .expect("write workspace Cargo.toml");

    fs::write(
        crate_dir.join("Cargo.toml"),
        format!(
            "[package]\nname = \"{crate_name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[features]\n{feature_block}\n"
        ),
    )
    .expect("write crate Cargo.toml");
    fs::write(crate_dir.join("src/lib.rs"), lib_rs).expect("write crate lib.rs");

    let harness_block = if tier_test_rs.contains("fn main(") {
        "\n[[test]]\nname = \"g1_known_answers\"\npath = \"tests/g1_known_answers.rs\"\nharness = false\n"
    } else {
        ""
    };
    fs::write(
        conf_dir.join("Cargo.toml"),
        format!(
            r#"[package]
name = "frob-conformance"
version = "0.1.0"
edition = "2024"
{harness_block}
[features]
default = []
gauntlet-mutations = ["{crate_name}/conformance"]

[dependencies]
{crate_name} = {{ path = "../{crate_name}" }}
"#
        ),
    )
    .expect("write conf Cargo.toml");
    fs::write(conf_dir.join("src/lib.rs"), "// scratch conformance\n").expect("write conf lib.rs");
    fs::write(conf_dir.join("tests/g1_known_answers.rs"), tier_test_rs)
        .expect("write g1_known_answers.rs");
    fs::write(conf_dir.join("registry/controls.toml"), controls_toml).expect("write controls.toml");

    ws
}

fn parse_controls(raw: &str) -> Controls {
    Controls::parse_str(raw, CONTROLS_PATH).expect("parse scratch controls.toml")
}

#[test]
fn flat_floor_control_runs_the_slider_laws_with_the_referee_linked() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let controls = parse_controls(&fs::read_to_string(root.join(CONTROLS_PATH)).unwrap());
    let control = controls.all().iter().find(|c| c.id == "NC-2692").unwrap();
    let gate = "GATE-TRAC-01";
    assert!(control.gate.iter().any(|g| g == gate));
    let gates = parse_gates(&fs::read_to_string(root.join(GATES_PATH)).unwrap());
    let row = gates.all().iter().find(|g| g.id == gate).unwrap();
    assert!(row.controls.contains(&control.id));
    let route = resolve_mutation_route(root, control, gate, "g1_known_answers", false).unwrap();
    let args = inspect_cargo_args(root, &route, false);
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    assert!(
        args.ends_with(&[
            "-p",
            "frob-verbs",
            "--features",
            "planted,referee",
            "--test",
            "cluster_sim",
            "--",
            "flat_floor_priority_at_point_",
        ]),
        "{args:?}"
    );
    let ice =
        "sliding box on floor 0.2 stopped at 0.20240873989224922 m, expected 1.019367991845056 m";
    let smooth =
        "sliding box on floor 0.4 stopped at 0.20240873989224922 m, expected 0.509683995922528 m";
    let both = format!("test output\n{smooth}\n\n{ice}\n");
    assert!(expect_matches(&control.expect, &both));
    for incomplete in [
        "could not open the input file",
        "refused floor 0.2 and floor 0.4",
        ice,
        smooth,
        &format!("{ice}\n{ice}"),
        &both.replacen("0.20240873989224922", "0.9", 1),
        &both.replace("0.509683995922528", "0.1"),
        &both.replace("0.20240873989224922", "NaN"),
    ] {
        assert!(!expect_matches(&control.expect, incomplete), "{incomplete}");
    }
}

#[test]
fn first_use_controls_select_one_exact_case_and_their_own_witness() {
    let root = workspace_root();
    let (registry, _) = Controls::load(&root).expect("registered controls");
    let cases = [
        (
            "NC-2820",
            "INT-FSIM-08",
            "int_fsim_08::fsim08_cube_gap_hand_cases",
            "fsim08 aligned cube gap -0.49 m, expected 0.01 m",
        ),
        (
            "NC-2821",
            "INT-FSIM-08",
            "int_fsim_08::fsim08_cube_gap_hand_cases",
            "fsim08 tilted cube gap 0.50 m, expected 1 - sqrt(2)/2 m",
        ),
        (
            "NC-2822",
            "INT-FSIM-09",
            "int_fsim_09::fsim09_transformer_power_sum_zero",
            "fsim09 gear power residual -192 W, expected zero",
        ),
        (
            "NC-2823",
            "INT-FSIM-09",
            "int_fsim_09::fsim09_missing_pair_refused_typed",
            "fsim09 missing interface returned coefficient 0.5, expected MissingPair",
        ),
        (
            "NC-2824",
            "INT-FSIM-09",
            "int_fsim_09::fsim09_every_parameter_has_provenance",
            "fsim09 friction parameter without provenance",
        ),
        (
            "NC-2825",
            "INT-FSIM-10",
            "int_fsim_10::fsim10_linear_fixed_point_closed_form",
            "fsim10 fixed-point derivative (2.727273,0.000000) expected (700/121,200/121)",
        ),
        (
            "NC-2826",
            "INT-FSIM-10",
            "int_fsim_10::fsim10_linear_fixed_point_closed_form",
            "fsim10 fixed-point derivative (-5.785124,-1.652893) expected (700/121,200/121)",
        ),
    ];
    for (id, gate, name, failure) in cases {
        let control = registry.get(id).expect(id);
        assert_eq!(control.gate, [gate]);
        let route =
            resolve_mutation_route(&root, control, gate, "g1_known_answers", false).expect(id);
        let args = inspect_cargo_args(&root, &route, false);
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        assert!(
            args.ends_with(&[
                "-p",
                "frob-fsim",
                "--features",
                "planted,actuation,optimize",
                "--test",
                "admission",
                "--",
                "--exact",
                name
            ]),
            "{id} {args:?}"
        );
        assert!(expect_matches(
            &control.expect,
            &format!("thread panicked\n{failure}\n")
        ));
        assert!(!expect_matches(
            &control.expect,
            "invalid admission artifact"
        ));
        for (other, _, _, message) in cases {
            assert_eq!(
                expect_matches(&control.expect, message),
                id == other,
                "{id} vs {other}"
            );
        }
    }
}

#[test]
fn admission_defects_run_the_hand_case_that_names_their_number() {
    let root = workspace_root();
    let (controls, _) = Controls::load(&root).expect("controls.toml");
    let failures = [
        (
            "NC-2808",
            "INT-FSIM-02",
            "int_fsim_02::fsim02_hand_wrench_pushforward",
            "the y torque of the hand wrench is off by 2.000 N m: [0.0, 1.0, 0.0, 0.0, 0.0, 1.0]",
        ),
        (
            "NC-2809",
            "INT-FSIM-02",
            "int_fsim_02::fsim02_hand_wrench_pushforward",
            "the y torque of the hand wrench is off by 1.000 N m: [0.0, 0.0, 0.0, 0.0, 0.0, 1.0]",
        ),
        (
            "NC-2810",
            "INT-FSIM-03",
            "int_fsim_03::fsim03_two_rods_moved_by_their_rates",
            "the closed form is off by 1.500 rad/s^2 at the first joint: [2.2525847061816636e-16, -1.1262923530908316e-15]",
        ),
        (
            "NC-2811",
            "INT-FSIM-03",
            "int_fsim_03::fsim03_two_rods_from_horizontal",
            "released from horizontal: -14.715 rad/s^2 at the first joint",
        ),
        (
            "NC-2812",
            "INT-FSIM-03",
            "int_fsim_03::fsim03_point_motion_hand_case",
            "the point is off by 2.000 m/s^2 along x: [0.0, 1.5, 0.0]",
        ),
    ];
    for (id, gate, test, failure) in failures {
        let control = controls.get(id).expect(id);
        assert_eq!(control.gate, [gate], "{id}");
        let route =
            resolve_mutation_route(&root, control, gate, "g1_known_answers", false).expect(id);
        let args = inspect_cargo_args(&root, &route, false);
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        assert!(
            args.ends_with(&[
                "-p",
                "frob-fsim",
                "--features",
                "planted",
                "--test",
                "admission",
                "--",
                test,
            ]),
            "{id}: {args:?}"
        );
        assert!(expect_matches(&control.expect, failure), "{id}");
        assert!(
            !expect_matches(
                &control.expect,
                "released from horizontal: -12.613 rad/s^2 at the first joint"
            ),
            "{id}: the clean reading"
        );
    }
    // The two wrench defects fail the same test, so only their numbers tell them apart.
    for (id, other) in [("NC-2808", failures[1].3), ("NC-2809", failures[0].3)] {
        assert!(!expect_matches(&controls.get(id).expect(id).expect, other));
    }
}

#[test]
fn preanalysis_mutations_are_wired_to_their_own_tests() {
    let root = workspace_root();
    let controls = parse_controls(&fs::read_to_string(root.join(CONTROLS_PATH)).unwrap());
    let gates = parse_gates(&fs::read_to_string(root.join(GATES_PATH)).unwrap());
    let id = "GATE-ARENA-05";
    let gate = gates.all().iter().find(|g| g.id == id).unwrap();
    for (nc, test) in [
        ("NC-0398", "a_tie_is_not_promised_to_64_pairs"),
        ("NC-2911", "every_endpoint_lies_outside_the_exact_interval"),
        ("NC-2912", "the_outcomes_of_64_pairs_are_the_known_ones"),
        ("NC-2913", "no_outcome_of_64_pairs_is_a_tie"),
    ] {
        let control = controls.all().iter().find(|c| c.id == nc).unwrap();
        assert!(gate.controls.contains(&control.id) && control.gate.contains(&gate.id));
        let route = resolve_mutation_route(&root, control, id, "g1_known_answers", false).unwrap();
        let args = inspect_cargo_args(&root, &route, false);
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        assert!(
            args.windows(2).any(|w| w == ["-p", "frob-arena"])
                && args.ends_with(&["--test", "preanalysis", "--", test]),
            "{args:?}"
        );
        let said = format!("panicked\n{}\n", control.expect);
        assert!(expect_matches(&control.expect, &said));
        assert!(!expect_matches(&control.expect, "panicked in the setup"));
    }
}

#[test]
fn design_mutations_are_wired_to_their_own_measurements() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let controls = parse_controls(&fs::read_to_string(root.join(CONTROLS_PATH)).unwrap());
    let gates = parse_gates(&fs::read_to_string(root.join(GATES_PATH)).unwrap());
    let document = ("frob-design", "design_document");
    let leg = ("frob-analyze", "two_link_leg");
    let terrain = ("frob-scene", "terrain");
    let cells = ("frob-arena", "cells");
    let mission = ("frob-spec", "mission");
    let drive = ("frob-verbs", "control_baseline");
    for (id, gate, (owner, target), law) in [
        (
            "NC-2875",
            "GATE-SKEL-02",
            document,
            "radius_metres_cannot_be_millimetres",
        ),
        (
            "NC-2876",
            "GATE-SKEL-02",
            document,
            "unloaded_cart_chassis_principal_moments",
        ),
        (
            "NC-2877",
            "GATE-TRAC-01",
            document,
            "chassis_edge_survives_compilation",
        ),
        (
            "NC-2883",
            "GATE-REFLEX-01",
            drive,
            "a_balancer_gets_up_and_goes_back_to_its_place",
        ),
        (
            "NC-2884",
            "GATE-REFLEX-01",
            drive,
            "a_balancer_gets_up_and_goes_back_to_its_place",
        ),
        (
            "NC-2885",
            "GATE-REFLEX-01",
            drive,
            "a_cart_beside_its_line_goes_back_to_it",
        ),
        (
            "NC-2894",
            "GATE-ATEL-02",
            leg,
            "a_knee_uses_its_torque_over_its_stated_limit",
        ),
        (
            "NC-2895",
            "GATE-ATEL-02",
            leg,
            "the_weight_of_a_shank_relieves_its_knee",
        ),
        ("NC-2896", "GATE-HAB-02", terrain, "every_edge_is_rounded"),
        (
            "NC-2897",
            "GATE-HAB-02",
            terrain,
            "rubble_never_touches_and_stands_where_it_stood",
        ),
        (
            "NC-2898",
            "GATE-ARENA-01",
            cells,
            "everything_that_changes_a_run_changes_the_id",
        ),
        (
            "NC-2899",
            "GATE-ARENA-01",
            cells,
            "every_draw_from_a_scene_is_a_cell",
        ),
        (
            "NC-2900",
            "GATE-ARENA-01",
            cells,
            "two_missions_make_two_cells_of_one_run",
        ),
        (
            "NC-2901",
            "GATE-ARENA-01",
            cells,
            "every_status_is_in_the_denominator",
        ),
        (
            "NC-2902",
            "GATE-QUAL-01",
            cells,
            "equal_designs_rarely_have_a_better_leader",
        ),
        (
            "NC-2904",
            "GATE-ARENA-01",
            mission,
            "the_scale_picks_the_atom_that_decides",
        ),
        (
            "NC-2905",
            "GATE-ARENA-01",
            mission,
            "an_unknown_is_not_a_pass",
        ),
        (
            "NC-2906",
            "GATE-ARENA-01",
            mission,
            "a_requirement_means_what_its_operator_says",
        ),
    ] {
        let control = controls.all().iter().find(|c| c.id == id).unwrap();
        let gate = gates.all().iter().find(|g| g.id == gate).unwrap();
        assert!(gate.controls.contains(&control.id) && control.gate.contains(&gate.id));
        let route =
            resolve_mutation_route(root, control, &gate.id, "g5_convergence", false).unwrap();
        let args = inspect_cargo_args(root, &route, false);
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        // The controllers are driven in the referee.
        let features = if owner == "frob-verbs" {
            "planted,referee"
        } else {
            "planted"
        };
        assert!(
            args.ends_with(&[
                "-p",
                owner,
                "--features",
                features,
                "--test",
                target,
                "--",
                law
            ]),
            "{args:?}"
        );
        assert!(expect_matches(
            &control.expect,
            &format!("failed\n{}\n", control.expect)
        ));
        assert!(!expect_matches(&control.expect, "invalid input 75m"));
        assert!(!expect_matches(
            &control.expect,
            &format!("setup failed before {}", control.expect)
        ));
    }
}

#[test]
fn batch_controls_run_the_correct_laws_and_ignore_unrelated_panics() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let controls = parse_controls(&fs::read_to_string(root.join(CONTROLS_PATH)).unwrap());
    let gates = parse_gates(&fs::read_to_string(root.join(GATES_PATH)).unwrap());
    for (gate, id, owner, target, law) in [
        (
            "GATE-KIN-05",
            "NC-2872",
            "frob-verbs",
            "cluster_sim",
            "batch_cpu_permutation",
        ),
        (
            "GATE-KIN-05",
            "NC-2873",
            "frob-verbs",
            "cluster_sim",
            "batch_cpu_quarantine_population",
        ),
        (
            "GATE-KIN-05",
            "NC-2874",
            "frob-fsim",
            "batch_equals_solo",
            "missed_pair_is_the_same",
        ),
        (
            "GATE-CHRON-03",
            "NC-2907",
            "frob-fsim",
            "scene_motors",
            "a_lift_accounts_for_all_it_takes",
        ),
        (
            "GATE-CHRON-03",
            "NC-2908",
            "frob-fsim",
            "scene_motors",
            "what_comes_down_gives_energy_back",
        ),
        (
            "GATE-CHRON-03",
            "NC-2909",
            "frob-fsim",
            "scene_motors",
            "a_lift_accounts_for_all_it_takes",
        ),
        (
            "GATE-ARENA-01",
            "NC-2910",
            "frob-fsim",
            "scene_motors",
            "the_digest_covers_windings_and_battery",
        ),
    ] {
        let gate = gates.all().iter().find(|g| g.id == gate).unwrap();
        let control = controls.all().iter().find(|c| c.id == id).unwrap();
        assert!(gate.controls.contains(&control.id));
        assert!(control.gate.contains(&gate.id));
        let route =
            resolve_mutation_route(root, control, &gate.id, "g5_convergence", false).unwrap();
        let args = inspect_cargo_args(root, &route, false);
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        assert!(
            args.ends_with(&[
                "-p",
                owner,
                "--features",
                "planted,referee",
                "--test",
                target,
                "--",
                law
            ]),
            "{args:?}"
        );
        assert!(expect_matches(
            &control.expect,
            &format!("test failed\n{}\n", control.expect)
        ));
        for other in [
            "could not start a worker",
            "unexpected refusal 63 of 64",
            law,
        ] {
            assert!(!expect_matches(&control.expect, other));
        }
    }
}

fn parse_gates(raw: &str) -> GateRegistry {
    GateRegistry::parse_str(raw, GATES_PATH).expect("parse scratch gates.toml")
}

// ============================================================================
// Host stand-in row for NC-0412 (passes normally; fails with 1.497 under cx-262)
// ============================================================================

#[test]
fn wheel_loop_host_standin_row() {
    let rho = wheel_loop_spectral_radius_active();
    let res = evaluate_wheel_loop_host_row(rho);
    assert!(res.is_ok(), "{}", res.unwrap_err());
}

#[test]
fn fixture_one_controls_require_the_complete_failed_measurement() {
    // Compute the mutant readings from the fixture, independently of the seven
    // G1 evaluators. In particular, 222.22 alone occurs in the clean row too.
    let (controls, _) = Controls::load(&workspace_root()).expect("load real controls.toml");
    let ratio = 75.0 / 60.0;
    let mass = 5.0 + 2.2 + 2.0 * 0.2 * (1.0 + ratio);
    let force = |mm: u32| 0.2 * 6.0 * 1000.0 / f64::from(mm);
    let slope = 2.0 * 0.2 * 2.0 / 0.060_f64.powi(2);
    let lever = |mm: u32| (2.0 * f64::from(mm) * 12.0).sqrt();
    let energy = 0.5 * (8.0 + 4.0 * 2.0) * 0.30_f64.powi(2);
    let wrong_sign = 20 - 4 + 16;
    let cases = [
        ("NC-2662", "KA-602", "host", format!(
            "mass roll-up reported A=8.000 kg, B={mass:.3} kg, ratio={ratio:.4} against 8.000 kg, 8.225 kg, 1.5625"
        ), "B=8.100", "B=8.225"),
        ("NC-2663", "KA-603", "referee", format!(
            "tread force cap reported {:.0} N and {:.0} N against 40 N and 32 N (one driven wheel)",
            force(60), force(75)
        ), "16 N", "32 N"),
        ("NC-2664", "KA-604", "referee", format!(
            "force slope reported {slope:.2} and {slope:.2} N/(m/s) against 222.22 and 142.22"
        ), "and 222.22", "and 142.22"),
        ("NC-2665", "KA-605", "host", format!(
            "lip lever reported {:.3} mm and {:.3} mm against 36.000 mm and 40.694 mm (h^2 dropped)",
            lever(60), lever(75)
        ), "42.426", "42.427"),
        ("NC-2666", "KA-608", "host",
            "creep-feasible minimum offset reported 0.00 mm against 23.0 mm (trailing-axle term omitted, wider set)".to_owned(),
            "0.00 mm", "10.00 mm"),
        ("NC-2667", "KA-609", "host", format!(
            "available energy {energy:.3} J vs needed 0.471 J (exact 0.378 J; wheel spin overcounted)"
        ), "0.471", "0.4711"),
        ("NC-2668", "KA-611", "host", format!(
            "power ledger did not close (bus=3/8 A, V_t=8 V, imbalance={wrong_sign} W != 0)"
        ), "32 W", "-32 W"),
    ];
    for (id, ka, site, detail, measured, other) in cases {
        let control = controls.get(id).unwrap();
        assert_eq!(control.seed, ka);
        let header = format!("tier=G1 filter={ka} seed=0");
        let entry = format!("entry ka:{ka}@{site} [{site}]: fail diff={ka} failed: {detail}");
        let counts = "counts: pass=0 fail=1 refused=0 skipped=0 obligations=0";
        let run = format!("{header}\n  {entry}\n{counts}\n");
        assert_eq!(control.expect, entry);
        assert!(expect_matches(&control.expect, &run), "{id}: {run}");
        let logged = format!("{run}receipt: run.json\n");
        assert!(expect_matches(&control.expect, &logged), "{id}: {logged}");
        for unrelated in [
            entry,
            run.replacen(measured, other, 1),
            run.replace("filter=", "filter=another-"),
            run.replace(&format!("@{site}"), "@other"),
            run.replace("fail diff=", "pass diff="),
            run.replace("fail=1", "fail=2"),
            run.replace("counts:", "  gate INT-FSIM-05: fail\ncounts:"),
            run.replace("  entry", "panic quoting entry"),
            format!("{run}{run}"),
            format!("{logged}unexpected panic\n"),
        ] {
            assert!(
                !expect_matches(&control.expect, &unrelated),
                "{id}: {unrelated}"
            );
        }
    }
}

#[test]
fn half_turn_mutant_requires_its_own_failed_gate() {
    let root = workspace_root();
    let (controls, _) = Controls::load(&root).expect("real controls");
    let control = controls.get("NC-2871").expect("half-turn control");
    let mut cfg = ControlRunnerConfig::new(root, Milestone::M0);
    cfg.allow_m0_host_standin = false;
    cfg.cargo_target_dir = Some(shared_planted_target_dir("half-turn"));
    let verdict = run_controls_for_gate_default("INT-FSIM-05", true, &controls, &cfg);
    let line = verdict
        .lines
        .iter()
        .find(|line| line.id == control.id)
        .expect("the planar drive must run its chord mutation");
    assert_eq!(line.status, ControlStatus::Caught, "{line:?}");
    let observed = &line.observed;
    let gate = "  gate INT-FSIM-05: fail\n";
    assert!(observed.contains(gate), "{observed}");
    assert!(expect_matches(&control.expect, observed));
    for wrong in [
        observed.replace(gate, ""),
        observed.replace(gate, "  gate INT-FSIM-05: pass\n"),
        observed.replace(gate, "  gate INT-FSIM-06: fail\n"),
        observed.replace(gate, &gate.repeat(2)),
        observed.replace("1.000000000", "0.636619772"),
        observed.replace("fail=1", "fail=2"),
        format!("{observed}\npanic after printing the measurement"),
    ] {
        assert!(!expect_matches(&control.expect, &wrong), "{wrong}");
    }
}

// ============================================================================
// 1. Five control kinds: real physics/math evaluators
// ============================================================================

#[test]
fn mutation_caught_wheel_loop() {
    // Exact one-tick spectral radii from the Plan §24.10 physical wheel-loop ODE.
    let rho_exact = wheel_loop_spectral_radius_exact();
    let rho_r_iref = wheel_loop_spectral_radius_r_iref();
    let rho_euler = wheel_loop_spectral_radius_euler_mutant();

    assert!(
        (rho_exact - 0.9207).abs() < 5e-4,
        "exact R*i spectral radius must match 0.9207, got {rho_exact:.6}"
    );
    assert!(
        (rho_r_iref - 1.4820).abs() < 5e-4,
        "exact R*i_ref spectral radius must match 1.4820, got {rho_r_iref:.6}"
    );
    assert!(
        (rho_euler - 1.497).abs() < 5e-4,
        "explicit Euler current-before-wheel mutant at 0.5 ms must match 1.497, got {rho_euler:.6}"
    );
    assert!(evaluate_wheel_loop_host_row(rho_exact).is_ok());
    let mutant_err = evaluate_wheel_loop_host_row(rho_euler)
        .expect_err("Euler-order mutant (1.497) must fail wheel-loop row");
    assert!(mutant_err.contains("1.497"), "got: {mutant_err}");

    // The actuator now owns the mutation. Require the real G1 executable and
    // its KA-610 host row, independently of the M0 analytic stand-in above.
    let root = workspace_root();
    let (controls, _) = Controls::load(&root).expect("load real controls.toml");
    let gates = GateRegistry::load(&root).expect("load real gates.toml");
    let gate = gates.get("GATE-ARENA-04").expect("Fixture 1 gate");
    let mut cfg = ControlRunnerConfig::new(root, Milestone::M1);
    cfg.allow_m0_host_standin = false;
    cfg.cargo_target_dir = Some(shared_planted_target_dir("wheel-loop"));
    let verdict = run_controls_for_gate_default(&gate.id, true, &controls, &cfg);
    // Fixture 1 also exercises the other Arena laws. Check the entire sorted
    // roster against the gate before inspecting the wheel-loop measurement.
    let mut registered: Vec<_> = gate.controls.iter().collect();
    registered.sort_unstable();
    let emitted: Vec<_> = verdict.lines.iter().map(|line| &line.id).collect();
    assert_eq!(emitted, registered);
    for line in &verdict.lines {
        assert_eq!(line.gate, gate.id);
        assert_eq!(line.status, ControlStatus::Caught, "{line:?}");
    }
    let wheel = verdict
        .lines
        .iter()
        .find(|line| line.id == "NC-0412")
        .expect("Fixture 1 must exercise the actuator-backed wheel-loop control");
    let observed = &wheel.observed;
    assert!(observed.contains("ka:KA-610@host"), "{observed}");
    assert!(observed.contains("spectral radius 1.497"), "{observed}");
    assert!(
        !observed.contains("control NC-0412"),
        "recursive control: {observed}"
    );
    assert_eq!(*verdict.gate_line.outcome(), GateOutcome::Pass);
}

#[test]
fn planted_input_tie_at_64() {
    // Verify exact §24.10 pre-analysis enumeration at n = 64 and n = 86.
    let p64 = enumerate_fixed_n_rule(64, 0.05);
    assert_eq!(p64.total_pairs, 2_145);
    assert_eq!(p64.prefer_b, 521);
    assert_eq!(p64.b_inferior, 521);
    assert_eq!(p64.practical_tie, 0);
    assert_eq!(p64.inconclusive, 1_103);
    assert!(
        (p64.perfect_concordance_bound - 0.0662).abs() < 1e-4,
        "perfect concordance at n=64 must give 0.0662, got {:.6}",
        p64.perfect_concordance_bound
    );

    let p85 = enumerate_fixed_n_rule(85, 0.05);
    assert_eq!(
        p85.practical_tie, 0,
        "tie must still be unreachable at n = 85"
    );

    let p86 = enumerate_fixed_n_rule(86, 0.05);
    assert_eq!(p86.total_pairs, 3_828);
    assert_eq!(p86.prefer_b, 1_031);
    assert_eq!(p86.b_inferior, 1_031);
    assert_eq!(
        p86.practical_tie, 1,
        "tie first becomes reachable at n = 86"
    );
    assert_eq!(p86.inconclusive, 1_765);

    // 1. With pre-analysis check enabled: fixed-n tie at n = 64 refused with FROB-REF-532.
    let refusal = admit_fixed_n_study(64, 0.05, &["practical-tie"], true)
        .expect_err("tie at n=64 must be refused with FROB-REF-532");
    assert!(refusal.contains("FROB-REF-532"), "got: {refusal}");

    // Run through the control runner on the real synthetic fixture.
    let root = workspace_root();
    let ctrls = parse_controls(
        r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0398"
seed = "KA-002"
gate = ["GATE-ARENA-05"]
kind = "planted-input"
target = "N24b-01:eval-preanalyze-unreachable-tie"
defect = "request for a tie verdict at n = 64 with unreachable-verdict guard disabled"
expect = "eval.preanalyze refuses unreachable tie verdict at n = 64 (FROB-REF-532)"
fixture = "fixtures/gauntlet/ex_planted_input_tie64.toml"
due = "M0"
removed_check = "unreachable tie verdict refusal at n = 64"
"#,
    );
    let cfg = ControlRunnerConfig::new(root, Milestone::M0);
    let verdict = run_controls_for_gate_default("GATE-ARENA-05", true, &ctrls, &cfg);
    assert_eq!(verdict.lines.len(), 1);
    assert_eq!(verdict.lines[0].status, ControlStatus::Caught);
    assert!(verdict.lines[0].observed.contains("FROB-REF-532"));
    assert_eq!(*verdict.gate_line.outcome(), GateOutcome::Pass);

    // 2. Mutant with pre-analysis check disabled: request is admitted, then caught by the
    //    row that enumerates reachable verdicts (practical_tie == 0 at n = 64).
    let mutant_admitted = admit_fixed_n_study(64, 0.05, &["practical-tie"], false)
        .expect("mutant with pre-analysis disabled admits the study");
    assert_eq!(
        mutant_admitted.practical_tie, 0,
        "reachable-verdict enumeration row catches the mutant: practical_tie count is 0 at n = 64"
    );
}

#[test]
fn planted_design_defective_caught() {
    let root = workspace_root();
    let sound = frob_conformance::control_runner::CartDesignSpec {
        total_mass_kg: 8.0,
        wheel_radius_m: 0.060,
        lip_height_m: 0.012,
        wheelbase_m: 0.32,
        motor_kt_nm_per_a: 0.2,
        current_limit_a: 6.0,
    };
    assert!(matches!(
        classify_cart_design(&sound),
        DesignVerdict::Sound { .. }
    ));

    let ctrls = parse_controls(
        r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0901"
seed = "GATE-ATEL-01"
gate = ["GATE-ATEL-01"]
kind = "planted-design"
target = "frob-conformance::control_runner::examples::classify_cart_design"
defect = "undersized front-drive current limit (1.0 A => 0.400 N·m < 1.270 N·m required)"
expect = "exact classifier: defective; naive mass screen wrongly accepted"
fixture = "fixtures/gauntlet/ex_planted_design_undersized.toml"
due = "M0"
"#,
    );
    let cfg = ControlRunnerConfig::new(root, Milestone::M0);
    let verdict = run_controls_for_gate_default("GATE-ATEL-01", true, &ctrls, &cfg);
    assert_eq!(verdict.lines.len(), 1);
    assert_eq!(verdict.lines[0].status, ControlStatus::Caught);
    assert_eq!(*verdict.gate_line.outcome(), GateOutcome::Pass);
}

#[test]
fn planted_world_third_gain() {
    let u = r(3, 4);
    let eps = r(1, 64);
    let g1 = r(1, 1);
    let g2 = r(2, 1);
    let g3 = r(33, 32);

    assert!(
        docking_two_gains_admitted(&u, &eps),
        "gains {{1, 2}} at U=3/4, eps=1/64 must admit exact docking"
    );
    let worst = docking_three_gains_min_worst_error(&u, &eps, &g3)
        .expect("compute exact minimax error with third gain 33/32");
    assert_eq!(
        worst,
        r(1, 65),
        "adding gain 33/32 at eps=1/64 must give exact minimax error 1/65 m"
    );

    let rej =
        verify_transported_docking_certificate(&[g1.clone(), g2.clone()], &[g1, g3, g2], &u, &eps)
            .expect_err("transported two-gain certificate must be rejected on three-gain world");
    assert!(rej.contains("reject") && rej.contains("1/65"), "got: {rej}");

    let root = workspace_root();
    let ctrls = parse_controls(
        r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0902"
seed = "CX-282"
gate = ["GATE-AUGUR-03"]
kind = "planted-world"
target = "frob-conformance::control_runner::examples::verify_transported_docking_certificate"
defect = "enlarge docking hypothesis support {1, 2} with gain 33/32 at U=3/4, eps=1/64"
expect = "reject: no exact docking; best worst-case error 1/65 m"
fixture = "fixtures/gauntlet/ex_planted_world_third_gain.toml"
due = "M0"
"#,
    );
    let cfg = ControlRunnerConfig::new(root, Milestone::M0);
    let verdict = run_controls_for_gate_default("GATE-AUGUR-03", true, &ctrls, &cfg);
    assert_eq!(verdict.lines.len(), 1);
    assert_eq!(verdict.lines[0].status, ControlStatus::Caught);
    assert_eq!(*verdict.gate_line.outcome(), GateOutcome::Pass);
}

#[test]
fn a_a_paired_lower_bound_uses_student_t_for_twelve_pairs() {
    let arm_a = [1.0; 12];
    let arm_b = [0.965_379_745_808_236_4, 1.227_238_181_596_214_1].repeat(6);
    // Two equally frequent log values have standard error (high-low)/(2 sqrt(11)).
    // Independent t(11) 95th percentile 1.795884818704044 (SciPy).
    let lb = paired_lower_bound_95(&arm_a, &arm_b).expect("paired B/A");
    assert!((lb - 1.019_985_800_737_322).abs() < 1e-12, "{lb}");
    let report = evaluate_aa_campaign(&arm_a, &arm_b, 1.02).expect("below the cutoff");
    assert!(report.contains("1.01998"), "{report}");
    assert!(evaluate_aa_campaign(&arm_a, &arm_b, 1.0199).is_err());
    let faster: Vec<_> = arm_b.iter().map(|x| x * 1.001).collect();
    assert!(evaluate_aa_campaign(&arm_a, &faster, 1.02).is_err());
    assert!(evaluate_aa_campaign(&arm_a, &[1.02; 12], 1.02).is_err());
}

#[test]
fn a_a_paired_lower_bound_preserves_orientation_and_rejects_invalid_inputs() {
    assert_eq!(paired_lower_bound_95(&[10.0, 20.0], &[1.0, 2.0]), Ok(0.1));
    // With just two pairs, Student's t has the standard Cauchy law.
    let t1 = (0.45 * std::f64::consts::PI).tan();
    let two = paired_lower_bound_95(&[1.0; 2], &[1.0, 2.0]).expect("two pairs");
    assert!((two - 2.0_f64.powf((1.0 - t1) / 2.0)).abs() < 1e-12);
    let tiny = f64::from_bits(1);
    let a = [tiny, 1.5].repeat(5);
    let b = [1.5, tiny].repeat(5);
    let lb = paired_lower_bound_95(&a, &b).expect("finite bound");
    let expected_log = -1.833_112_932_656_237 * (1.5_f64.ln() - tiny.ln()) / 3.0;
    assert!((lb.ln() - expected_log).abs() < 1e-8);
    assert!(paired_lower_bound_95(&[1.0], &[1.0]).is_err());
    assert!(paired_lower_bound_95(&[1.0; 2], &[1.0; 3]).is_err());
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(paired_lower_bound_95(&[bad; 2], &[1.0; 2]).is_err());
        assert!(paired_lower_bound_95(&[1.0; 2], &[1.0, bad]).is_err());
        let err = evaluate_aa_campaign(&a, &b, bad).unwrap_err();
        assert!(err.contains("threshold"), "{err}");
    }
    for (num, den) in [(f64::MAX, tiny), (tiny, f64::MAX)] {
        assert!(paired_lower_bound_95(&[den; 10], &[num; 10]).is_err());
    }
}

#[test]
fn a_a_does_not_clear() {
    let arm_a = [10.0, 12.0, 11.5, 9.8, 10.4, 13.1, 11.0, 10.2, 12.5, 10.7];
    let arm_b = arm_a;
    let lb = paired_lower_bound_95(&arm_a, &arm_b).expect("compute paired lower bound");
    assert_eq!(
        lb, 1.0,
        "ten pairs of equal arms must give exact paired lower bound 1.0"
    );
    assert!(lb < 1.02, "A/A paired lower bound must not clear 1.02");

    // Constant ratio r = 1.25 returns 1.25 exact (PO-GAUNT-01).
    let scaled_b: Vec<f64> = arm_a.iter().map(|x| x * 1.25).collect();
    let lb_scaled = paired_lower_bound_95(&arm_a, &scaled_b).expect("constant ratio bound");
    assert_eq!(lb_scaled, 1.25);

    assert!(evaluate_aa_campaign(&arm_a, &arm_b, 1.02).is_ok());

    let root = workspace_root();
    let ctrls = parse_controls(
        r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0903"
seed = "PO-GAUNT-01"
gate = ["GATE-GAUNT-09"]
kind = "a-a"
target = "frob-conformance::control_runner::examples::evaluate_aa_campaign"
defect = "ten pairs of equal arms submitted as an A/A campaign against threshold 1.02"
expect = "paired lower bound 1.0000 does not clear 1.02"
fixture = "fixtures/gauntlet/ex_aa_ten_equal_arms.toml"
due = "M0"
"#,
    );
    let cfg = ControlRunnerConfig::new(root, Milestone::M0);
    let verdict = run_controls_for_gate_default("GATE-GAUNT-09", true, &ctrls, &cfg);
    assert_eq!(verdict.lines.len(), 1);
    assert_eq!(verdict.lines[0].status, ControlStatus::Caught);
    assert_eq!(*verdict.gate_line.outcome(), GateOutcome::Pass);
}

// Exercise the actual command builder in independent tier processes. Setting
// these variables in the test process would race parallel tests.
#[test]
fn mutation_targets_follow_the_isolated_run() {
    if let Some(feature) = env::var_os("FROB_TEST_TARGET_PROBE") {
        let parent = PathBuf::from(env::var_os("CARGO_TARGET_DIR").unwrap());
        let feature = feature.into_string().unwrap();
        let route = MutationRoute::LawSuite {
            crate_name: "frob-conformance".into(),
            feature: feature.clone(),
            test_target: "laws_c12".into(),
            test_name: None,
        };
        let expected = env::var_os("FROB_TEST_TARGET_EXPECTED")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env::var_os("RCH_TARGET_BASE").unwrap())
                    .join(format!("frob-control-runner-{}", std::process::id()))
            });
        let explicit = parent.join("explicit");
        for (override_dir, target) in [(None, &expected), (Some(explicit.as_path()), &explicit)] {
            let cmd = frob_conformance::control_runner::build_cargo_command(
                &workspace_root(),
                &route,
                override_dir,
                true,
            );
            assert_ne!(target, &parent);
            for key in ["CARGO_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"] {
                let setting = cmd.get_envs().find(|(name, _)| *name == key).unwrap();
                assert_eq!(setting.1, Some(target.as_os_str()));
            }
            let mut args = cmd.get_args();
            assert!(args.any(|arg| arg == "--features"));
            assert_eq!(args.next().unwrap().to_str().unwrap(), "planted");
            assert!(!args.any(|arg| arg == "--features"));
            let planted_env = cmd
                .get_envs()
                .find(|(name, _)| *name == frob_core::planted::ENV_VAR)
                .unwrap();
            assert_eq!(
                planted_env.1.and_then(|v| v.to_str()),
                Some(format!("frob-conformance/{feature}").as_str())
            );
        }
        return;
    }

    let base = isolated_target_dir("run-isolation");
    let probe = |target: &str, run: &str, feature: &str, shared: bool| {
        let parent = base.join(target);
        let mut child = std::process::Command::new(env::current_exe().unwrap());
        child
            .args(["--exact", "mutation_targets_follow_the_isolated_run"])
            .env("FROB_TEST_TARGET_PROBE", feature)
            .env("RCH_TARGET_BASE", &base)
            .env("E2E_RUN_ID", run)
            .env("CARGO_TARGET_DIR", &parent)
            .env("CARGO_BUILD_BUILD_DIR", &parent)
            .env_remove("FROB_PLANTED_TARGET_DIR")
            .env_remove("FROB_TEST_TARGET_EXPECTED");
        if shared {
            child.env("FROB_TEST_TARGET_EXPECTED", parent.join("control-runner"));
        }
        let result = child.output().unwrap();
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{result:?}"
        );
    };
    probe("frob-ka1-run1", "run1", "nc-0534", true);
    probe("frob-ka1-run1", "run1", "nc-0535", true);
    probe("frob-ka1-run2", "run2", "nc-0534", true);
    probe("frob-ka1-run1", "run2", "nc-0534", false);
    probe("global", "", "nc-0534", false);

    // FROB_PLANTED_TARGET_DIR shares one isolated target/planted directory across suites
    // when distinct from CARGO_TARGET_DIR, and refuses when equal to CARGO_TARGET_DIR.
    let prod_dir = base.join("product-run");
    let planted_dir = prod_dir.join("planted");
    let ok_shared = std::process::Command::new(env::current_exe().unwrap())
        .args(["--exact", "mutation_targets_follow_the_isolated_run"])
        .env("FROB_TEST_TARGET_PROBE", "nc-0534")
        .env("RCH_TARGET_BASE", &base)
        .env("E2E_RUN_ID", "")
        .env("CARGO_TARGET_DIR", &prod_dir)
        .env("CARGO_BUILD_BUILD_DIR", &prod_dir)
        .env("FROB_PLANTED_TARGET_DIR", &planted_dir)
        .env("FROB_TEST_TARGET_EXPECTED", &planted_dir)
        .output()
        .unwrap();
    assert!(
        ok_shared.status.success()
            && String::from_utf8_lossy(&ok_shared.stdout).contains("1 passed"),
        "distinct FROB_PLANTED_TARGET_DIR must be honored: {ok_shared:?}"
    );

    let refused_equal = std::process::Command::new(env::current_exe().unwrap())
        .args(["--exact", "mutation_targets_follow_the_isolated_run"])
        .env("FROB_TEST_TARGET_PROBE", "nc-0534")
        .env("RCH_TARGET_BASE", &base)
        .env("E2E_RUN_ID", "")
        .env("CARGO_TARGET_DIR", &prod_dir)
        .env("CARGO_BUILD_BUILD_DIR", &prod_dir)
        .env("FROB_PLANTED_TARGET_DIR", &prod_dir)
        .env("FROB_TEST_TARGET_EXPECTED", &prod_dir)
        .output()
        .unwrap();
    let refused_out = format!(
        "{}\n{}",
        String::from_utf8_lossy(&refused_equal.stdout),
        String::from_utf8_lossy(&refused_equal.stderr)
    );
    assert!(
        !refused_equal.status.success() && refused_out.contains("must not share"),
        "FROB_PLANTED_TARGET_DIR equal to CARGO_TARGET_DIR must be refused: {refused_out}"
    );
}

// ============================================================================
// 2. Missed, caught-unexpected, and stale outcomes (real scratch builds)
// ============================================================================

#[test]
fn missed_makes_gate_fail() {
    let controls_toml = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0501"
seed = "CX-262"
gate = ["GATE-DEMO-01"]
kind = "mutation"
target = "frob-noop-mut::compute"
defect = "no-op mutation feature leaves computation unchanged"
expect = "row reports 1.497 where 0.9207 is true"
feature = "cx-noop"
due = "M0"
"#;
    let ws = create_scratch_mutation_workspace(
        "missed_noop",
        "frob-noop-mut",
        "default = []\nconformance = []\ncx-noop = [\"conformance\"]\n",
        r#"#[cfg(all(feature = "conformance", not(debug_assertions)))]
compile_error!("conformance forbidden in release");

pub fn value() -> f64 {
    // Intentional no-op: cx-noop feature does not alter the value.
    0.9207
}
"#,
        r#"fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert!(
        args.iter().any(|a| a == "GATE-DEMO-01"),
        "expected gate filter GATE-DEMO-01, got {args:?}"
    );
    assert_eq!(std::env::var("FROB_MUTATION_CHILD").as_deref(), Ok("1"));
    assert_eq!(std::env::var_os("CARGO_BUILD_BUILD_DIR"), std::env::var_os("CARGO_TARGET_DIR"));
    assert!((frob_noop_mut::value() - 0.9207).abs() < 1e-4);
}
"#,
        controls_toml,
    );
    let ctrls = parse_controls(controls_toml);
    let mut cfg = ControlRunnerConfig::new(ws, Milestone::M0);
    cfg.cargo_target_dir = Some(isolated_target_dir("missed"));
    cfg.allow_m0_host_standin = false;
    cfg.tier_target = "g1_known_answers".to_owned();

    // Even when every passing entry passed (entries_passed = true), one missed control -> FAIL.
    let verdict = run_controls_for_gate_default("GATE-DEMO-01", true, &ctrls, &cfg);
    assert_eq!(verdict.lines.len(), 1);
    assert_eq!(verdict.lines[0].status, ControlStatus::Missed);
    assert_eq!(*verdict.gate_line.outcome(), GateOutcome::Fail);
}

#[test]
fn observables_are_complete_codes_terms_and_values() {
    for (expected, observed) in [
        ("FROB-REF-53", "refused with FROB-REF-532"),
        ("FROB-REF-532", "FROB-REF-532-extra"),
        ("FROB-REF-532 and FROB-REF-17", "FROB-REF-532"),
        ("radius 1.497", "radius 1.4975"),
        ("radius 1.497", "radius 11.497"),
        ("radius 1.497", "radius -1.497"),
        ("error 1/65", "error 1/650"),
        ("fixture-missing", "fixture-missing-other"),
    ] {
        assert!(
            !expect_matches(expected, observed),
            "{expected} vs {observed}"
        );
    }
    assert!(expect_matches("FROB-REF-532", "(frob-ref-532): refused"));
    assert!(expect_matches("error 1/65", "reject: error = 1/65."));
    assert!(expect_matches(
        "radius 1.497",
        "radius = 1.497; expected 0.9207"
    ));
}

#[test]
fn compile_error_quoting_expected_value_is_stale() {
    let registry = r#"schema = "frob.gauntlet.controls/1"
[[control]]
id = "NC-0503"
seed = "CX-262"
gate = ["GATE-DEMO-03"]
kind = "mutation"
target = "frob-broken-mut::compute"
defect = "the feature cannot compile"
expect = "wheel-loop row reports 1.497"
feature = "cx-broken"
due = "M0"
"#;
    let root = create_scratch_mutation_workspace(
        "compile-error",
        "frob-broken-mut",
        "default = []\nconformance = []\ncx-broken = [\"conformance\"]\n",
        r#"#[cfg(feature = "cx-broken")]
compile_error!("cannot compile wheel-loop row reports 1.497");
pub fn compute() -> i32 { 1 }
"#,
        "fn main() { assert_eq!(frob_broken_mut::compute(), 1); }",
        registry,
    );
    let mut cfg = ControlRunnerConfig::new(root, Milestone::M0);
    cfg.cargo_target_dir = Some(isolated_target_dir("compile-error"));
    let verdict =
        run_controls_for_gate_default("GATE-DEMO-03", true, &parse_controls(registry), &cfg);
    assert_eq!(verdict.lines[0].status, ControlStatus::Stale);
    assert!(
        verdict.lines[0]
            .observed
            .contains("cannot compile wheel-loop row reports 1.497")
    );
    assert!(matches!(
        verdict.gate_line.outcome(),
        GateOutcome::NotEligible(NotEligibleReason::StaleControl(id)) if id == "NC-0503"
    ));
}

#[test]
fn caught_for_wrong_reason() {
    let controls_toml = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0502"
seed = "CX-262"
gate = ["GATE-DEMO-02"]
kind = "mutation"
target = "frob-wrong-mut::compute"
defect = "mutant panics elsewhere instead of reporting 1.497"
expect = "wheel-loop row reports spectral radius 1.497 where 0.9207 is true"
feature = "cx-wrong-panic"
due = "M0"
"#;
    let ws = create_scratch_mutation_workspace(
        "wrong_reason",
        "frob-wrong-mut",
        "default = []\nconformance = []\ncx-wrong-panic = [\"conformance\"]\n",
        r#"#[cfg(all(feature = "conformance", not(debug_assertions)))]
compile_error!("conformance forbidden in release");

pub fn value() -> f64 {
    #[cfg(feature = "cx-wrong-panic")]
    panic!("unrelated index out of bounds in setup helper");
    #[cfg(not(feature = "cx-wrong-panic"))]
    {
        0.9207
    }
}
"#,
        r#"fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert!(
        args.iter().any(|a| a == "GATE-DEMO-02"),
        "expected gate filter GATE-DEMO-02, got {args:?}"
    );
    assert!((frob_wrong_mut::value() - 0.9207).abs() < 1e-4);
}
"#,
        controls_toml,
    );
    let ctrls = parse_controls(controls_toml);
    let mut cfg = ControlRunnerConfig::new(ws, Milestone::M0);
    cfg.cargo_target_dir = Some(isolated_target_dir("wrong-reason"));
    cfg.allow_m0_host_standin = false;

    let verdict = run_controls_for_gate_default("GATE-DEMO-02", true, &ctrls, &cfg);
    assert_eq!(verdict.lines.len(), 1);
    assert_eq!(
        verdict.lines[0].status,
        ControlStatus::CaughtUnexpected,
        "unrelated panic must be caught-unexpected, not caught: {:?}",
        verdict.lines[0]
    );
    assert!(!verdict.lines[0].status.counts_as_caught());
    assert!(verdict.lines[0].status.counts_as_missed());
    assert_eq!(*verdict.gate_line.outcome(), GateOutcome::Fail);
}

#[test]
fn zero_tests_matched_is_stale_not_missed() {
    // Regression: when a libtest target receives a filter matching zero tests,
    // `cargo test` exits 0 with `running 0 tests`. The runner must report `Stale`
    // rather than falsely classifying an unexecuted filter as `Missed`.
    let controls_toml = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0509"
seed = "CX-262"
gate = ["GATE-DEMO-09"]
kind = "mutation"
target = "frob-zero-mut::compute"
defect = "filter matches zero libtest cases"
expect = "row reports 1.497"
feature = "cx-zero"
due = "M0"
"#;
    let ws = create_scratch_mutation_workspace(
        "zero_tests_matched",
        "frob-zero-mut",
        "default = []\nconformance = []\ncx-zero = [\"conformance\"]\n",
        r#"#[cfg(all(feature = "conformance", not(debug_assertions)))]
compile_error!("conformance forbidden in release");

pub fn value() -> f64 {
    #[cfg(feature = "cx-zero")]
    panic!("would fail if executed");
    #[cfg(not(feature = "cx-zero"))]
    {
        0.9207
    }
}
"#,
        "#[test]\nfn unrelated_name() { assert!((frob_zero_mut::value() - 0.9207).abs() < 1e-4); }\n",
        controls_toml,
    );
    let ctrls = parse_controls(controls_toml);
    let mut cfg = ControlRunnerConfig::new(ws, Milestone::M0);
    cfg.cargo_target_dir = Some(isolated_target_dir("zero-tests"));
    cfg.allow_m0_host_standin = false;

    let verdict = run_controls_for_gate_default("GATE-DEMO-09", true, &ctrls, &cfg);
    assert_eq!(verdict.lines.len(), 1);
    assert_eq!(
        verdict.lines[0].status,
        ControlStatus::Stale,
        "empty libtest filter match must be Stale, not Missed: {:?}",
        verdict.lines[0]
    );
    assert_eq!(
        *verdict.gate_line.outcome(),
        GateOutcome::NotEligible(NotEligibleReason::StaleControl("NC-0509".to_owned()))
    );
}

#[test]
fn stale_control() {
    let controls_toml = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0503"
seed = "CX-262"
gate = ["GATE-DEMO-03"]
kind = "mutation"
target = "frob-stale-mut::compute"
defect = "feature removed from manifest"
expect = "row reports 1.497"
feature = "cx-removed"
due = "M0"
"#;
    let ws = create_scratch_mutation_workspace(
        "stale_feat",
        "frob-stale-mut",
        "default = []\nconformance = []\n",
        r#"#[cfg(all(feature = "conformance", not(debug_assertions)))]
compile_error!("conformance forbidden in release");
pub fn value() -> f64 { 0.9207 }
"#,
        "#[test]\nfn ok() { assert!((frob_stale_mut::value() - 0.9207).abs() < 1e-4); }\n",
        controls_toml,
    );
    let ctrls = parse_controls(controls_toml);
    let mut cfg = ControlRunnerConfig::new(ws, Milestone::M0);
    cfg.allow_m0_host_standin = false;

    let verdict = run_controls_for_gate_default("GATE-DEMO-03", true, &ctrls, &cfg);
    assert_eq!(verdict.lines.len(), 1);
    assert_eq!(verdict.lines[0].status, ControlStatus::Stale);
    assert!(!verdict.lines[0].status.counts_as_caught());
    assert_eq!(
        *verdict.gate_line.outcome(),
        GateOutcome::NotEligible(NotEligibleReason::StaleControl("NC-0503".to_owned()))
    );
}

// ============================================================================
// 3. Exact feature spelling, owning-crate law suite, annex DRIVERS, not-yet-due
// ============================================================================

#[test]
fn feature_as_record_names_it() {
    let controls_toml = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0412"
seed = "CX-262"
gate = ["GATE-ARENA-04"]
kind = "mutation"
target = "frob-actuate-scratch::integrate"
defect = "explicit Euler current before wheel speed"
expect = "wheel-loop row reports spectral radius 1.497 where 0.9207 is true"
feature = "cx-262"
due = "M0"
"#;
    let lib_with_cx262 = r#"#[cfg(all(feature = "conformance", not(debug_assertions)))]
compile_error!("conformance forbidden in release");

pub fn spectral_radius() -> f64 {
    #[cfg(feature = "cx-262")]
    { 1.497 }
    #[cfg(not(feature = "cx-262"))]
    { 0.9207 }
}
"#;
    let tier_test = r#"#[test]
fn wheel_loop_row() {
    let rho = frob_actuate_scratch::spectral_radius();
    assert!(
        (rho - 0.9207).abs() < 5e-4,
        "wheel-loop row reports spectral radius {rho:.3} where 0.9207 is true"
    );
}
"#;

    // 1. Crate declares exact feature `cx-262`: built with `--features gauntlet-mutations,frob-actuate-scratch/cx-262` and caught.
    let ws_ok = create_scratch_mutation_workspace(
        "feat_exact_ok",
        "frob-actuate-scratch",
        "default = []\nconformance = []\ncx-262 = [\"conformance\"]\n",
        lib_with_cx262,
        tier_test,
        controls_toml,
    );
    let ctrls = parse_controls(controls_toml);
    let route = resolve_mutation_route(
        &ws_ok,
        &ctrls.all()[0],
        "GATE-ARENA-04",
        "g1_known_answers",
        false,
    )
    .expect("resolve route");
    let args = inspect_cargo_args(&ws_ok, &route, true);
    assert!(
        args.iter()
            .any(|a| a == "gauntlet-mutations,frob-actuate-scratch/cx-262"),
        "must build exact feature from record, got args: {args:?}"
    );

    let mut cfg = ControlRunnerConfig::new(ws_ok, Milestone::M0);
    cfg.cargo_target_dir = Some(isolated_target_dir("feat-exact"));
    cfg.allow_m0_host_standin = false;
    // Empty gate filter on scratch tier target runs the single `wheel_loop_row` test.
    let verdict = run_controls_for_gate("GATE-ARENA-04", true, &ctrls, &cfg, |ctrl, c| {
        frob_conformance::control_runner::run_mutation_control(
            &c.workspace_root,
            ctrl,
            "",
            "g1_known_answers",
            c.cargo_target_dir.as_deref(),
            true,
            false,
        )
    });
    assert_eq!(verdict.lines[0].status, ControlStatus::Caught);
    assert_eq!(*verdict.gate_line.outcome(), GateOutcome::Pass);

    // 2. Same plant declared ONLY as `nc-0412` while the record names `cx-262` -> Stale!
    let ws_mismatch = create_scratch_mutation_workspace(
        "feat_exact_mismatch",
        "frob-actuate-scratch",
        "default = []\nconformance = []\nnc-0412 = [\"conformance\"]\n",
        lib_with_cx262,
        tier_test,
        controls_toml,
    );
    let mut cfg_mm = ControlRunnerConfig::new(ws_mismatch, Milestone::M0);
    cfg_mm.allow_m0_host_standin = false;
    let verdict_mm = run_controls_for_gate_default("GATE-ARENA-04", true, &ctrls, &cfg_mm);
    assert_eq!(
        verdict_mm.lines[0].status,
        ControlStatus::Stale,
        "declaring only nc-0412 when record names cx-262 must be Stale"
    );
    assert_eq!(
        *verdict_mm.gate_line.outcome(),
        GateOutcome::NotEligible(NotEligibleReason::StaleControl("NC-0412".to_owned()))
    );
}

#[test]
fn law_suite_built_in_owning_crate() {
    let ws = scratch_dir("law_suite_owning");
    let crate_dir = ws.join("crates/frob-laws-scratch");
    fs::create_dir_all(crate_dir.join("src")).expect("mkdir src");
    fs::create_dir_all(crate_dir.join("tests")).expect("mkdir tests");
    fs::write(
        ws.join("franken-stack.lock"),
        "schema = \"frob.stack.lock/1\"\n",
    )
    .expect("write lock");
    fs::write(
        ws.join("Cargo.toml"),
        "[workspace]\nresolver = \"2\"\nmembers = [\"crates/frob-laws-scratch\"]\n",
    )
    .expect("write root Cargo.toml");
    // Owning crate has NO `gauntlet-mutations` feature at all — only `conformance` + `cx-999`!
    fs::write(
        crate_dir.join("Cargo.toml"),
        r#"[package]
name = "frob-laws-scratch"
version = "0.1.0"
edition = "2024"

[features]
default = []
conformance = []
cx-999 = ["conformance"]
"#,
    )
    .expect("write crate Cargo.toml");
    fs::write(
        crate_dir.join("src/lib.rs"),
        r#"#[cfg(all(feature = "conformance", not(debug_assertions)))]
compile_error!("conformance forbidden in release");

pub fn bracket_sign() -> i32 {
    #[cfg(feature = "cx-999")]
    { -1 }
    #[cfg(not(feature = "cx-999"))]
    { 1 }
}
"#,
    )
    .expect("write src/lib.rs");
    fs::write(
        crate_dir.join("tests/laws_c99.rs"),
        r#"#[test]
fn jacobi_sign_law() {
    let s = frob_laws_scratch::bracket_sign();
    assert_eq!(s, 1, "law_c99 jacobi sign mismatch: got {s}");
}
"#,
    )
    .expect("write tests/laws_c99.rs");

    let controls_toml = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0999"
seed = "CX-999"
gate = ["GATE-LAW-99"]
kind = "mutation"
target = "crates/frob-laws-scratch/tests/laws_c99.rs::jacobi_sign_law"
defect = "flips Lie bracket sign in owning crate law suite"
expect = "law_c99 jacobi sign mismatch"
feature = "cx-999"
due = "M0"
"#;
    let ctrls = parse_controls(controls_toml);
    let route = resolve_mutation_route(&ws, &ctrls.all()[0], "GATE-LAW-99", "g0_laws", false)
        .expect("resolve law suite route");
    assert!(
        matches!(
            &route,
            MutationRoute::LawSuite {
                crate_name,
                feature,
                test_target,
                test_name
            } if crate_name == "frob-laws-scratch"
                && feature == "cx-999"
                && test_target == "laws_c99"
                && test_name.as_deref() == Some("jacobi_sign_law")
        ),
        "unexpected route: {route:?}"
    );
    let args = inspect_cargo_args(&ws, &route, true);
    assert!(
        args.windows(2)
            .any(|w| w[0] == "-p" && w[1] == "frob-laws-scratch")
            && args
                .windows(2)
                .any(|w| w[0] == "--features" && w[1] == "cx-999")
            && args
                .windows(2)
                .any(|w| w[0] == "--test" && w[1] == "laws_c99")
            && !args.iter().any(|a| a.contains("gauntlet-mutations")),
        "law suite must build in owning crate without gauntlet-mutations, got: {args:?}"
    );

    let mut cfg = ControlRunnerConfig::new(ws, Milestone::M0);
    cfg.cargo_target_dir = Some(isolated_target_dir("law-suite"));
    cfg.allow_m0_host_standin = false;
    let verdict = run_controls_for_gate_default("GATE-LAW-99", true, &ctrls, &cfg);
    assert_eq!(verdict.lines.len(), 1);
    assert_eq!(
        verdict.lines[0].status,
        ControlStatus::Caught,
        "law suite mutant must compile without gauntlet-mutations and fail -> Caught: {:?}",
        verdict.lines[0]
    );
    assert_eq!(*verdict.gate_line.outcome(), GateOutcome::Pass);
}

fn synthetic_annex_driver(ctrl: &Control) -> ControlLine {
    ControlLine::new(
        ctrl,
        ctrl.gate.first().cloned().unwrap_or_default(),
        ControlStatus::Caught,
        format!("annex-driver caught {}: {}", ctrl.id, ctrl.expect),
        "synthetic annex driver caught control",
    )
}

#[test]
fn annex_target_uses_driver() {
    let _guard = DRIVER_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let ws_name = "spark-test-annex";
    DRIVERS.unregister(ws_name);

    let ctrls = parse_controls(
        r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0888"
seed = "CX-216"
gate = ["GATE-SPARK-01"]
kind = "mutation"
target = "annex:spark-test-annex::kernel::step"
defect = "annex mutant feature inside Spark workspace"
expect = "annex test fails with mutant-216"
feature = "mutant-216"
due = "M0"
"#,
    );
    let cfg = ControlRunnerConfig::new(workspace_root(), Milestone::M0);

    // 1. With no driver registered -> Stale, gate not-eligible.
    let v_none = run_controls_for_gate_default("GATE-SPARK-01", true, &ctrls, &cfg);
    assert_eq!(v_none.lines.len(), 1);
    assert_eq!(v_none.lines[0].status, ControlStatus::Stale);
    assert_eq!(
        *v_none.gate_line.outcome(),
        GateOutcome::NotEligible(NotEligibleReason::StaleControl("NC-0888".to_owned()))
    );

    // 2. Register synthetic driver in control_runner::DRIVERS -> Caught and enters receipt.
    DRIVERS.register(ws_name, synthetic_annex_driver);
    let v_drv = run_controls_for_gate_default("GATE-SPARK-01", true, &ctrls, &cfg);
    DRIVERS.unregister(ws_name);

    assert_eq!(v_drv.lines.len(), 1);
    assert_eq!(v_drv.lines[0].status, ControlStatus::Caught);
    assert!(
        v_drv.lines[0]
            .observed
            .contains("annex-driver caught NC-0888")
    );
    let rc = v_drv.receipt_controls();
    assert_eq!(rc.len(), 1);
    assert_eq!(rc[0].id, "NC-0888");
    assert_eq!(rc[0].outcome.as_str(), "caught");
    assert_eq!(*v_drv.gate_line.outcome(), GateOutcome::Pass);
}

#[test]
fn not_yet_due_neither_blocks_nor_supports() {
    let ws = scratch_dir("not_yet_due");
    let fx_dir = ws.join("fixtures/gauntlet");
    fs::create_dir_all(&fx_dir).expect("mkdir fixtures");
    fs::write(fx_dir.join("m0_ok.toml"), "# synthetic\nval = 1\n").expect("write m0 fixture");

    // Gate GATE-WS-07 has M0 control NC-0701 (exists, caught) and M2 control NC-0702 (missing plant).
    // Gate GATE-M2-ONLY has ONLY M2 control NC-0703 (missing plant).
    let ctrls = parse_controls(
        r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0701"
seed = "GATE-GAUNT-01"
gate = ["GATE-WS-07"]
kind = "planted-input"
target = "frob-conformance::controls::check_registry"
defect = "m0 planted defect"
expect = "fails with no-control"
fixture = "fixtures/gauntlet/m0_ok.toml"
due = "M0"

[[control]]
id = "NC-0702"
seed = "GATE-GAUNT-01"
gate = ["GATE-WS-07"]
kind = "mutation"
target = "frob-future::stage"
defect = "m2 defect whose plant does not exist yet"
expect = "fails with future error"
feature = "cx-future-702"
due = "M2"

[[control]]
id = "NC-0703"
seed = "GATE-GAUNT-01"
gate = ["GATE-M2-ONLY"]
kind = "mutation"
target = "frob-future::stage"
defect = "only control is due M2"
expect = "fails with future error"
feature = "cx-future-703"
due = "M2"
"#,
    );

    // 1. At M0: NC-0701 caught, NC-0702 is not-yet-due -> GATE-WS-07 is Pass!
    let mut cfg_m0 = ControlRunnerConfig::new(ws.clone(), Milestone::M0);
    let evidence = ws.join("evidence-m0");
    cfg_m0.evidence_dir = Some(evidence.clone());
    let v_m0 = run_controls_for_gate("GATE-WS-07", true, &ctrls, &cfg_m0, |ctrl, _| {
        assert_eq!(ctrl.id, "NC-0701");
        ControlEval::Failed {
            observed: "fails with no-control".to_owned(),
        }
    });
    assert_eq!(v_m0.lines.len(), 2);
    assert_eq!(v_m0.lines[0].status, ControlStatus::Caught);
    assert_eq!(v_m0.lines[1].status, ControlStatus::NotYetDue);
    let stream = fs::read_dir(evidence)
        .expect("evidence directory")
        .map(|f| fs::read_to_string(f.expect("evidence file").path()).expect("read evidence"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(stream.matches(r#""kind":"nc""#).count(), 2, "{stream}");
    assert_eq!(stream.matches(r#""kind":"gate""#).count(), 1, "{stream}");
    for line in &v_m0.lines {
        assert_eq!(stream.matches(&format!(r#""id":"{}""#, line.id)).count(), 1);
        assert!(stream.contains(&line.expected));
        assert!(stream.contains(&line.observed));
    }
    assert_eq!(v_m0.lines[1].due.as_deref(), Some("M2"));
    assert_eq!(*v_m0.gate_line.outcome(), GateOutcome::Pass);

    // 2. At M2: NC-0702 is now due and its plant is absent -> Stale, GATE-WS-07 is NotEligible!
    let cfg_m2 = ControlRunnerConfig::new(ws.clone(), Milestone::M2);
    let v_m2 = run_controls_for_gate("GATE-WS-07", true, &ctrls, &cfg_m2, |_, _| {
        ControlEval::Failed {
            observed: "fails with no-control".to_owned(),
        }
    });
    assert_eq!(v_m2.lines[0].status, ControlStatus::Caught);
    assert_eq!(v_m2.lines[1].status, ControlStatus::Stale);
    assert_eq!(
        *v_m2.gate_line.outcome(),
        GateOutcome::NotEligible(NotEligibleReason::StaleControl("NC-0702".to_owned()))
    );

    // 3. GATE-M2-ONLY whose only control is due M2 is NotEligible at M0 (not-yet-due never supports a pass).
    let v_only = run_controls_for_gate("GATE-M2-ONLY", true, &ctrls, &cfg_m0, |_, _| {
        unreachable!("M2 control must not run at M0")
    });
    assert_eq!(v_only.lines.len(), 1);
    assert_eq!(v_only.lines[0].status, ControlStatus::NotYetDue);
    assert_eq!(
        *v_only.gate_line.outcome(),
        GateOutcome::NotEligible(NotEligibleReason::NoControl)
    );
}

// ============================================================================
// 4. Mutation guard (manifest rules + real release compile-fail)
// ============================================================================

#[test]
fn mutation_guard() {
    let controls_toml = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0412"
seed = "CX-262"
gate = ["GATE-ARENA-04"]
kind = "mutation"
target = "frob-guard-probe::stage"
defect = "explicit Euler"
expect = "spectral radius 1.497"
feature = "cx-262"
due = "M0"
"#;
    let guarded_lib = r#"#[cfg(all(feature = "conformance", not(debug_assertions)))]
compile_error!("frob-guard-probe: conformance forbidden in release builds");

pub fn probe() -> u32 { 1 }
"#;

    // 1. Control feature NOT implying `conformance` -> fails naming crate and feature.
    let ws1 = create_scratch_mutation_workspace(
        "mg_no_impl",
        "frob-guard-probe",
        "default = []\nconformance = []\ncx-262 = []\n",
        guarded_lib,
        "",
        controls_toml,
    );
    let r1 = check_mutation_guard(&ws1, true).expect("run guard ws1");
    assert!(
        !r1.is_ok(),
        "feature without conformance implication must fail"
    );
    assert!(
        r1.violations
            .iter()
            .any(|v| v.crate_name == "frob-guard-probe" && v.feature == "cx-262"),
        "expected violation naming crate and feature, got: {:?}",
        r1.violations
    );

    // 2. Mutation feature listed in `default` -> fails naming crate and feature.
    let ws2 = create_scratch_mutation_workspace(
        "mg_in_default",
        "frob-guard-probe",
        "default = [\"cx-262\"]\nconformance = []\ncx-262 = [\"conformance\"]\n",
        guarded_lib,
        "",
        controls_toml,
    );
    let r2 = check_mutation_guard(&ws2, true).expect("run guard ws2");
    assert!(!r2.is_ok(), "mutation feature in default must fail");
    assert!(
        r2.violations
            .iter()
            .any(|v| v.crate_name == "frob-guard-probe"
                && v.feature == "cx-262"
                && v.rule == "mutation-in-default"),
        "got: {:?}",
        r2.violations
    );

    // 3. Crate declaring `conformance` without compile_error! guard line -> fails naming crate & feature.
    let ws3 = create_scratch_mutation_workspace(
        "mg_no_guard_line",
        "frob-guard-probe",
        "default = []\nconformance = []\ncx-262 = [\"conformance\"]\n",
        "pub fn probe() -> u32 { 1 }\n",
        "",
        controls_toml,
    );
    let r3 = check_mutation_guard(&ws3, true).expect("run guard ws3");
    assert!(
        !r3.is_ok(),
        "crate lacking release compile_error! guard must fail"
    );
    assert!(
        r3.violations
            .iter()
            .any(|v| v.crate_name == "frob-guard-probe"
                && (v.feature == "cx-262" || v.feature == "conformance")
                && v.rule == "missing-release-guard"),
        "got: {:?}",
        r3.violations
    );

    // 4. Clean scratch crate passes guard AND compile-fail: `--release --features cx-262` does NOT compile!
    let ws_ok = create_scratch_mutation_workspace(
        "mg_clean_compile_fail",
        "frob-guard-probe",
        "default = []\nconformance = []\ncx-262 = [\"conformance\"]\n",
        guarded_lib,
        "",
        controls_toml,
    );
    // Also add release guard to scratch frob-conformance so ws_ok is 100% clean.
    fs::write(
        ws_ok.join("crates/frob-conformance/src/lib.rs"),
        "#[cfg(all(feature = \"gauntlet-mutations\", not(debug_assertions)))]\ncompile_error!(\"forbidden\");\n",
    )
    .expect("write conf guard");
    let r_ok = check_mutation_guard(&ws_ok, true).expect("run guard ws_ok");
    assert!(
        r_ok.is_ok(),
        "clean scratch workspace must pass: {:?}",
        r_ok.violations
    );

    let err_out = verify_release_build_fails(
        &ws_ok.join("crates/frob-guard-probe/Cargo.toml"),
        None,
        "cx-262",
        &isolated_target_dir("mg-release-fail"),
        true,
    )
    .expect("release build with --features cx-262 MUST fail to compile");
    assert!(
        err_out.contains("conformance forbidden in release builds"),
        "expected compile_error! message, got:\n{err_out}"
    );
}

// ============================================================================
// 5. Rule 4 (suspect report & dispositions) and Rule 5 (permanent controls)
// ============================================================================

fn sample_gates_and_controls() -> (GateRegistry, Controls) {
    let gates = parse_gates(
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-01"
claim = "known-answer"
claim_id = "INV-GAUNT-02"
section = "38.15"
threshold = "every pass gate catches its controls"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-0001", "NC-0002"]

[[gate.part]]
milestone = "M0"
status = "pass"
measured = "ok"
evidence = []
recorded = { date = "2026-11-24", session = "rec-1", implemented_by = "" }

[[gate]]
id = "GATE-ARENA-04"
claim = "known-answer"
claim_id = "GATE-ARENA-04"
section = "24.17"
threshold = "wheel-loop stability"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0412"]

[[gate.part]]
milestone = "M1"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#,
    );
    let controls = parse_controls(
        r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0001"
seed = "GATE-GAUNT-01"
gate = ["GATE-GAUNT-01"]
kind = "planted-input"
target = "frob-conformance::controls::check_registry"
defect = "empty controls pass"
expect = "fails with no-control"
fixture = "fixtures/gauntlet/v0_empty_controls.toml"
due = "M0"

[[control]]
id = "NC-0002"
seed = "GATE-GAUNT-01"
gate = ["GATE-GAUNT-01"]
kind = "planted-input"
target = "frob-conformance::controls::validate"
defect = "never-caught planted control"
expect = "fails with fixture-missing"
fixture = "fixtures/gauntlet/v0_missing_fixture_header.toml"
due = "M0"

[[control]]
id = "NC-0412"
seed = "CX-262"
gate = ["GATE-ARENA-04"]
kind = "mutation"
target = "frob-actuate::stage::integrate"
defect = "explicit Euler"
expect = "spectral radius 1.497"
feature = "cx-262"
due = "M1"
"#,
    );
    (gates, controls)
}

#[test]
fn suspect_listed() {
    let (gates, controls) = sample_gates_and_controls();
    let hist_dir = scratch_dir("suspect_hist");
    let hist_file = hist_dir.join("control_history.ndjson");
    // Only NC-0001 has a recorded `caught` entry; NC-0002 has zero caught runs.
    append_history_entry(
        &hist_file,
        &ControlHistoryEntry {
            id: "NC-0001".to_owned(),
            gate: "GATE-GAUNT-01".to_owned(),
            receipt: "a".repeat(64),
            outcome: "caught".to_owned(),
            commit: "1234567".to_owned(),
            session: "rec-1".to_owned(),
            date: "2026-11-24".to_owned(),
        },
    )
    .expect("append history");
    let history = parse_history_ndjson(
        &fs::read_to_string(&hist_file).unwrap(),
        "control_history.ndjson",
    )
    .expect("parse history");

    let report = build_suspect_report(
        Milestone::M0,
        &gates,
        &controls,
        &history,
        &ControlReviews::default(),
        &BTreeSet::new(),
    );
    assert_eq!(report.suspects.len(), 1);
    assert_eq!(report.suspects[0].id, "NC-0002");
    assert_eq!(report.suspects[0].cause, SuspectCause::NeverCaught);
    assert!(report.blocks_exit());

    // A stale control is also listed even if it had an older caught line.
    let mut stale_set = BTreeSet::new();
    stale_set.insert("NC-0001".to_owned());
    let report_stale = build_suspect_report(
        Milestone::M0,
        &gates,
        &controls,
        &history,
        &ControlReviews::default(),
        &stale_set,
    );
    assert!(
        report_stale
            .suspects
            .iter()
            .any(|s| s.id == "NC-0001" && s.cause == SuspectCause::Stale)
    );
}

#[test]
fn suspect_needs_disposition() {
    let (gates, controls) = sample_gates_and_controls();
    let history = vec![ControlHistoryEntry {
        id: "NC-0001".to_owned(),
        gate: "GATE-GAUNT-01".to_owned(),
        receipt: "b".repeat(64),
        outcome: "caught".to_owned(),
        commit: "1234567".to_owned(),
        session: "rec-1".to_owned(),
        date: "2026-11-24".to_owned(),
    }];

    // Without disposition -> blocks exit with suspect-undisposed.
    let rep_blocked = build_suspect_report(
        Milestone::M0,
        &gates,
        &controls,
        &history,
        &ControlReviews::default(),
        &BTreeSet::new(),
    );
    assert!(rep_blocked.blocks_exit());
    assert!(rep_blocked.format_report().contains("suspect-undisposed"));

    // Withdrawn without a reason is refused by the review parser.
    let bad_withdrawn = r#"schema = "frob.gauntlet.control_reviews/1"

[[review]]
id = "NC-0002"
disposition = "withdrawn"
reason = ""
milestone = "M0"
"#;
    assert!(ControlReviews::parse_str(bad_withdrawn, CONTROL_REVIEWS_PATH).is_err());

    // Valid disposition (`replanted`, `gate-strengthened`, or `withdrawn` with reason) unblocks exit.
    for (disp, reason) in [
        ("replanted", "defect restated on current API"),
        (
            "gate-strengthened",
            "added assertion on missing fixture header",
        ),
        ("withdrawn", "superseded by NC-0009 after schema migration"),
    ] {
        let rev_toml = format!(
            r#"schema = "frob.gauntlet.control_reviews/1"

[[review]]
id = "NC-0002"
disposition = "{disp}"
reason = "{reason}"
milestone = "M0"
session = "rev-1"
date = "2026-11-24"
"#
        );
        let reviews = ControlReviews::parse_str(&rev_toml, CONTROL_REVIEWS_PATH)
            .expect("parse valid disposition");
        let rep = build_suspect_report(
            Milestone::M0,
            &gates,
            &controls,
            &history,
            &reviews,
            &BTreeSet::new(),
        );
        assert!(
            !rep.blocks_exit(),
            "disposition `{disp}` must unblock exit: {}",
            rep.format_report()
        );
        assert_eq!(rep.suspects[0].disposition, Disposition::parse(disp));
    }
}

#[test]
fn suspect_milestone_from_env() {
    let (gates, controls) = sample_gates_and_controls();
    let empty_hist = Vec::new();
    let empty_rev = ControlReviews::default();
    let empty_stale = BTreeSet::new();

    // Explicit `FROB_MILESTONE=M1` selects controls of gates due by M1 (M0 + M1).
    let m1 = resolve_review_milestone(Some("M1"), &gates).expect("resolve M1");
    assert_eq!(m1, Milestone::M1);
    let rep_m1 = build_suspect_report(m1, &gates, &controls, &empty_hist, &empty_rev, &empty_stale);
    assert_eq!(
        rep_m1.due_controls,
        vec!["NC-0001", "NC-0002", "NC-0412"],
        "M1 review must select all controls due by M1"
    );

    // Unset `FROB_MILESTONE` takes the current milestone from gates.toml (M0), NEVER "no controls".
    let m_cur =
        resolve_review_milestone(Some(""), &gates).expect("resolve default current milestone");
    assert_eq!(m_cur, Milestone::M0);
    let rep_m0 = build_suspect_report(
        m_cur,
        &gates,
        &controls,
        &empty_hist,
        &empty_rev,
        &empty_stale,
    );
    assert!(
        !rep_m0.due_controls.is_empty(),
        "unset FROB_MILESTONE must select current milestone's controls, never empty"
    );
    assert_eq!(rep_m0.due_controls, vec!["NC-0001", "NC-0002"]);
}

#[test]
fn permanent_cannot_be_removed() {
    let ws = scratch_dir("perm_ctrl");
    let gates = parse_gates(
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-01"
claim = "known-answer"
claim_id = "INV-GAUNT-02"
section = "38.15"
threshold = "permanent control rule"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-0001", "NC-0002"]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }

[[gate]]
id = "GATE-GAUNT-10"
claim = "known-answer"
claim_id = "INV-GAUNT-06"
section = "38.15"
threshold = "status accounting"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-0002"]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#,
    );

    let prev_src = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0001"
seed = "GATE-GAUNT-01"
gate = ["GATE-GAUNT-01"]
kind = "planted-input"
target = "frob-conformance::controls::check_registry"
defect = "empty controls pass"
expect = "fails with no-control"
fixture = "fixtures/gauntlet/v0_empty_controls.toml"

[[control]]
id = "NC-0002"
seed = "CX-900"
gate = ["GATE-GAUNT-01", "GATE-GAUNT-10"]
kind = "planted-input"
target = "frob-conformance::controls::check_registry"
defect = "false certificate found in use becomes permanent control"
expect = "rejects false certificate"
fixture = "fixtures/gauntlet/v0_empty_controls.toml"
permanent = true
"#;
    let prev = parse_controls(prev_src);

    // 1. Deleting permanent control NC-0002 -> PermanentControlRemoved.
    let deleted_src = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0001"
seed = "GATE-GAUNT-01"
gate = ["GATE-GAUNT-01"]
kind = "planted-input"
target = "frob-conformance::controls::check_registry"
defect = "empty controls pass"
expect = "fails with no-control"
fixture = "fixtures/gauntlet/v0_empty_controls.toml"
"#;
    let err_del = load_and_validate(deleted_src, CONTROLS_PATH, Some(&prev), &gates, &ws)
        .expect_err("deleting a permanent control must fail");
    assert!(
        err_del
            .iter()
            .any(|f| f.record == "NC-0002" && f.reason == ControlReason::PermanentControlRemoved),
        "expected permanent-control-removed on deletion, got: {err_del:?}"
    );

    // 2. Detaching GATE-GAUNT-10 from permanent control NC-0002 -> PermanentControlRemoved.
    let detached_src = prev_src.replace(
        r#"gate = ["GATE-GAUNT-01", "GATE-GAUNT-10"]"#,
        r#"gate = ["GATE-GAUNT-01"]"#,
    );
    let err_det = load_and_validate(&detached_src, CONTROLS_PATH, Some(&prev), &gates, &ws)
        .expect_err("detaching a gate from a permanent control must fail");
    assert!(
        err_det
            .iter()
            .any(|f| f.record == "NC-0002" && f.reason == ControlReason::PermanentControlRemoved),
        "expected permanent-control-removed on detach, got: {err_det:?}"
    );

    // 3. Clearing permanent = true -> PermanentControlRemoved.
    let unperm_src = prev_src.replace("permanent = true", "permanent = false");
    let err_unperm = load_and_validate(&unperm_src, CONTROLS_PATH, Some(&prev), &gates, &ws)
        .expect_err("clearing permanent flag must fail");
    assert!(
        err_unperm
            .iter()
            .any(|f| f.record == "NC-0002" && f.reason == ControlReason::PermanentControlRemoved),
        "expected permanent-control-removed on clearing permanent flag, got: {err_unperm:?}"
    );
}

#[test]
fn runner_verdict_deterministic_twice() {
    let root = workspace_root();
    let (controls, _) = Controls::load(&root).expect("load real controls.toml");
    let cfg = ControlRunnerConfig::new(root, Milestone::M0);
    let v1 = run_controls_for_gate_default("GATE-GAUNT-01", true, &controls, &cfg);
    let v2 = run_controls_for_gate_default("GATE-GAUNT-01", true, &controls, &cfg);
    assert_eq!(v1.lines, v2.lines);
    assert_eq!(v1.gate_line, v2.gate_line);
    assert_eq!(*v1.gate_line.outcome(), GateOutcome::Pass);
    let expected = [
        ("NC-0001", "no-control"),
        ("NC-0449", "[missing-verb] C-01 (verb)"),
        ("NC-0450", "[uncaught-control] C-01 (failing_test.control)"),
        ("NC-0451", "[forbidden-verified-word]"),
        ("NC-0452", "[unlabeled-threshold]"),
        ("NC-0453", "[foundation-missing-pin]"),
        (
            "NC-0543",
            "missed: control runner flags survived control and refuses GATE-GAUNT-01",
        ),
    ];
    assert_eq!(v1.caught_count(), expected.len(), "{:?}", v1.lines);
    for (id, reason) in expected {
        let line = v1.lines.iter().find(|line| line.id == id).expect(id);
        assert_eq!(line.status, ControlStatus::Caught, "{line:?}");
        assert!(line.observed.contains(reason), "{line:?}");
    }
}

#[test]
fn nc_0543_noop_control_plant_rejects_bad_fixture() {
    let root = workspace_root();
    let (controls, _) = Controls::load(&root).expect("load real controls.toml");
    let cfg = ControlRunnerConfig::new(root.clone(), Milestone::M0);
    let nc = controls.get("NC-0543").expect("NC-0543 registered").clone();

    // Real fixture must be caught by running the no-op plant through run_controls_for_gate.
    let one = Controls::parse_str(
        &frob_conformance::controls::serialize_controls_file(std::slice::from_ref(&nc)),
        "nc0543.toml",
    )
    .expect("parse single NC-0543");
    let ok = run_controls_for_gate_default("GATE-GAUNT-01", true, &one, &cfg);
    assert_eq!(*ok.gate_line.outcome(), GateOutcome::Pass);
    assert_eq!(ok.lines.len(), 1);
    assert_eq!(ok.lines[0].status, ControlStatus::Caught);

    // Tampered fixture lacking `plant = "noop-control"` must be refused as Stale (never vacuous).
    let scratch = scratch_dir("nc0543-bad");
    let bad_rel = "fixtures/gauntlet/own_gaunt01_noop_control.toml";
    let bad_path = scratch.join(bad_rel);
    fs::create_dir_all(bad_path.parent().unwrap()).expect("mkdir scratch");
    fs::write(
        &bad_path,
        "# synthetic\n[cases.NC-0543]\nplant = \"wrong-plant\"\n",
    )
    .expect("write bad fixture");
    let bad_cfg = ControlRunnerConfig::new(scratch, Milestone::M0);
    let stale = run_controls_for_gate_default("GATE-GAUNT-01", true, &one, &bad_cfg);
    assert_eq!(stale.lines.len(), 1);
    assert_eq!(stale.lines[0].status, ControlStatus::Stale);
}

#[test]
fn construction_controls_reject_crossed_absent_and_clean_plants() {
    let root = workspace_root();
    let (controls, _) = Controls::load(&root).unwrap();
    let cfg = ControlRunnerConfig::new(root, Milestone::M0);
    let run = |ctrl: &Control| {
        let raw = frob_conformance::controls::serialize_controls_file(std::slice::from_ref(ctrl));
        let one = Controls::parse_str(&raw, "crossed.toml").unwrap();
        let verdict = run_controls_for_gate_default("GATE-GAUNT-01", true, &one, &cfg);
        assert_ne!(*verdict.gate_line.outcome(), GateOutcome::Pass);
        assert_eq!(verdict.lines.len(), 1);
        verdict.lines[0].status
    };
    let mut threshold = controls.get("NC-0452").unwrap().clone();
    threshold.fixture = controls.get("NC-0453").unwrap().fixture.clone();
    assert_eq!(run(&threshold), ControlStatus::CaughtUnexpected);
    threshold.fixture = Some("fixtures/gauntlet/nonexistent-d2-plant.md".to_owned());
    assert_eq!(run(&threshold), ControlStatus::Stale);

    // The foundation defect is a reading-rule error in an otherwise valid shape.
    let mut shape = controls.get("NC-0451").unwrap().clone();
    shape.fixture = controls.get("NC-0453").unwrap().fixture.clone();
    assert_eq!(run(&shape), ControlStatus::Missed);
}

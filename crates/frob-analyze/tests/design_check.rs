#![forbid(unsafe_code)]

//! Owned integration tests for `frob-analyze` 8-stage `design check`, bounded CEGIS repair,
//! `explain run` failure taxonomy, and `H_0 / H_1` TDA reachability (`RCB-07D`).

use std::time::Instant;

use frob_actuate::envelope::MotorEnvelope;
use frob_analyze::{
    CegisOutcome, DesignCheckInput, FailureClass, StageStatus, compute_rips_h0_h1,
    explain_run_telemetry, run_design_check_8_stage, synthesize_cart_repair_verified,
};
use frob_core::m1_contracts::ContactEnergyTelemetry;
use frob_core::qty::{Current, Resistance, TorqueConstant, Voltage};

#[test]
fn eight_stage_design_check_cegis_and_tda_h0_h1_pass_under_budget() {
    let motor = MotorEnvelope {
        torque_constant: TorqueConstant::new(0.15),
        phase_resistance: Resistance::new(0.4),
        max_phase_current: Current::new(15.0),
        max_bus_voltage: Voltage::new(24.0),
    };

    // 1. Failing 75 mm cart at 50 N load, 2.4 N*m axle, mu = 0.85 -> Stage 6 stalls,
    // Stage 8 CEGIS synthesizes verified repair within <= 16 iters and < 2.0s!
    let t0 = Instant::now();
    let input = DesignCheckInput {
        fbot_source: "name = \"cart-75\"\nfamily = \"cart-2wd\"\nwheel_radius = 75 mm\nchassis_mass = 8.5 kg\naxle_torque = 2.4 N*m\n".to_owned(),
        motor,
        lip_height_m: 0.012,
        front_axle_load_n: 50.0,
        mu: 0.85,
        max_torque_budget_nm: 3.6,
        reachable_samples: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        rips_radius: 1.05,
    };
    let rep = run_design_check_8_stage(&input);
    assert!(t0.elapsed().as_secs_f64() < 2.0);
    assert_eq!(rep.stages.len(), 8);
    assert!(!rep.overall_pass);
    match rep.cegis_outcome {
        CegisOutcome::VerifiedRepair { proposal, .. } => {
            assert!(proposal.iterations_used <= 16);
            assert!(!rep.next_actions.is_empty());
        }
        other => panic!("expected CEGIS verified repair, got {other:?}"),
    }

    // 2. TDA H_0 / H_1 oracle: unit square boundary (radius 1.05 -> 4 edges, 0 triangles) has beta_0 = 1, beta_1 = 1;
    // raising radius to 1.5 fills diagonals & triangles -> contractible disk beta_0 = 1, beta_1 = 0!
    let square = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let hole = compute_rips_h0_h1(&square, 1.05);
    assert_eq!(hole.beta_0, 1);
    assert_eq!(hole.beta_1, 1);
    let filled = compute_rips_h0_h1(&square, 1.5);
    assert_eq!(filled.beta_0, 1);
    assert_eq!(filled.beta_1, 0);

    // 3. explain run failure taxonomy
    let energy_ok = ContactEnergyTelemetry {
        delta_t_j: 0.5,
        delta_v_j: 0.5,
        w_act_j: 1.2,
        d_fric_j: 0.2,
        d_impact_j: 0.0,
        d_reg_j: 0.0,
        solver_fallback: None,
        symmetry_bypass_reason: None,
    };
    let ex_stall = explain_run_telemetry(&energy_ok, 1e-6, false, true, 1.0);
    assert_eq!(ex_stall.class, FailureClass::TorqueStall);
    let ex_slip = explain_run_telemetry(&energy_ok, 1e-6, true, false, 1.0);
    assert_eq!(ex_slip.class, FailureClass::FrictionSlip);

    // Non-finite energy residual or thermal derate must fail closed (never FailureClass::Pass)
    let mut energy_nan = energy_ok.clone();
    energy_nan.delta_t_j = f64::NAN;
    let ex_nan_e = explain_run_telemetry(&energy_nan, 1e-6, true, true, 1.0);
    assert_eq!(ex_nan_e.class, FailureClass::EnergyConservationViolation);
    let ex_nan_th = explain_run_telemetry(&energy_ok, 1e-6, true, true, f64::NAN);
    assert_eq!(ex_nan_th.class, FailureClass::ThermalDerateLimit);

    // Non-finite or negative filtration radius must not silently clamp to 0 and connect points.
    let dup_pts = [[0.0, 0.0], [0.0, 0.0], [1.0, 0.0]];
    let nan_rips = compute_rips_h0_h1(&dup_pts, f64::NAN);
    assert_eq!(nan_rips.edges, 0);
    assert_eq!(nan_rips.beta_0, 3);
    let neg_rips = compute_rips_h0_h1(&dup_pts, -0.5);
    assert_eq!(neg_rips.edges, 0);
    assert_eq!(neg_rips.beta_0, 3);

    // At radius = 0.0, distinct nearby points (5e-7 apart) must NOT connect (only exact duplicates),
    // and huge finite coordinates must not spuriously connect via r^2 overflow.
    let close_distinct = [[0.0, 0.0], [5e-7, 0.0]];
    let zero_r = compute_rips_h0_h1(&close_distinct, 0.0);
    assert_eq!(zero_r.edges, 0);
    assert_eq!(zero_r.beta_0, 2);
    let exact_dup = [[0.0, 0.0], [0.0, 0.0]];
    let zero_r_dup = compute_rips_h0_h1(&exact_dup, 0.0);
    assert_eq!(zero_r_dup.edges, 1);
    assert_eq!(zero_r_dup.beta_0, 1);
    let huge_pts = [[0.0, 0.0], [2e200, 0.0]];
    let huge_r = compute_rips_h0_h1(&huge_pts, 1e200);
    assert_eq!(huge_r.edges, 0);
    assert_eq!(huge_r.beta_0, 2);

    // Missing `axle_torque` must fail Stage 4 and Stage 6 instead of silently passing with 0 N*m.
    let missing_tau = DesignCheckInput {
        fbot_source:
            "name = \"no-tau\"\nfamily = \"cart-2wd\"\nwheel_radius = 65 mm\nchassis_mass = 8.5 kg\n"
                .to_owned(),
        ..input.clone()
    };
    let rep_missing = run_design_check_8_stage(&missing_tau);
    assert!(!rep_missing.overall_pass);
    assert_eq!(rep_missing.stages[3].status, StageStatus::Fail);
    assert_eq!(rep_missing.stages[5].status, StageStatus::Fail);

    // CEGIS repair must fail closed cleanly on non-finite climb inputs or infinite torque budgets.
    let doc = frob_design::parse_fbot(
        "name = \"stall\"\nfamily = \"cart-2wd\"\nwheel_radius = 40 mm\nchassis_mass = 8.5 kg\naxle_torque = 0.5 N*m\n",
    )
    .unwrap();
    let bad_budget = synthesize_cart_repair_verified(
        &doc,
        Some(&motor),
        0.035,
        80.0,
        0.5,
        f64::INFINITY,
        None,
        |_| Ok(()),
    );
    assert!(matches!(
        bad_budget,
        CegisOutcome::AnalyticalFallback {
            iterations_used: 8,
            ..
        }
    ));
    let nan_lip = synthesize_cart_repair_verified(
        &doc,
        Some(&motor),
        f64::NAN,
        80.0,
        0.5,
        10.0,
        None,
        |_| Ok(()),
    );
    assert!(matches!(
        nan_lip,
        CegisOutcome::AnalyticalFallback {
            iterations_used: 0,
            ..
        }
    ));
}

#[test]
fn stage5_power_balance_is_wired_to_motor_envelope_and_rejects_invalid_motor_params() {
    // Negative torque_constant previously passed Stage 5 with residual = 0.0 J because Stage 5
    // tautologically set p_in = p_mech + p_loss instead of env_check.required_voltage * required_current.
    let bad_kt_motor = MotorEnvelope {
        torque_constant: TorqueConstant::new(-0.15),
        phase_resistance: Resistance::new(0.4),
        max_phase_current: Current::new(15.0),
        max_bus_voltage: Voltage::new(24.0),
    };
    let bad_kt = DesignCheckInput {
        fbot_source: "name = \"cart-75\"\nfamily = \"cart-2wd\"\nwheel_radius = 75 mm\nchassis_mass = 8.5 kg\naxle_torque = 2.4 N*m\n".to_owned(),
        motor: bad_kt_motor,
        lip_height_m: 0.012,
        front_axle_load_n: 41.69,
        mu: 0.85,
        max_torque_budget_nm: 3.6,
        reachable_samples: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        rips_radius: 1.5,
    };
    let rep_kt = run_design_check_8_stage(&bad_kt);
    assert_eq!(rep_kt.stages[4].name, "first_law_power_balance");
    assert_eq!(rep_kt.stages[4].status, StageStatus::Fail);

    // Sub-2^-40 resistance gets clamped inside MotorEnvelope::check_point, creating a real mismatch
    // between V_req * I_req and p_mech + I_req^2 * R_raw that Stage 5 must now catch.
    let tiny_r_motor = MotorEnvelope {
        torque_constant: TorqueConstant::new(0.15),
        phase_resistance: Resistance::new(1.0e-15),
        max_phase_current: Current::new(1000.0),
        max_bus_voltage: Voltage::new(240.0),
    };
    let tiny_r = DesignCheckInput {
        fbot_source: "name = \"cart-75\"\nfamily = \"cart-2wd\"\nwheel_radius = 75 mm\nchassis_mass = 8.5 kg\naxle_torque = 240.0 N*m\n".to_owned(),
        motor: tiny_r_motor,
        ..bad_kt
    };
    let rep_r = run_design_check_8_stage(&tiny_r);
    assert_eq!(rep_r.stages[4].status, StageStatus::Fail);
}

#[test]
fn stage_8_cegis_rechecks_all_stages_and_respects_motor_envelope_6473() {
    let motor_8a = MotorEnvelope {
        torque_constant: TorqueConstant::new(0.15),
        phase_resistance: Resistance::new(0.4),
        max_phase_current: Current::new(8.0),
        max_bus_voltage: Voltage::new(24.0),
    };
    let cart_75 = "name = \"cart-75\"\nfamily = \"cart-2wd\"\nwheel_radius = 75 mm\nchassis_mass = 8.5 kg\naxle_torque = 2.4 N*m\n";
    let base_60n_8a = DesignCheckInput {
        fbot_source: cart_75.to_owned(),
        motor: motor_8a,
        lip_height_m: 0.012,
        front_axle_load_n: 60.0,
        mu: 0.85,
        max_torque_budget_nm: 3.6,
        reachable_samples: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        rips_radius: 1.05,
    };

    // 1. Exact #6473 witness: 60 N front axle load with an 8 A motor limit (max 1.2 N*m/wheel =
    // 2.4 N*m axle). Climbing at 75 mm needs >= 2.91 N*m (Strategy B previously proposed 3.0 N*m,
    // requiring 10 A/wheel > 8 A). Stage 8 MUST reject that repair and return AnalyticalFallback.
    let rep_8a = run_design_check_8_stage(&base_60n_8a);
    assert_eq!(rep_8a.stages.len(), 8);
    assert!(!rep_8a.overall_pass);
    assert_eq!(rep_8a.stages[3].status, StageStatus::Pass);
    assert_eq!(rep_8a.stages[5].status, StageStatus::Fail);
    assert_eq!(rep_8a.stages[7].status, StageStatus::Fail);
    assert!(rep_8a.next_actions.is_empty());
    match &rep_8a.cegis_outcome {
        CegisOutcome::AnalyticalFallback {
            reason,
            iterations_used,
        } => {
            assert!(*iterations_used <= 16);
            assert!(
                reason.contains("motor_axle_cap=2.40N*m"),
                "expected fallback reason to cite motor envelope cap, got: {reason}"
            );
        }
        other => panic!("expected AnalyticalFallback for 60 N / 8 A witness, got {other:?}"),
    }

    // 2. Positive control: raising the motor limit to 12 A (3.6 N*m axle cap) makes 3.0 N*m
    // electrically feasible (10 A/wheel <= 12 A), and re-running the full 8-stage check on the
    // rendered repaired `.fbot` passes every stage.
    let input_12a = DesignCheckInput {
        motor: MotorEnvelope {
            max_phase_current: Current::new(12.0),
            ..motor_8a
        },
        ..base_60n_8a.clone()
    };
    let rep_12a = run_design_check_8_stage(&input_12a);
    assert!(!rep_12a.overall_pass);
    match &rep_12a.cegis_outcome {
        CegisOutcome::VerifiedRepair {
            proposal,
            repaired_doc,
        } => {
            assert_eq!(proposal.field, "axle_torque");
            assert!(proposal.iterations_used <= 16);
            assert!(!rep_12a.next_actions.is_empty());
            let rechecked = run_design_check_8_stage(&DesignCheckInput {
                fbot_source: frob_design::render_canonical_fbot(repaired_doc),
                ..input_12a.clone()
            });
            assert!(
                rechecked.overall_pass,
                "repaired design must pass all 8 stages: {rechecked:?}"
            );
            assert_eq!(rechecked.cegis_outcome, CegisOutcome::AlreadyFeasible);
            assert!(
                rechecked
                    .stages
                    .iter()
                    .all(|s| s.status == StageStatus::Pass),
                "every stage must pass on repaired design: {:?}",
                rechecked.stages
            );
        }
        other => panic!("expected VerifiedRepair with 12 A motor, got {other:?}"),
    }

    // 3. Positive control: at 50 N load with the same 8 A motor, shrinking wheel_radius keeps
    // axle_torque at 2.4 N*m (8.0 A <= 8.0 A) and clears Stage 6 while passing all stages 1..=7.
    let input_50n_8a = DesignCheckInput {
        front_axle_load_n: 50.0,
        ..base_60n_8a.clone()
    };
    let rep_radius = run_design_check_8_stage(&input_50n_8a);
    match &rep_radius.cegis_outcome {
        CegisOutcome::VerifiedRepair {
            proposal,
            repaired_doc,
        } => {
            assert_eq!(proposal.field, "wheel_radius");
            let rechecked = run_design_check_8_stage(&DesignCheckInput {
                fbot_source: frob_design::render_canonical_fbot(repaired_doc),
                ..input_50n_8a.clone()
            });
            assert!(rechecked.overall_pass);
            assert_eq!(rechecked.cegis_outcome, CegisOutcome::AlreadyFeasible);
        }
        other => panic!("expected VerifiedRepair via wheel_radius at 50 N / 8 A, got {other:?}"),
    }

    // 4a. Reverse-bug check: Stage 6 climbs (3.0 N*m at 40 N load), but Stage 4 FAILS the 8 A
    // current limit. Stage 8 must NOT report AlreadyFeasible; instead it repairs axle_torque down
    // to 2.4 N*m (8 A), which satisfies both Stage 4 and Stage 6 on full re-check.
    let overcurrent_40n = DesignCheckInput {
        fbot_source: "name = \"cart-overcurrent\"\nfamily = \"cart-2wd\"\nwheel_radius = 75 mm\nchassis_mass = 8.5 kg\naxle_torque = 3.0 N*m\n".to_owned(),
        front_axle_load_n: 40.0,
        ..base_60n_8a.clone()
    };
    let rep_overcurrent_40n = run_design_check_8_stage(&overcurrent_40n);
    assert!(!rep_overcurrent_40n.overall_pass);
    assert_eq!(rep_overcurrent_40n.stages[3].status, StageStatus::Fail);
    assert_eq!(rep_overcurrent_40n.stages[5].status, StageStatus::Pass);
    match &rep_overcurrent_40n.cegis_outcome {
        CegisOutcome::VerifiedRepair {
            proposal,
            repaired_doc,
        } => {
            assert_eq!(proposal.field, "axle_torque");
            let rechecked = run_design_check_8_stage(&DesignCheckInput {
                fbot_source: frob_design::render_canonical_fbot(repaired_doc),
                ..overcurrent_40n.clone()
            });
            assert!(rechecked.overall_pass);
            assert_eq!(rechecked.cegis_outcome, CegisOutcome::AlreadyFeasible);
        }
        other => panic!("expected downward axle_torque VerifiedRepair, got {other:?}"),
    }

    // 4b. Same 3.0 N*m overcurrent failure at 60 N load: reducing to 2.4 N*m stalls Stage 6, so
    // Stage 8 must emit AnalyticalFallback (never AlreadyFeasible, never VerifiedRepair).
    let overcurrent_60n = DesignCheckInput {
        front_axle_load_n: 60.0,
        ..overcurrent_40n
    };
    let rep_overcurrent_60n = run_design_check_8_stage(&overcurrent_60n);
    assert!(!rep_overcurrent_60n.overall_pass);
    assert_eq!(rep_overcurrent_60n.stages[3].status, StageStatus::Fail);
    assert_eq!(rep_overcurrent_60n.stages[5].status, StageStatus::Pass);
    assert_eq!(rep_overcurrent_60n.stages[7].status, StageStatus::Fail);
    assert!(matches!(
        rep_overcurrent_60n.cegis_outcome,
        CegisOutcome::AnalyticalFallback { .. }
    ));
    assert!(rep_overcurrent_60n.next_actions.is_empty());

    // 5. Voltage-limit negative control: 4.0 V bus at 4 rad/s (bemf 0.6 V, R 0.4 Ohm -> 8.5 A
    // voltage-limited -> 2.55 N*m axle cap) must also block a 3.0 N*m repair even with 20 A limit.
    let rep_low_v = run_design_check_8_stage(&DesignCheckInput {
        motor: MotorEnvelope {
            max_phase_current: Current::new(20.0),
            max_bus_voltage: Voltage::new(4.0),
            ..motor_8a
        },
        ..base_60n_8a.clone()
    });
    assert!(!rep_low_v.overall_pass);
    assert_eq!(rep_low_v.stages[3].status, StageStatus::Pass);
    assert_eq!(rep_low_v.stages[5].status, StageStatus::Fail);
    assert!(matches!(
        rep_low_v.cegis_outcome,
        CegisOutcome::AnalyticalFallback { .. }
    ));
    assert!(rep_low_v.next_actions.is_empty());

    // 6. Stage 2 failure (missing chassis_mass) when Stage 6 climbs must never return
    // AlreadyFeasible or VerifiedRepair.
    let rep_no_mass = run_design_check_8_stage(&DesignCheckInput {
        fbot_source: "name = \"no-mass\"\nfamily = \"cart-2wd\"\nwheel_radius = 60 mm\naxle_torque = 2.4 N*m\n".to_owned(),
        front_axle_load_n: 50.0,
        ..base_60n_8a
    });
    assert!(!rep_no_mass.overall_pass);
    assert_eq!(rep_no_mass.stages[1].status, StageStatus::Fail);
    assert_eq!(rep_no_mass.stages[5].status, StageStatus::Pass);
    assert!(matches!(
        rep_no_mass.cegis_outcome,
        CegisOutcome::AnalyticalFallback { .. }
    ));
    assert!(rep_no_mass.next_actions.is_empty());
}

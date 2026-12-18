#![forbid(unsafe_code)]

//! Owned integration tests for `frob-analyze` 8-stage `design check`, bounded CEGIS repair,
//! `explain run` failure taxonomy, and `H_0 / H_1` TDA reachability (`RCB-07D`).

use std::time::Instant;

use frob_actuate::envelope::MotorEnvelope;
use frob_analyze::{
    CegisOutcome, DesignCheckInput, FailureClass, compute_rips_h0_h1, explain_run_telemetry,
    run_design_check_8_stage,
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
}

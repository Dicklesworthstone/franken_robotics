#![forbid(unsafe_code)]

//! Owned integration tests for `frob-dyn` O(n) Featherstone ABA, Discrete Noether work-energy
//! conservation (< 1e-9), and Astra §4.4 Threshold Cart climb trade-off (`RCB-07B`, `RCB-07`).

use frob_dyn::{
    PlanarLink, SerialRevoluteChain, aba_forward_dynamics, evaluate_threshold_cart_climb,
    integrate_chain_rk4_noether,
};

#[test]
fn featherstone_aba_matches_exact_analytical_single_and_double_pendulum_to_1e12() {
    let g = 9.80665;
    // 1. Single pendulum exact formula: (I + m*c^2) * qdd = tau - b*qd - m*g*c*cos(q)
    let link1 = PlanarLink {
        mass_kg: 2.3,
        inertia_com: 0.14,
        length_m: 0.7,
        com_x_m: 0.35,
        damping_nms: 0.12,
    };
    let chain1 = SerialRevoluteChain {
        links: vec![link1],
        gravity_mps2: g,
    };
    let q1 = 0.42;
    let qd1 = -1.15;
    let tau1 = 3.7;
    let qdd1 = aba_forward_dynamics(&chain1, &[q1], &[qd1], &[tau1]).expect("1-link ABA");
    let expected1 = (tau1 - link1.damping_nms * qd1 - link1.mass_kg * g * link1.com_x_m * q1.cos())
        / (link1.inertia_com + link1.mass_kg * link1.com_x_m * link1.com_x_m);
    assert!((qdd1[0] - expected1).abs() < 1e-12);

    // 2. Two-link double pendulum exact Euler-Lagrange oracle
    let l1 = PlanarLink {
        mass_kg: 1.5,
        inertia_com: 0.08,
        length_m: 0.6,
        com_x_m: 0.3,
        damping_nms: 0.0,
    };
    let l2 = PlanarLink {
        mass_kg: 1.1,
        inertia_com: 0.05,
        length_m: 0.5,
        com_x_m: 0.25,
        damping_nms: 0.0,
    };
    let chain2 = SerialRevoluteChain {
        links: vec![l1, l2],
        gravity_mps2: g,
    };
    let q = [0.35, -0.70];
    let qd = [0.85, -1.25];
    let tau = [2.1, -0.6];
    let qdd_aba = aba_forward_dynamics(&chain2, &q, &qd, &tau).expect("2-link ABA");

    // Exact 2x2 Lagrangian mass matrix M(q), Coriolis/centrifugal C(q,qd), gravity G(q)
    let c2 = q[1].cos();
    let s2 = q[1].sin();
    let m11 = l1.inertia_com
        + l1.mass_kg * l1.com_x_m * l1.com_x_m
        + l2.inertia_com
        + l2.mass_kg
            * (l1.length_m * l1.length_m
                + l2.com_x_m * l2.com_x_m
                + 2.0 * l1.length_m * l2.com_x_m * c2);
    let m12 =
        l2.inertia_com + l2.mass_kg * (l2.com_x_m * l2.com_x_m + l1.length_m * l2.com_x_m * c2);
    let m22 = l2.inertia_com + l2.mass_kg * l2.com_x_m * l2.com_x_m;
    let h = l2.mass_kg * l1.length_m * l2.com_x_m * s2;
    let cor1 = -h * (2.0 * qd[0] * qd[1] + qd[1] * qd[1]);
    let cor2 = h * qd[0] * qd[0];
    let grav1 = (l1.mass_kg * l1.com_x_m + l2.mass_kg * l1.length_m) * g * q[0].cos()
        + l2.mass_kg * l2.com_x_m * g * (q[0] + q[1]).cos();
    let grav2 = l2.mass_kg * l2.com_x_m * g * (q[0] + q[1]).cos();

    let rhs1 = tau[0] - cor1 - grav1;
    let rhs2 = tau[1] - cor2 - grav2;
    let det = m11 * m22 - m12 * m12;
    let qdd1_ref = (m22 * rhs1 - m12 * rhs2) / det;
    let qdd2_ref = (-m12 * rhs1 + m11 * rhs2) / det;

    assert!(
        (qdd_aba[0] - qdd1_ref).abs() < 1e-12,
        "qdd0 {} vs {}",
        qdd_aba[0],
        qdd1_ref
    );
    assert!(
        (qdd_aba[1] - qdd2_ref).abs() < 1e-12,
        "qdd1 {} vs {}",
        qdd_aba[1],
        qdd2_ref
    );
}

#[test]
fn discrete_noether_work_energy_closes_under_1e9_and_threshold_cart_either_design_can_lose() {
    let chain = SerialRevoluteChain {
        links: vec![
            PlanarLink {
                mass_kg: 1.4,
                inertia_com: 0.06,
                length_m: 0.5,
                com_x_m: 0.25,
                damping_nms: 0.15,
            },
            PlanarLink {
                mass_kg: 0.9,
                inertia_com: 0.04,
                length_m: 0.4,
                com_x_m: 0.2,
                damping_nms: 0.10,
            },
        ],
        gravity_mps2: 9.80665,
    };
    let mut q = [0.2, -0.4];
    let mut qd = [0.5, -0.3];
    let tau = [1.2, -0.4];
    for _ in 0..50 {
        let (qn, qdn, ledger) =
            integrate_chain_rk4_noether(&chain, &q, &qd, &tau, 0.001).expect("RK4 step");
        assert!(
            ledger.relative_residual < 1e-9,
            "Noether relative residual {:e} >= 1e-9",
            ledger.relative_residual
        );
        q = [qn[0], qn[1]];
        qd = [qdn[0], qdn[1]];
    }

    // Astra §4.4 Threshold Cart: 2.4 N*m front axle (2 * 1.2 N*m/shaft) at 12 mm lip
    let c60_hi_mu = evaluate_threshold_cart_climb(0.060, 0.012, 2.4, 50.0, 0.85);
    let c75_hi_mu = evaluate_threshold_cart_climb(0.075, 0.012, 2.4, 50.0, 0.85);
    assert!((c60_hi_mu.tread_push_n - 40.0).abs() < 1e-9);
    assert!((c60_hi_mu.lever_arm_m - 0.036).abs() < 1e-6);
    assert!((c60_hi_mu.push_over_load_ratio - 0.750).abs() < 1e-6);
    assert!((c75_hi_mu.tread_push_n - 32.0).abs() < 1e-9);
    assert!((c75_hi_mu.lever_arm_m - 0.040694).abs() < 1e-5);
    assert!((c75_hi_mu.push_over_load_ratio - 0.646).abs() < 1e-3);
    // High grip, 50 N load: 60mm climbs (37.5 <= 40 N), 75mm stalls on torque (32.3 > 32 N)
    assert!(c60_hi_mu.climbs && !c75_hi_mu.climbs);

    // Lower grip (mu=0.70), 45 N load: 60mm slips (0.750 > 0.70), 75mm climbs (0.646 <= 0.70, 29.1 <= 32 N)
    let c60_lo_mu = evaluate_threshold_cart_climb(0.060, 0.012, 2.4, 45.0, 0.70);
    let c75_lo_mu = evaluate_threshold_cart_climb(0.075, 0.012, 2.4, 45.0, 0.70);
    assert!(!c60_lo_mu.climbs && c75_lo_mu.climbs);
}

#[test]
fn threshold_cart_climb_rejects_impossible_lip_height_and_non_finite_inputs() {
    // Curb taller than or equal to wheel radius is physically unclimbable regardless of torque/mu.
    let tall_lip = evaluate_threshold_cart_climb(0.060, 0.060, 1e6, 10.0, 1e6);
    assert!(!tall_lip.climbs);
    assert!(!tall_lip.torque_sufficient);
    assert!(!tall_lip.grip_sufficient);
    assert!(tall_lip.push_over_load_ratio.is_infinite());

    let giant_curb = evaluate_threshold_cart_climb(0.060, 1.0, 1e6, 10.0, 1e6);
    assert!(!giant_curb.climbs);

    // NaN or negative physical parameters must never silently clamp to 0 and claim climbs = true.
    let nan_lip = evaluate_threshold_cart_climb(0.060, f64::NAN, 2.4, 50.0, 0.85);
    assert!(!nan_lip.climbs);
    let neg_lip = evaluate_threshold_cart_climb(0.060, -0.01, 2.4, 50.0, 0.85);
    assert!(!neg_lip.climbs);
    let zero_wheel = evaluate_threshold_cart_climb(0.0, 0.012, 2.4, 50.0, 0.85);
    assert!(!zero_wheel.climbs);
}

#[test]
fn aba_and_energy_reject_non_finite_state_or_params_and_tiny_lip_preserves_precision() {
    use frob_dyn::DynError;

    let valid_link = PlanarLink {
        mass_kg: 1.5,
        inertia_com: 0.08,
        length_m: 0.6,
        com_x_m: 0.3,
        damping_nms: 0.1,
    };
    let chain = SerialRevoluteChain {
        links: vec![valid_link],
        gravity_mps2: 9.80665,
    };

    // Non-finite state or torque must fail closed on 1-link chains instead of returning Ok([NaN]).
    assert!(matches!(
        aba_forward_dynamics(&chain, &[f64::NAN], &[0.0], &[0.0]),
        Err(DynError::InvalidLinkParam { link_idx: 0, .. })
    ));
    assert!(matches!(
        aba_forward_dynamics(&chain, &[0.0], &[f64::INFINITY], &[0.0]),
        Err(DynError::InvalidLinkParam { link_idx: 0, .. })
    ));
    assert!(matches!(
        aba_forward_dynamics(&chain, &[0.0], &[0.0], &[f64::NAN]),
        Err(DynError::InvalidLinkParam { link_idx: 0, .. })
    ));
    assert!(matches!(
        chain.mechanical_energy(&[0.0], &[f64::NAN]),
        Err(DynError::InvalidLinkParam { link_idx: 0, .. })
    ));

    // Non-finite gravity or com_x_m must be caught by validate().
    let bad_grav = SerialRevoluteChain {
        links: vec![valid_link],
        gravity_mps2: f64::NAN,
    };
    assert!(matches!(
        aba_forward_dynamics(&bad_grav, &[0.0], &[0.0], &[0.0]),
        Err(DynError::InvalidLinkParam { .. })
    ));
    let mut bad_com = valid_link;
    bad_com.com_x_m = f64::INFINITY;
    let bad_com_chain = SerialRevoluteChain {
        links: vec![bad_com],
        gravity_mps2: 9.80665,
    };
    assert!(matches!(
        aba_forward_dynamics(&bad_com_chain, &[0.0], &[0.0], &[0.0]),
        Err(DynError::InvalidLinkParam { .. })
    ));

    // Over-length slice must report observed > expected, not expected.
    assert_eq!(
        aba_forward_dynamics(&chain, &[0.0], &[0.0], &[0.0, 1.0]),
        Err(DynError::DimensionMismatch {
            expected: 1,
            observed: 2,
        })
    );

    // Tiny lip height h = 1e-12 m on r = 0.2 m must retain full precision via sqrt(h*(2r - h)).
    let tiny = evaluate_threshold_cart_climb(0.2, 1e-12, 2.0, 50.0, 0.8);
    let expected_arm = (1e-12_f64 * (0.4 - 1e-12)).sqrt();
    assert!(
        (tiny.lever_arm_m - expected_arm).abs() / expected_arm < 1e-12,
        "lever_arm_m = {:e}, expected = {:e}",
        tiny.lever_arm_m,
        expected_arm
    );

    // Overflowing mechanical energy must return Err instead of Ok((inf, ...)).
    assert!(matches!(
        chain.mechanical_energy(&[0.0], &[1e200]),
        Err(DynError::InvalidLinkParam { .. })
    ));

    // Huge finite energy inputs whose scale sum overflows f64 must NOT mask a large
    // residual as 0.0 relative_residual.
    let huge_ledger = frob_dyn::audit_energy_step(1e308, 0.0, 1e308, 0.0, 1e307, 0.0, 0.0);
    assert!(
        huge_ledger.relative_residual.is_finite() && huge_ledger.relative_residual > 0.04,
        "expected non-zero relative residual, got {:e}",
        huge_ledger.relative_residual
    );

    // Micro-scale wheel (r = 1e-200, h = 5e-201 => u = 0.5) must NOT underflow h*(2r-h) to 0.0
    // and claim climbs = true with zero torque and zero friction; exact ratio is sqrt(3).
    let micro = evaluate_threshold_cart_climb(1e-200, 5e-201, 0.0, 50.0, 0.0);
    assert!(
        !micro.climbs && !micro.torque_sufficient && !micro.grip_sufficient,
        "zero torque/friction micro wheel must not climb: {micro:?}"
    );
    let sqrt3 = 3.0_f64.sqrt();
    assert!(
        (micro.push_over_load_ratio - sqrt3).abs() < 1e-12,
        "micro push_over_load_ratio = {:e}, expected sqrt(3) = {:e}",
        micro.push_over_load_ratio,
        sqrt3
    );
}

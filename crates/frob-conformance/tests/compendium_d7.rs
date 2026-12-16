#![deny(unsafe_code)]

//! Appendix D.7 law tests, known answers, and negative controls (`N12-47`).
//!
//! Covers all 7 rows of `registries/compendium/d7.toml`: all 20 named unit tests from
//! `N12-47`'s test plan plus 2 dedicated `d7_nc_*` negative controls (with Rows 1, 3, 5, 6, 7
//! negative controls exercised by their named tests). Every test emits a `frob.testevidence/1`
//! record when `FROB_TEST_EVIDENCE_DIR` is set so `scripts/e2e/compendium_laws.sh` logs one
//! `assert` line per row and per negative control.

use std::f64::consts::{FRAC_PI_2, PI};

use frob_conformance::compendium::d7::{
    EnergyBudgetInputs, EpisodeOutcome, IntervalQ, Robustness, RobustnessSign, StreamingMinDeque,
    additive_matrix_error, always_future_bruteforce, always_future_streaming_deque,
    always_future_wrong_truncated, atom_robustness, attitude_error_f64, attitude_error_q,
    attitude_geodesic_angle_f64, cayley_so3, conjugate_xi_step, dot_q, energy_budget_evaluate,
    energy_budget_max_cutoff_s, energy_budget_without_gravity, energy_gravity_j,
    eventually_future_bruteforce, historically_past_bruteforce, left_invariant_error, mat3_mul_f64,
    residual_risk_evaluate, residual_risk_wrong_self_labeled_delta1, right_invariant_error,
    rob_and, rob_not, rob_or, rodrigues_f64, rot_z_180, rot_z_neg_90, rot_z_pos_90,
    shield_positive_breakpoints, shield_quantifier_exists_u_forall_w, shield_u_of_lambda,
    shield_wrong_project_then_clip, shield_wrong_quantifier_forall_w_exists_u,
    single_row_shield_exact, skew_vee_of_error, so3_attitude_and_estimate_step,
    so3_invariant_error_step, so3_trace, tube_inclusion_holds_1d,
    tube_inclusion_wrong_erosion_sign_1d, vec3_norm_f64, verify_shield_kkt,
};
use frob_conformance::compendium::rat::{
    Rat, mat3_eye, mat3_mul, mat3_transpose, r, ri, vec3, vec3_scale,
};
use frob_core::testkit::evidence::{
    EvidenceKind, EvidenceRecord, EvidenceStatus, emit_if_configured,
};

#[allow(clippy::too_many_arguments)]
fn emit_law(
    test_name: &str,
    row_name: &str,
    oracle: &str,
    passed: bool,
    observed: String,
    expected: String,
    tolerance: Option<&str>,
    unit: Option<&str>,
) {
    let mut rec = EvidenceRecord::new(
        EvidenceKind::Law,
        format!("D.7:{row_name}"),
        if passed {
            EvidenceStatus::Pass
        } else {
            EvidenceStatus::Fail
        },
    );
    rec.crate_name = "frob-conformance".to_owned();
    rec.test_name = test_name.to_owned();
    rec.site = Some(oracle.to_owned());
    rec.observed = Some(observed);
    rec.expected = Some(expected);
    rec.tolerance = tolerance.map(str::to_owned);
    rec.unit = unit.map(str::to_owned);
    rec.determinism = Some("D0".to_owned());
    emit_if_configured(&rec);
}

#[allow(clippy::too_many_arguments)]
fn emit_nc(
    test_name: &str,
    row_name: &str,
    oracle: &str,
    caught: bool,
    observed: String,
    expected: String,
    tolerance: Option<&str>,
    unit: Option<&str>,
) {
    let mut rec = EvidenceRecord::new(
        EvidenceKind::Nc,
        format!("D.7:{row_name}"),
        if caught {
            EvidenceStatus::Caught
        } else {
            EvidenceStatus::Missed
        },
    );
    rec.crate_name = "frob-conformance".to_owned();
    rec.test_name = test_name.to_owned();
    rec.site = Some(oracle.to_owned());
    rec.observed = Some(observed);
    rec.expected = Some(expected);
    rec.tolerance = tolerance.map(str::to_owned);
    rec.unit = unit.map(str::to_owned);
    rec.determinism = Some("D0".to_owned());
    emit_if_configured(&rec);
}

// ============================================================================
// Row 1: Invariant error on SO(3)
// ============================================================================

#[test]
fn d7_invariant_error_state_independent_on_so3() {
    let h = r(1, 5);
    let eta0 = cayley_so3(&vec3(r(1, 3), r(-1, 4), r(2, 5)));

    // Two distinct initial true attitudes X_A != X_B, each paired with X_hat = X * eta0^T
    // so both start with identical left-invariant error eta0 = X_hat^T * X.
    let mut xa = mat3_eye();
    let mut xa_hat = mat3_mul(&xa, &mat3_transpose(&eta0));
    let mut xb = cayley_so3(&vec3(r(-2, 3), r(4, 5), r(1, 2)));
    let mut xb_hat = mat3_mul(&xb, &mat3_transpose(&eta0));
    assert_ne!(xa, xb);
    assert_eq!(left_invariant_error(&xa_hat, &xa), eta0);
    assert_eq!(left_invariant_error(&xb_hat, &xb), eta0);

    let rates = [
        (
            vec3(ri(1), r(-1, 2), r(1, 3)),
            vec3(r(1, 10), r(-1, 20), r(1, 15)),
        ),
        (
            vec3(r(-2, 3), r(3, 4), ri(0)),
            vec3(r(-1, 8), r(1, 12), r(1, 9)),
        ),
        (
            vec3(r(1, 4), r(1, 5), r(-3, 2)),
            vec3(ri(0), r(1, 7), r(-1, 11)),
        ),
        (
            vec3(r(-1, 2), r(-2, 5), r(4, 3)),
            vec3(r(1, 6), r(-1, 9), r(1, 5)),
        ),
    ];

    let mut eta_rec = eta0.clone();
    for (omega, delta) in &rates {
        let omega_meas = vec3(
            &omega[0] + &delta[0],
            &omega[1] + &delta[1],
            &omega[2] + &delta[2],
        );
        (xa, xa_hat) = so3_attitude_and_estimate_step(&xa, &xa_hat, &h, omega, &omega_meas);
        (xb, xb_hat) = so3_attitude_and_estimate_step(&xb, &xb_hat, &h, omega, &omega_meas);
        eta_rec = so3_invariant_error_step(&eta_rec, &h, omega, &omega_meas);

        let eta_a = left_invariant_error(&xa_hat, &xa);
        let eta_b = left_invariant_error(&xb_hat, &xb);
        assert_eq!(
            eta_a, eta_rec,
            "run A invariant error must equal autonomous recursion"
        );
        assert_eq!(
            eta_b, eta_rec,
            "run B invariant error must equal autonomous recursion"
        );
        assert_eq!(
            eta_a, eta_b,
            "invariant error trajectory must be state-independent"
        );
    }

    emit_law(
        "d7_invariant_error_state_independent_on_so3",
        "Invariant error",
        "frob_conformance::compendium::d7::so3_invariant_error_step",
        true,
        "4 exact Cayley steps from 2 distinct attitudes agree bit-for-bit with autonomous eta recursion".into(),
        "eta_A == eta_B == cay(h*omega_tilde)^-1 * eta * cay(h*omega)".into(),
        None,
        None,
    );
}

#[test]
fn d7_invariant_error_conjugated_log_linear() {
    // KA (delta = 0, constant omega, C = cay(h*omega)):
    // X * X_hat^-1 is constant; eta_k = C^-k * eta_0 * C^k has constant trace/angle and
    // xi_k = vee(eta_k - eta_k^T) obeys exact linear recursion xi_{k+1} = C^-1 * xi_k;
    // eta itself is constant only when its axis is parallel to omega.
    let h = r(1, 2);
    let omega = vec3(ri(0), ri(0), ri(1));
    let c = cayley_so3(&vec3_scale(&h, &omega));

    // Non-parallel error axis (around x): eta rotates, trace constant, xi_{k+1} = C^-1 xi_k.
    let eta0 = cayley_so3(&vec3(r(1, 2), ri(0), ri(0)));
    let mut x = cayley_so3(&vec3(r(1, 3), r(-1, 2), r(1, 4)));
    let mut x_hat = mat3_mul(&x, &mat3_transpose(&eta0));
    let right_err_0 = right_invariant_error(&x, &x_hat);
    let trace_0 = so3_trace(&eta0);
    let mut xi_lin = skew_vee_of_error(&eta0);

    for step in 1..=5 {
        (x, x_hat) = so3_attitude_and_estimate_step(&x, &x_hat, &h, &omega, &omega);
        let eta_k = left_invariant_error(&x_hat, &x);
        assert_eq!(
            right_invariant_error(&x, &x_hat),
            right_err_0,
            "X * X_hat^-1 must be constant at step {step}"
        );
        assert_eq!(
            so3_trace(&eta_k),
            trace_0,
            "error angle (trace) must be constant"
        );
        xi_lin = conjugate_xi_step(&c, &xi_lin);
        assert_eq!(
            skew_vee_of_error(&eta_k),
            xi_lin,
            "vee(eta - eta^T) must obey exact linear recursion xi_{{k+1}} = C^-1 xi_k"
        );
        if step == 1 {
            assert_ne!(
                eta_k, eta0,
                "non-parallel error axis rotates under C^-1 eta C"
            );
        }
    }

    // Parallel error axis (around z, parallel to omega): eta_k == eta0 is constant.
    let eta_par = cayley_so3(&vec3(ri(0), ri(0), r(2, 3)));
    let eta_par_next = so3_invariant_error_step(&eta_par, &h, &omega, &omega);
    assert_eq!(
        eta_par_next, eta_par,
        "parallel error axis must stay constant"
    );

    emit_law(
        "d7_invariant_error_conjugated_log_linear",
        "Invariant error",
        "frob_conformance::compendium::d7::so3_invariant_error_step",
        true,
        "right error constant, trace constant, xi_{k+1}=C^-1 xi_k exact; parallel axis fixed"
            .into(),
        "X*X_hat^-1 constant; vee(eta-eta^T) linear under C^-1; parallel eta fixed".into(),
        None,
        None,
    );
}

#[test]
fn d7_additive_error_state_dependent() {
    // NC pairs from Appendix D.7:
    // Pair 1: (X, X_hat) = (I, R_z(pi/2))
    // Pair 2: (X, X_hat) = (R_z(-pi/2), R_z(pi))
    // Both have the EXACT same additive error e = [[1, 1, 0], [-1, 1, 0], [0, 0, 0]].
    let x1 = mat3_eye();
    let x1_hat = rot_z_pos_90();
    let x2 = rot_z_neg_90();
    let x2_hat = rot_z_180();

    let expected_e = [
        [ri(1), ri(1), ri(0)],
        [ri(-1), ri(1), ri(0)],
        [ri(0), ri(0), ri(0)],
    ];
    let e1_0 = additive_matrix_error(&x1, &x1_hat);
    let e2_0 = additive_matrix_error(&x2, &x2_hat);
    assert_eq!(e1_0, expected_e);
    assert_eq!(e2_0, expected_e);

    let h = r(1, 2);
    let omega = vec3(ri(1), ri(0), ri(0)); // along x

    // With delta = 0, both obey e_{k+1} = e_k * C (equal next additive error).
    let (x1_nod, x1h_nod) = so3_attitude_and_estimate_step(&x1, &x1_hat, &h, &omega, &omega);
    let (x2_nod, x2h_nod) = so3_attitude_and_estimate_step(&x2, &x2_hat, &h, &omega, &omega);
    assert_eq!(
        additive_matrix_error(&x1_nod, &x1h_nod),
        additive_matrix_error(&x2_nod, &x2h_nod),
        "with delta = 0 both pairs share e_k * C"
    );

    // With delta != 0 along x, e_{k+1} depends on X_hat_k so the two pairs diverge!
    let omega_meas = vec3(r(6, 5), ri(0), ri(0)); // delta = (1/5, 0, 0)
    let (x1_n, x1h_n) = so3_attitude_and_estimate_step(&x1, &x1_hat, &h, &omega, &omega_meas);
    let (x2_n, x2h_n) = so3_attitude_and_estimate_step(&x2, &x2_hat, &h, &omega, &omega_meas);
    let e1_1 = additive_matrix_error(&x1_n, &x1h_n);
    let e2_1 = additive_matrix_error(&x2_n, &x2h_n);
    assert_ne!(
        e1_1, e2_1,
        "additive error with delta != 0 must be state-dependent and diverge between equal-e pairs"
    );

    emit_nc(
        "d7_additive_error_state_dependent",
        "Invariant error",
        "frob_conformance::compendium::d7::so3_invariant_error_step",
        true,
        "equal e0=[[1,1,0],[-1,1,0],[0,0,0]] diverges on next step when delta=(1/5,0,0)".into(),
        "additive error e depends on estimate X_hat when rate error delta != 0".into(),
        None,
        None,
    );
}

// ============================================================================
// Row 2: Attitude error
// ============================================================================

#[test]
fn d7_attitude_error_sin_theta() {
    // At R = R_d, e_R == 0 (exact in Rat and f64).
    let r_d_q = cayley_so3(&vec3(r(1, 3), r(-1, 5), r(2, 7)));
    assert_eq!(attitude_error_q(&r_d_q, &r_d_q), vec3(ri(0), ri(0), ri(0)));

    // Exact rational KA at theta = pi/2 about z: ||e_R|| == 1.
    let e_90 = attitude_error_q(&mat3_eye(), &rot_z_pos_90());
    assert_eq!(e_90, vec3(ri(0), ri(0), ri(1)));

    // General law: for R = R_d * exp(theta * n_hat), e_R = sin(theta) * n.
    let r_d = rodrigues_f64([0.0, 0.0, 1.0], 0.37);
    let axis = [
        1.0 / 3.0_f64.sqrt(),
        -1.0 / 3.0_f64.sqrt(),
        1.0 / 3.0_f64.sqrt(),
    ];
    for theta in [0.0, 0.25, 1.0, FRAC_PI_2, 2.3] {
        let r_rel = rodrigues_f64(axis, theta);
        let r_cur = mat3_mul_f64(&r_d, &r_rel);
        let e = attitude_error_f64(&r_d, &r_cur);
        for i in 0..3 {
            let expected = theta.sin() * axis[i];
            assert!(
                (e[i] - expected).abs() < 1e-12,
                "component {i} at theta={theta}: got {}, expected {expected}",
                e[i]
            );
        }
        assert!((vec3_norm_f64(e) - theta.sin().abs()).abs() < 1e-12);
    }

    emit_law(
        "d7_attitude_error_sin_theta",
        "Attitude error",
        "frob_conformance::compendium::d7::attitude_error_f64",
        true,
        "e_R(R_d, R_d)=0, ||e_R(pi/2)||=1 exact, e_R = sin(theta)*n within 1e-12 rad".into(),
        "e_R = sin(theta)*n, ||e_R(pi/2)|| = 1".into(),
        Some("1e-12 rad"),
        Some("rad"),
    );
}

#[test]
fn d7_attitude_error_zero_at_pi() {
    // Exact rational KA: theta = pi about z gives e_R == 0 (excluded case!).
    let e_pi_q = attitude_error_q(&mat3_eye(), &rot_z_180());
    assert_eq!(e_pi_q, vec3(ri(0), ri(0), ri(0)));

    // Float check across an arbitrary unit axis at theta = pi.
    let r_d = rodrigues_f64([0.6, 0.8, 0.0], 0.5);
    let r_flip = mat3_mul_f64(&r_d, &rodrigues_f64([0.0, 0.6, 0.8], PI));
    let e_pi = attitude_error_f64(&r_d, &r_flip);
    assert!(vec3_norm_f64(e_pi) < 1e-12, "e_R must vanish at theta = pi");
    assert!((attitude_geodesic_angle_f64(&r_d, &r_flip) - PI).abs() < 1e-12);

    emit_law(
        "d7_attitude_error_zero_at_pi",
        "Attitude error",
        "frob_conformance::compendium::d7::attitude_error_f64",
        true,
        "e_R(pi) = [0,0,0] while geodesic angle = pi".into(),
        "e_R = 0 at theta = pi (excluded case)".into(),
        Some("1e-12 rad"),
        Some("rad"),
    );
}

#[test]
fn d7_nc_attitude_error_near_pi() {
    let r_d = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let r_close = rodrigues_f64([0.0, 0.0, 1.0], 0.10);
    let r_near_pi = rodrigues_f64([0.0, 0.0, 1.0], PI - 0.05);

    let norm_close = vec3_norm_f64(attitude_error_f64(&r_d, &r_close));
    let norm_near_pi = vec3_norm_f64(attitude_error_f64(&r_d, &r_near_pi));
    let geo_close = attitude_geodesic_angle_f64(&r_d, &r_close);
    let geo_near_pi = attitude_geodesic_angle_f64(&r_d, &r_near_pi);

    // Using ||e_R|| alone makes the nearly inverted attitude look closer than 0.10 rad!
    assert!(norm_near_pi < norm_close);
    assert!(geo_near_pi > 30.0 * geo_close);

    emit_nc(
        "d7_nc_attitude_error_near_pi",
        "Attitude error",
        "frob_conformance::compendium::d7::attitude_error_f64",
        true,
        format!(
            "||e_R(pi-0.05)||={norm_near_pi:.5} < ||e_R(0.10)||={norm_close:.5} despite geo={geo_near_pi:.3} rad"
        ),
        "using ||e_R|| near theta=pi as closeness falsely ranks inverted attitude as closer".into(),
        Some("1e-12 rad"),
        Some("rad"),
    );
}

// ============================================================================
// Row 3: Requirement robustness
// ============================================================================

#[test]
fn d7_robustness_sound_vs_boolean() {
    // Deterministic seeded traces comparing quantitative robustness sign vs Boolean semantics.
    let mut state: u64 = 0xD7_500D_2026_1130;
    let mut next_i64 = || -> i64 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % 11) as i64 - 5 // values in [-5, +5]
    };

    let scale = ri(2);
    let mut checked_nonboundary = 0usize;
    let mut saw_zero_boundary = false;

    for _trial in 0..40 {
        let a: Vec<Rat> = (0..25)
            .map(|_| atom_robustness(&ri(next_i64()), &scale))
            .collect();
        let b: Vec<Rat> = (0..25)
            .map(|_| atom_robustness(&ri(next_i64()), &scale))
            .collect();

        // Pointwise connectives: and, or, not.
        for t in 0..25 {
            let ra = Robustness::Known(a[t].clone());
            let rb = Robustness::Known(b[t].clone());
            let r_and = rob_and(&ra, &rb);
            let r_or = rob_or(&ra, &rb);
            let r_not = rob_not(&ra);

            if a[t].is_zero() || b[t].is_zero() {
                saw_zero_boundary = true;
            }
            match r_and.sign() {
                RobustnessSign::Satisfied => {
                    assert!(a[t].is_pos() && b[t].is_pos());
                    checked_nonboundary += 1;
                }
                RobustnessSign::Violated => {
                    assert!(a[t].is_neg() || b[t].is_neg());
                    checked_nonboundary += 1;
                }
                RobustnessSign::BoundaryInconclusive => {}
                RobustnessSign::Undetermined => panic!("covered trace must be Known"),
            }
            match r_or.sign() {
                RobustnessSign::Satisfied => assert!(a[t].is_pos() || b[t].is_pos()),
                RobustnessSign::Violated => assert!(a[t].is_neg() && b[t].is_neg()),
                RobustnessSign::BoundaryInconclusive => {}
                RobustnessSign::Undetermined => panic!("covered trace must be Known"),
            }
            match r_not.sign() {
                RobustnessSign::Satisfied => assert!(a[t].is_neg()),
                RobustnessSign::Violated => assert!(a[t].is_pos()),
                RobustnessSign::BoundaryInconclusive => assert!(a[t].is_zero()),
                RobustnessSign::Undetermined => panic!("covered trace must be Known"),
            }
        }

        // Temporal operators G_[0, 4] and F_[0, 4] soundness against Boolean quantifier.
        let w = 4usize;
        for t in 0..=(25 - 1 - w) {
            let g_rob = always_future_bruteforce(&a, t, w);
            match g_rob.sign() {
                RobustnessSign::Satisfied => assert!(a[t..=t + w].iter().all(Rat::is_pos)),
                RobustnessSign::Violated => assert!(a[t..=t + w].iter().any(Rat::is_neg)),
                RobustnessSign::BoundaryInconclusive => {
                    assert!(a[t..=t + w].iter().any(Rat::is_zero));
                }
                RobustnessSign::Undetermined => panic!("covered window"),
            }
            let f_rob = eventually_future_bruteforce(&a, t, w);
            match f_rob.sign() {
                RobustnessSign::Satisfied => assert!(a[t..=t + w].iter().any(Rat::is_pos)),
                RobustnessSign::Violated => assert!(a[t..=t + w].iter().all(Rat::is_neg)),
                RobustnessSign::BoundaryInconclusive => {
                    assert!(a[t..=t + w].iter().any(Rat::is_zero));
                }
                RobustnessSign::Undetermined => panic!("covered window"),
            }
        }
    }
    assert!(checked_nonboundary > 500);
    assert!(
        saw_zero_boundary,
        "boundary rho == 0 case must be exercised"
    );

    emit_law(
        "d7_robustness_sound_vs_boolean",
        "Requirement robustness",
        "frob_conformance::compendium::d7::always_future_bruteforce",
        true,
        format!(
            "40 random traces ({checked_nonboundary} strict checks + boundary rho=0) sound vs Boolean"
        ),
        "rho>0 => Sat, rho<0 => Viol, rho==0 => BoundaryInconclusive".into(),
        None,
        None,
    );
}

#[test]
fn d7_streaming_deque_equals_bruteforce() {
    let mut state: u64 = 0x00DE_00E0_0120_26D7;
    let mut next_rat = || -> Rat {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        r((state % 41) as i64 - 20, 4)
    };

    for w in [0usize, 1, 5, 12, 25] {
        let trace: Vec<Rat> = (0..80).map(|_| next_rat()).collect();
        let (streamed, max_len) = always_future_streaming_deque(&trace, w);
        assert!(
            max_len <= w + 1,
            "deque size {max_len} must stay bounded by window length {}",
            w + 1
        );
        for (t, s_val) in streamed.iter().enumerate() {
            let bf = always_future_bruteforce(&trace, t, w);
            assert_eq!(
                *s_val, bf,
                "streaming deque diverged from brute force at w={w}, t={t}"
            );
        }
        // Also check direct StreamingMinDeque against H_[0, w].
        let mut dq = StreamingMinDeque::new(w);
        assert_eq!(dq.capacity_bound(), w + 1);
        for (t, v) in trace.iter().enumerate() {
            let got = dq.push(v.clone());
            let expected = historically_past_bruteforce(&trace, t, w);
            assert_eq!(got, expected);
            assert!(dq.current_len() <= w + 1);
        }
    }

    emit_law(
        "d7_streaming_deque_equals_bruteforce",
        "Requirement robustness",
        "frob_conformance::compendium::d7::always_future_bruteforce",
        true,
        "streaming monotonic deque == brute-force across w in {0,1,5,12,25}, size <= w+1".into(),
        "streaming deque equals brute-force minimum and respects window bound".into(),
        None,
        None,
    );
}

#[test]
fn d7_unit_normalization_binding_atom() {
    // KA (units): clearance = 0.02 m = 20 mm; thermal margin = 15 K.
    // Raw unnormalized minimum flips binding atom when m -> mm!
    let clear_m = r(2, 100);
    let clear_mm = ri(20);
    let temp_k = ri(15);
    assert!(clear_m < temp_k, "in (m, K) raw minimum is clearance 0.02");
    assert!(
        temp_k < clear_mm,
        "in (mm, K) raw minimum flips to temperature 15"
    );

    // With declared scales s_clear = 0.10 m = 100 mm and s_temp = 10 K:
    let rho_clear_m = atom_robustness(&clear_m, &r(10, 100));
    let rho_clear_mm = atom_robustness(&clear_mm, &ri(100));
    let rho_temp = atom_robustness(&temp_k, &ri(10));

    assert_eq!(rho_clear_m, r(1, 5)); // 0.2
    assert_eq!(rho_clear_mm, r(1, 5)); // 0.2
    assert_eq!(rho_temp, r(3, 2)); // 1.5
    assert_eq!(
        rob_and(
            &Robustness::Known(rho_clear_m.clone()),
            &Robustness::Known(rho_temp.clone())
        ),
        Robustness::Known(r(1, 5))
    );
    assert_eq!(
        rob_and(
            &Robustness::Known(rho_clear_mm),
            &Robustness::Known(rho_temp)
        ),
        Robustness::Known(r(1, 5))
    );
    assert_eq!(rho_clear_m, r(1, 5));

    emit_law(
        "d7_unit_normalization_binding_atom",
        "Requirement robustness",
        "frob_conformance::compendium::d7::always_future_bruteforce",
        true,
        "normalized (0.2, 1.5) identical in (m,K) and (mm,K); clearance binds in both".into(),
        "normalized values 0.2 and 1.5; clearance binds in every unit system".into(),
        None,
        None,
    );
}

#[test]
fn d7_bounded_future_equals_past_at_horizon() {
    let signal = vec![r(3, 2), r(1, 4), r(-1, 5), r(7, 3), r(2, 5), r(9, 4)];
    for w in 0..signal.len() {
        let g0 = always_future_bruteforce(&signal, 0, w);
        let ht = historically_past_bruteforce(&signal, w, w);
        assert_eq!(g0, ht, "G_[0, {w}] at t=0 must equal H_[0, {w}] at t={w}");
    }
    // Uncovered horizon: both return Undetermined identically.
    assert_eq!(
        always_future_bruteforce(&signal, 0, signal.len()),
        Robustness::Undetermined
    );
    assert_eq!(
        historically_past_bruteforce(&signal, signal.len(), signal.len()),
        Robustness::Undetermined
    );

    emit_law(
        "d7_bounded_future_equals_past_at_horizon",
        "Requirement robustness",
        "frob_conformance::compendium::d7::always_future_bruteforce",
        true,
        "G_[0,T] at 0 == H_[0,T] at T across all covered and uncovered horizons".into(),
        "G_[0,T] phi at time 0 equals H_[0,T] phi at time T".into(),
        None,
        None,
    );
}

#[test]
fn d7_truncated_window_undetermined() {
    // Episode ending at 30 s (ticks 0..=30, 31 samples at 1 Hz) under G_[0, 45 s] (window_ticks = 45).
    let episode_30s: Vec<Rat> = (0..=30).map(|_| r(1, 2)).collect();
    let true_verdict = always_future_bruteforce(&episode_30s, 0, 45);
    assert_eq!(
        true_verdict,
        Robustness::Undetermined,
        "30 s episode under G_[0, 45 s] must return Undetermined"
    );

    let (streamed, _) = always_future_streaming_deque(&episode_30s, 45);
    assert!(streamed.iter().all(|r| *r == Robustness::Undetermined));

    // Negative control: buggy truncated minimum returns Known(+1/2) instead of Undetermined!
    let wrong_truncated = always_future_wrong_truncated(&episode_30s, 0, 45);
    assert_eq!(wrong_truncated, Robustness::Known(r(1, 2)));
    assert_ne!(wrong_truncated, true_verdict);

    emit_nc(
        "d7_truncated_window_undetermined",
        "Requirement robustness",
        "frob_conformance::compendium::d7::always_future_bruteforce",
        true,
        "G_[0,45s] on 30s episode: true=Undetermined vs truncated=Known(1/2)".into(),
        "uncovered window returns Undetermined, not truncated minimum".into(),
        None,
        None,
    );
}

// ============================================================================
// Row 4: Energy budget
// ============================================================================

#[test]
fn d7_energy_budget_tray_cart() {
    // KA: 8 kg at 0.4 m/s -> 0.64 J; 20 W over 25 ms -> 0.50 J;
    // gravity on 8% slope over 40 mm stroke -> 8 * 9.81 * 0.040 * 0.08 = 0.251136 J (~0.25 J);
    // spring -> 0.10 J; absorber 50 N over 40 mm = 2.00 J.
    let e_grav_exact = energy_gravity_j(&ri(8), &r(981, 100), &(&r(40, 1000) * &r(8, 100)));
    assert_eq!(e_grav_exact, r(251_136, 1_000_000)); // 0.251136 J

    let w_abs = &ri(50) * &r(40, 1000); // 2.00 J
    assert_eq!(w_abs, ri(2));

    let inp_exact = EnergyBudgetInputs {
        m_cap_kg: ri(8),
        v_mps: r(4, 10),
        p_elec_w: ri(20),
        t_cutoff_s: r(25, 1000),
        e_stored_j: r(10, 100),
        e_gravity_j: e_grav_exact.clone(),
        e_other_j: Rat::zero(),
        e_reserve_j: Rat::zero(),
        w_abs_min_j: w_abs.clone(),
    };
    let res_exact = energy_budget_evaluate(&inp_exact);
    assert_eq!(res_exact.e_kinetic_j, r(64, 100));
    assert_eq!(res_exact.e_elec_j, r(50, 100));
    assert_eq!(res_exact.total_energy_j, r(1_491_136, 1_000_000));
    assert!(res_exact.admissible);

    // With rounded E_gravity = 0.25 J (as printed in the worked card), total is exact 1.49 J.
    let mut inp_card = inp_exact;
    inp_card.e_gravity_j = r(25, 100);
    let res_card = energy_budget_evaluate(&inp_card);
    assert_eq!(res_card.total_energy_j, r(149, 100));
    assert_eq!(res_card.margin_j, r(51, 100));
    assert!(res_card.admissible);

    emit_law(
        "d7_energy_budget_tray_cart",
        "Energy budget",
        "frob_conformance::compendium::d7::energy_budget_evaluate",
        true,
        "E_kin=0.64 J, E_elec=0.50 J, E_grav=0.251136 J (~0.25 J), E_spring=0.10 J -> 1.491136 J <= 2.00 J".into(),
        "total ~1.49 J <= 2.00 J admissible".into(),
        None,
        Some("J"),
    );
}

#[test]
fn d7_energy_budget_cutoff_limits() {
    // Printed worked-card rounded gravity (0.25 J):
    // without reserve -> (2.00 - 0.64 - 0.25 - 0.10)/20 = 50.5 ms;
    // with 0.10 J reserve -> 45.5 ms.
    let mut inp = EnergyBudgetInputs {
        m_cap_kg: ri(8),
        v_mps: r(4, 10),
        p_elec_w: ri(20),
        t_cutoff_s: Rat::zero(),
        e_stored_j: r(10, 100),
        e_gravity_j: r(25, 100),
        e_other_j: Rat::zero(),
        e_reserve_j: Rat::zero(),
        w_abs_min_j: ri(2),
    };
    let t_no_res = energy_budget_max_cutoff_s(&inp).expect("positive power");
    assert_eq!(t_no_res, r(505, 10_000)); // 50.5 ms

    inp.e_reserve_j = r(10, 100);
    let t_with_res = energy_budget_max_cutoff_s(&inp).expect("positive power");
    assert_eq!(t_with_res, r(455, 10_000)); // 45.5 ms

    // Exact unrounded gravity (0.251136 J): 50.4432 ms and 45.4432 ms.
    let e_grav_exact = energy_gravity_j(&ri(8), &r(981, 100), &(&r(40, 1000) * &r(8, 100)));
    inp.e_gravity_j = e_grav_exact;
    inp.e_reserve_j = Rat::zero();
    assert_eq!(
        energy_budget_max_cutoff_s(&inp).unwrap(),
        r(504_432, 10_000_000)
    );
    inp.e_reserve_j = r(10, 100);
    assert_eq!(
        energy_budget_max_cutoff_s(&inp).unwrap(),
        r(454_432, 10_000_000)
    );

    emit_law(
        "d7_energy_budget_cutoff_limits",
        "Energy budget",
        "frob_conformance::compendium::d7::energy_budget_evaluate",
        true,
        "max cutoff: 50.5 ms (no reserve) / 45.5 ms (0.10 J reserve); exact gravity: 50.4432 / 45.4432 ms".into(),
        "50.5 ms without reserve, 45.5 ms with 0.10 J reserve".into(),
        None,
        Some("s"),
    );
}

#[test]
fn d7_energy_sill_exclusion() {
    // Exclusion KA: 8 kg over a 12 mm sill needs 8 * 9.81 * 0.012 = 0.94176 J against 0.90 J.
    let e_sill = energy_gravity_j(&ri(8), &r(981, 100), &r(12, 1000));
    assert_eq!(e_sill, r(94_176, 100_000)); // exact 0.94176 J

    let inp = EnergyBudgetInputs {
        m_cap_kg: ri(8),
        v_mps: Rat::zero(),
        p_elec_w: Rat::zero(),
        t_cutoff_s: Rat::zero(),
        e_stored_j: Rat::zero(),
        e_gravity_j: e_sill,
        e_other_j: Rat::zero(),
        e_reserve_j: Rat::zero(),
        w_abs_min_j: r(90, 100),
    };
    let res = energy_budget_evaluate(&inp);
    assert_eq!(res.total_energy_j, r(94_176, 100_000));
    assert_eq!(res.margin_j, r(-4_176, 100_000));
    assert!(
        !res.admissible,
        "0.94176 J against 0.90 J absorber must be excluded"
    );

    emit_law(
        "d7_energy_sill_exclusion",
        "Energy budget",
        "frob_conformance::compendium::d7::energy_budget_evaluate",
        true,
        "8 kg over 12 mm sill = 0.94176 J > 0.90 J -> admissible=false".into(),
        "0.94176 J against 0.90 J excluded".into(),
        None,
        Some("J"),
    );
}

#[test]
fn d7_nc_energy_budget_without_gravity() {
    // Case 1: 12 mm sill (0.94176 J > 0.90 J) wrongly admitted when gravity is dropped.
    let sill = EnergyBudgetInputs {
        m_cap_kg: ri(8),
        v_mps: Rat::zero(),
        p_elec_w: Rat::zero(),
        t_cutoff_s: Rat::zero(),
        e_stored_j: Rat::zero(),
        e_gravity_j: energy_gravity_j(&ri(8), &r(981, 100), &r(12, 1000)),
        e_other_j: Rat::zero(),
        e_reserve_j: Rat::zero(),
        w_abs_min_j: r(90, 100),
    };
    assert!(!energy_budget_evaluate(&sill).admissible);
    assert!(
        energy_budget_without_gravity(&sill).admissible,
        "omitting gravity falsely admits the excluded 12 mm sill"
    );

    // Case 2: 8% slope tray-cart with 55 ms cutoff (true 2.091136 J > 2.00 J, no-grav 1.84 J <= 2.00 J).
    let slope_over = EnergyBudgetInputs {
        m_cap_kg: ri(8),
        v_mps: r(4, 10),
        p_elec_w: ri(20),
        t_cutoff_s: r(55, 1000),
        e_stored_j: r(10, 100),
        e_gravity_j: energy_gravity_j(&ri(8), &r(981, 100), &(&r(40, 1000) * &r(8, 100))),
        e_other_j: Rat::zero(),
        e_reserve_j: Rat::zero(),
        w_abs_min_j: ri(2),
    };
    assert!(!energy_budget_evaluate(&slope_over).admissible);
    assert!(energy_budget_without_gravity(&slope_over).admissible);

    emit_nc(
        "d7_nc_energy_budget_without_gravity",
        "Energy budget",
        "frob_conformance::compendium::d7::energy_budget_evaluate",
        true,
        "dropping E_gravity falsely admits excluded 12 mm sill and 55 ms slope stop".into(),
        "budget without gravity falsely accepts unsafe stops".into(),
        None,
        Some("J"),
    );
}

// ============================================================================
// Row 5: Tube inclusion
// ============================================================================

#[test]
fn d7_tube_inclusion_interval_fixture() {
    // KA: K_m = [0, 1], E = [0, 1/10], D = {0}, K_n = [-1/10, 11/10].
    let k_m = IntervalQ::new(ri(0), ri(1));
    let e = IntervalQ::new(ri(0), r(1, 10));
    let d = IntervalQ::new(ri(0), ri(0));
    let k_n = IntervalQ::new(r(-1, 10), r(11, 10));

    let true_states = k_m.minkowski_add(&e);
    assert_eq!(true_states, IntervalQ::new(ri(0), r(11, 10)));

    let neg_e = e.negate();
    assert_eq!(neg_e, IntervalQ::new(r(-1, 10), ri(0)));
    let target_eroded = k_n.pontryagin_sub(&neg_e).expect("nonempty erosion");
    assert_eq!(
        target_eroded, true_states,
        "K_n ominus (-E) must equal [0, 11/10] (inclusion holds with equality)"
    );
    assert!(tube_inclusion_holds_1d(&k_m, &e, None, &d, &k_n));

    // Verify every endpoint x' in [0, 11/10] yields measured m' in x' + (-E) subset K_n.
    for x_prime in [ri(0), r(1, 2), r(11, 10)] {
        let meas_range = IntervalQ::new(x_prime.clone(), x_prime).minkowski_add(&neg_e);
        assert!(meas_range.is_subset_of(&k_n));
    }

    emit_law(
        "d7_tube_inclusion_interval_fixture",
        "Tube inclusion",
        "frob_conformance::compendium::d7::tube_inclusion_holds_1d",
        true,
        "K_m + E = [0, 11/10] == K_n ominus (-E) = [0, 11/10], inclusion holds with equality"
            .into(),
        "K_m + E subset K_n ominus (-E) with equality".into(),
        None,
        None,
    );
}

#[test]
fn d7_tube_erosion_sign() {
    // NC: K_n = [0, 6/5], K_m = [0, 1], E = [0, 1/10], D = {0}.
    let k_m = IntervalQ::new(ri(0), ri(1));
    let e = IntervalQ::new(ri(0), r(1, 10));
    let d = IntervalQ::new(ri(0), ri(0));
    let k_n_unsafe = IntervalQ::new(ri(0), r(6, 5));

    let correct_erosion = k_n_unsafe
        .pontryagin_sub(&e.negate())
        .expect("correct erosion nonempty");
    assert_eq!(correct_erosion, IntervalQ::new(r(1, 10), r(6, 5)));
    assert!(
        !tube_inclusion_holds_1d(&k_m, &e, None, &d, &k_n_unsafe),
        "inclusion must FAIL for K_n = [0, 6/5] because measured -1/10 is possible"
    );

    // Concrete counterexample witness: measured m = 0 in K_m, true x = m + 0 = 0,
    // next measured m' = x - e_next = 0 - 1/10 = -1/10 not in K_n = [0, 6/5].
    let witness_meas_next = &ri(0) - &r(1, 10);
    assert!(!k_n_unsafe.contains(&witness_meas_next));

    // Wrong sign erosion K_n ominus (+E) gives [0, 11/10] and WRONGLY accepts the unsafe table!
    let wrong_erosion = k_n_unsafe.pontryagin_sub(&e).expect("wrong erosion");
    assert_eq!(wrong_erosion, IntervalQ::new(ri(0), r(11, 10)));
    assert!(
        tube_inclusion_wrong_erosion_sign_1d(&k_m, &e, None, &d, &k_n_unsafe),
        "eroding by +E instead of -E wrongly accepts unsafe K_n = [0, 6/5]"
    );

    emit_nc(
        "d7_tube_erosion_sign",
        "Tube inclusion",
        "frob_conformance::compendium::d7::tube_inclusion_holds_1d",
        true,
        "K_n=[0,6/5]: true K_n ominus (-E)=[1/10,6/5] rejects (m'=-1/10), wrong K_n ominus E=[0,11/10] accepts".into(),
        "eroding by +E instead of -E wrongly accepts unsafe tube".into(),
        None,
        None,
    );
}

// ============================================================================
// Row 6: Single-row shield
// ============================================================================

#[test]
fn d7_shield_breakpoints_fixture() {
    // KA: R = I, u_pi = (1, 0), box [0, 1]^2, row u1 + u2 >= 3/2 -> exact (1, 1/2), lambda = 1/2.
    let r_diag = [ri(1), ri(1)];
    let u_pi = [ri(1), ri(0)];
    let a = [ri(1), ri(1)];
    let b = r(3, 2);
    let lo = [ri(0), ri(0)];
    let hi = [ri(1), ri(1)];

    let sol = single_row_shield_exact(&r_diag, &u_pi, &a, &b, &lo, &hi).expect("feasible shield");
    assert_eq!(sol.lambda, r(1, 2));
    assert_eq!(sol.u, vec![ri(1), r(1, 2)]);
    assert_eq!(dot_q(&a, &sol.u), r(3, 2));
    assert!(
        verify_shield_kkt(&r_diag, &u_pi, &a, &b, &lo, &hi, &sol),
        "solution (1, 1/2) must satisfy all box-constrained KKT conditions"
    );

    // Law: a^T u(lambda) is non-decreasing in lambda across a dense rational grid.
    let mut prev = dot_q(
        &a,
        &shield_u_of_lambda(&r_diag, &u_pi, &a, &lo, &hi, &ri(0)),
    );
    for k in 1..=20 {
        let lam = r(k, 10);
        let cur = dot_q(&a, &shield_u_of_lambda(&r_diag, &u_pi, &a, &lo, &hi, &lam));
        assert!(cur >= prev, "a^T u(lambda) must be non-decreasing");
        prev = cur;
    }

    emit_law(
        "d7_shield_breakpoints_fixture",
        "Single-row shield",
        "frob_conformance::compendium::d7::single_row_shield_exact",
        true,
        "u*=(1, 1/2), lambda*=1/2, KKT=true, a^T u(lambda) non-decreasing".into(),
        "u*=(1, 0.5), KKT satisfied, a^T u(lambda) non-decreasing".into(),
        None,
        None,
    );
}

#[test]
fn d7_shield_at_most_2n_breakpoints() {
    // Test multiple dimensions n = 2..=6 with mixed signs, anisotropic diagonal R, and u_pi
    // starting outside or inside the box (some coordinates hit BOTH lo and hi as lambda grows).
    let fixtures = [
        (
            vec![ri(1), ri(2), ri(3), ri(4)],
            vec![r(-3, 2), r(1, 2), r(5, 2), r(-1, 4)],
            vec![ri(2), ri(-1), ri(-3), ri(1)],
            r(3, 2),
            vec![ri(-1), ri(-1), ri(-1), ri(-1)],
            vec![ri(1), ri(1), ri(1), ri(1)],
        ),
        (
            vec![r(1, 2), ri(3), r(5, 2), ri(1), ri(2), r(3, 4)],
            vec![ri(-2), ri(3), ri(0), r(-1, 2), r(1, 3), ri(2)],
            vec![ri(1), ri(-2), ri(3), ri(1), ri(-1), ri(-2)],
            ri(5),
            vec![ri(-1), ri(-1), ri(-1), ri(-1), ri(-1), ri(-1)],
            vec![ri(1), ri(1), ri(1), ri(1), ri(1), ri(1)],
        ),
    ];

    for (r_diag, u_pi, a, b, lo, hi) in fixtures {
        let n = u_pi.len();
        let bps = shield_positive_breakpoints(&r_diag, &u_pi, &a, &lo, &hi);
        assert!(
            bps.len() <= 2 * n,
            "breakpoint count {} must be <= 2n = {}",
            bps.len(),
            2 * n
        );
        // Check monotonicity across all breakpoints + midpoints.
        let mut knots = vec![ri(0)];
        knots.extend(bps.iter().cloned());
        knots.push(bps.last().map_or_else(|| ri(1), |last| last + &ri(1)));
        for pair in knots.windows(2) {
            let mid = &(&pair[0] + &pair[1]) * &r(1, 2);
            let f0 = dot_q(
                &a,
                &shield_u_of_lambda(&r_diag, &u_pi, &a, &lo, &hi, &pair[0]),
            );
            let fm = dot_q(&a, &shield_u_of_lambda(&r_diag, &u_pi, &a, &lo, &hi, &mid));
            let f1 = dot_q(
                &a,
                &shield_u_of_lambda(&r_diag, &u_pi, &a, &lo, &hi, &pair[1]),
            );
            assert!(f0 <= fm && fm <= f1, "a^T u(lambda) must be non-decreasing");
            // Exact affinity inside (pair[0], pair[1]): fm == (f0 + f1) / 2.
            assert_eq!(
                fm,
                &(&f0 + &f1) * &r(1, 2),
                "piecewise linear between breakpoints"
            );
        }

        let sol = single_row_shield_exact(&r_diag, &u_pi, &a, &b, &lo, &hi).expect("feasible");
        assert!(verify_shield_kkt(&r_diag, &u_pi, &a, &b, &lo, &hi, &sol));
    }

    emit_law(
        "d7_shield_at_most_2n_breakpoints",
        "Single-row shield",
        "frob_conformance::compendium::d7::single_row_shield_exact",
        true,
        "breakpoints <= 2n, exact piecewise linearity + monotonicity + KKT verified for n=4,6"
            .into(),
        "<= 2n breakpoints, piecewise linear, non-decreasing, KKT satisfied".into(),
        None,
        None,
    );
}

#[test]
fn d7_project_then_clip_is_wrong() {
    let r_diag = [ri(1), ri(1)];
    let u_pi = [ri(1), ri(0)];
    let a = [ri(1), ri(1)];
    let b = r(3, 2);
    let lo = [ri(0), ri(0)];
    let hi = [ri(1), ri(1)];

    let (u_proj, u_clip) = shield_wrong_project_then_clip(&r_diag, &u_pi, &a, &b, &lo, &hi);
    // Unconstrained projection gives (5/4, 1/4) = (1.25, 0.25), which leaves the box [0, 1]^2.
    assert_eq!(u_proj, vec![r(5, 4), r(1, 4)]);
    assert!(u_proj[0] > hi[0], "unconstrained projection must leave box");

    // Clipping it gives (1, 1/4) = (1, 0.25), which violates u1 + u2 >= 1.5!
    assert_eq!(u_clip, vec![ri(1), r(1, 4)]);
    assert_eq!(dot_q(&a, &u_clip), r(5, 4));
    assert!(
        dot_q(&a, &u_clip) < b,
        "clipped projection must violate row a^T u >= b"
    );

    // Quantifier-order control: exists u forall w vs wrong forall w exists u.
    // Safety band |u + w| <= 1/2 with u in [-1, 1] and w in {-1, +1}:
    let w_set = [ri(-1), ri(1)];
    assert!(
        !shield_quantifier_exists_u_forall_w(&ri(-1), &ri(1), &r(1, 2), &w_set),
        "no single u in [-1,1] keeps |u+w| <= 1/2 for both w=-1 and w=+1"
    );
    assert!(
        shield_wrong_quantifier_forall_w_exists_u(&ri(-1), &ri(1), &r(1, 2), &w_set),
        "wrong quantifier order forall w exists u falsely certifies infeasible robust shield"
    );

    emit_nc(
        "d7_project_then_clip_is_wrong",
        "Single-row shield",
        "frob_conformance::compendium::d7::single_row_shield_exact",
        true,
        "u_proj=(5/4,1/4) out of box, u_clip=(1,1/4) gives 5/4 < 3/2; forall-w-exists-u false positive caught".into(),
        "project-then-clip violates row; forall w exists u rejected".into(),
        None,
        None,
    );
}

// ============================================================================
// Row 7: Residual risk of a shield
// ============================================================================

#[test]
fn d7_residual_risk_bound_holds() {
    // Model 1: rich finite episode model exercising all 3 risk terms (silent breaches,
    // alarmed violations, and unbreached/unalarmed violations delta_3).
    let outcomes = [
        // Safe episode: no breach, no alarm, no violation (p = 60/100)
        EpisodeOutcome {
            prob: r(60, 100),
            n_breach: 0,
            n_alarm: 0,
            silent_breaches: 0,
            violation: false,
        },
        // Alarmed safe recovery: 1 breach, 1 alarm, 0 silent, no violation (p = 15/100)
        EpisodeOutcome {
            prob: r(15, 100),
            n_breach: 1,
            n_alarm: 1,
            silent_breaches: 0,
            violation: false,
        },
        // Alarmed violation: 2 breaches (1 caught by alarm, 1 silent), 1 alarm, violation (p = 10/100)
        EpisodeOutcome {
            prob: r(10, 100),
            n_breach: 2,
            n_alarm: 1,
            silent_breaches: 1,
            violation: true,
        },
        // Silent breach safe: 1 breach, 0 alarm, 1 silent, no violation (p = 8/100)
        EpisodeOutcome {
            prob: r(8, 100),
            n_breach: 1,
            n_alarm: 0,
            silent_breaches: 1,
            violation: false,
        },
        // Silent breach violation: 1 breach, 0 alarm, 1 silent, violation (p = 5/100)
        EpisodeOutcome {
            prob: r(5, 100),
            n_breach: 1,
            n_alarm: 0,
            silent_breaches: 1,
            violation: true,
        },
        // Unmodeled violation with neither breach nor alarm -> delta_3 (p = 2/100)
        EpisodeOutcome {
            prob: r(2, 100),
            n_breach: 0,
            n_alarm: 0,
            silent_breaches: 0,
            violation: true,
        },
    ];

    let s = residual_risk_evaluate(&outcomes);
    assert!(
        s.bound_holds,
        "P(violation) must never exceed residual-risk bound"
    );
    assert_eq!(s.p_violation, r(17, 100)); // 10% + 5% + 2% = 17%
    assert_eq!(s.p_alarm_ge_1, r(25, 100)); // 15% + 10% = 25%
    assert_eq!(s.delta_2, r(10, 25)); // P(viol | alarm >= 1) = 2/5
    assert_eq!(s.delta_3, r(2, 100)); // 2%
    // E[N_breach] = 0.15 + 0.20 + 0.08 + 0.05 = 48/100; E[silent] = 0.10 + 0.08 + 0.05 = 23/100.
    assert_eq!(s.e_n_breach, r(48, 100));
    assert_eq!(s.delta_1_true, r(23, 48));
    // Bound = 23/100 + 10/100 + 2/100 = 35/100 >= 17/100!
    assert_eq!(s.upper_bound, r(35, 100));
    assert!(s.p_violation <= s.upper_bound);

    // Model 2 (tight equality case): every silent breach episode has n_breach=1 and violates,
    // no silent breaches inside alarmed episodes => bound equals P(violation) exactly!
    let tight = [
        EpisodeOutcome {
            prob: r(70, 100),
            n_breach: 0,
            n_alarm: 0,
            silent_breaches: 0,
            violation: false,
        },
        EpisodeOutcome {
            prob: r(15, 100),
            n_breach: 1,
            n_alarm: 1,
            silent_breaches: 0,
            violation: true,
        },
        EpisodeOutcome {
            prob: r(10, 100),
            n_breach: 1,
            n_alarm: 0,
            silent_breaches: 1,
            violation: true,
        },
        EpisodeOutcome {
            prob: r(5, 100),
            n_breach: 0,
            n_alarm: 0,
            silent_breaches: 0,
            violation: true,
        },
    ];
    let st = residual_risk_evaluate(&tight);
    assert!(st.bound_holds);
    assert_eq!(st.p_violation, st.upper_bound);
    assert_eq!(st.p_violation, r(30, 100));

    emit_law(
        "d7_residual_risk_bound_holds",
        "Residual risk of a shield",
        "frob_conformance::compendium::d7::residual_risk_evaluate",
        true,
        "rich model: P(viol)=17/100 <= bound=35/100; tight model: P(viol)=bound=30/100".into(),
        "P(violation) <= E[N_breach]*delta_1 + P(N_alarm>=1)*delta_2 + delta_3".into(),
        None,
        None,
    );
}

#[test]
fn d7_delta1_needs_independent_labels() {
    let outcomes = [
        EpisodeOutcome {
            prob: r(70, 100),
            n_breach: 0,
            n_alarm: 0,
            silent_breaches: 0,
            violation: false,
        },
        EpisodeOutcome {
            prob: r(15, 100),
            n_breach: 1,
            n_alarm: 1,
            silent_breaches: 0,
            violation: false,
        },
        EpisodeOutcome {
            prob: r(5, 100),
            n_breach: 1,
            n_alarm: 1,
            silent_breaches: 0,
            violation: true,
        },
        // Silent breaches causing violations (unobserved by the monitor's own alarms):
        EpisodeOutcome {
            prob: r(10, 100),
            n_breach: 1,
            n_alarm: 0,
            silent_breaches: 1,
            violation: true,
        },
    ];

    let true_summary = residual_risk_evaluate(&outcomes);
    assert_eq!(true_summary.p_violation, r(15, 100));
    assert_eq!(true_summary.delta_1_true, r(1, 3)); // 10 / (15 + 5 + 10)
    assert_eq!(true_summary.upper_bound, r(15, 100));
    assert!(true_summary.bound_holds);

    // Negative control: estimating delta_1 from the monitor's own alarms yields 0 and a FALSE bound!
    let (delta1_bad, bound_bad, valid) = residual_risk_wrong_self_labeled_delta1(&outcomes);
    assert_eq!(delta1_bad, Rat::zero());
    assert_eq!(bound_bad, r(5, 100));
    assert!(
        !valid && bound_bad < true_summary.p_violation,
        "self-labeled delta_1=0 yields invalid bound 5/100 < true P(violation)=15/100"
    );

    emit_nc(
        "d7_delta1_needs_independent_labels",
        "Residual risk of a shield",
        "frob_conformance::compendium::d7::residual_risk_evaluate",
        true,
        "self-labeled delta_1=0 gives invalid bound 5/100 < P(viol)=15/100 (true delta_1=1/3)"
            .into(),
        "estimating delta_1 from monitor's own alarms gives 0 and invalid bound".into(),
        None,
        None,
    );
}

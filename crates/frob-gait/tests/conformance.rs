//! Conformance & counterexample verification suite for `frob-gait` (`N22a-32`, `N22a-34`, `N22c-36`, `N22c-41`).

use frob_core::refusal::RefusalCode;
use frob_gait::autonomous::{PhaseSource, ShootingMethod, evaluate_orbit_stability};
use frob_gait::floquet::{FloquetVerdict, monodromy};
use frob_gait::impact::simultaneous_solve;
use frob_gait::stride_sequence::{evaluate_alternating_sequence, spectral_radius_2x2};

#[test]
fn n22a_32_antisymmetric_block_catches_unstable_multiplier_and_marks_fixk_incomplete() {
    let sym = [(-1.0_f64).exp()];
    let anti = [1.0_f64.exp()];

    let restricted = monodromy(&sym, None);
    assert_eq!(
        restricted.verdict,
        FloquetVerdict::IncompleteRestrictedToFixK
    );
    assert!(restricted.spectral_radius.is_none());

    let full = monodromy(&sym, Some(&anti));
    assert_eq!(full.verdict, FloquetVerdict::Unstable);
    assert!((full.spectral_radius.expect("rho") - 1.0_f64.exp()).abs() < 1.0e-12);
    assert!(!full.no_auth.execution_authorized.as_bool());
}

#[test]
fn n22a_34_uniform_bar_simultaneous_lcp_rests_without_rocking() {
    let res = simultaneous_solve(1.0, 1.0 / 3.0, [-1.0, -1.0]).expect("simultaneous LCP");
    assert_eq!(res.post_contact_velocities, [0.0, 0.0]);
    assert!(res.energy_ratio.abs() < 1.0e-12);
    assert!((res.normal_impulses[0] - 0.5).abs() < 1.0e-12);
    assert!((res.normal_impulses[1] - 0.5).abs() < 1.0e-12);
}

#[test]
fn n22c_36_autonomous_loop_refuses_stroboscopic_and_uses_poincare_section() {
    let err = evaluate_orbit_stability(
        PhaseSource::AutonomousLimitCycle,
        ShootingMethod::StroboscopicFixedPeriod,
        0.25,
    )
    .expect_err("stroboscopic shooting must fail closed on autonomous loop");
    assert_eq!(err.code, RefusalCode::FrobRef802);

    let ok = evaluate_orbit_stability(
        PhaseSource::AutonomousLimitCycle,
        ShootingMethod::TransversePoincareSection,
        0.25,
    )
    .expect("transverse Poincare section must succeed");
    assert!(ok.orbitally_stable);
    let expected = (-0.5 * std::f64::consts::PI).exp();
    assert!((ok.transverse_multiplier - expected).abs() < 1.0e-12);
}

#[test]
fn n22c_41_alternating_cycle_product_catches_switched_instability() {
    // Standard counterexample: rho(A) = rho(B) = 0.5, yet rho(A*B) = 3/4 + 1/sqrt(2) = 1.457107.
    let a = [[0.5, 1.0], [0.0, 0.5]];
    let b = [[0.5, 0.0], [1.0, 0.5]];
    let rep = evaluate_alternating_sequence(a, b).expect("cycle analysis");
    assert!((rep.rho_a - 0.5).abs() < 1.0e-12);
    assert!((rep.rho_b - 0.5).abs() < 1.0e-12);
    let expected_ab = 0.75 + 0.5 * 2.0_f64.sqrt();
    assert!((rep.rho_cycle_ab - expected_ab).abs() < 1.0e-6);
    assert!(!rep.stable_alternating_cycle);
    assert!((rep.growth_per_stride - expected_ab.sqrt()).abs() < 1.0e-6);
}

#[test]
fn spectral_radius_2x2_rejects_overflowing_matrices() {
    let huge = [[1.0e200, 0.0], [0.0, 1.0e200]];
    assert!(spectral_radius_2x2(huge).is_none());
    assert!(evaluate_alternating_sequence(huge, huge).is_none());
}

#[test]
fn simultaneous_lcp_scales_cleanly_to_heavy_mass_and_extreme_beta() {
    // Heavy bar with non-dyadic beta previously failed fixed 1e-10 complementarity due to p * eps.
    let heavy = simultaneous_solve(1.0e5, 0.3, [-10.0, -10.0]).expect("heavy symmetric impact");
    assert_eq!(heavy.post_contact_velocities, [0.0, 0.0]);
    assert!(heavy.energy_ratio.abs() < 1.0e-12);
    assert!((heavy.normal_impulses[0] - 5.0e5).abs() < 1.0e-6);
    assert!((heavy.normal_impulses[1] - 5.0e5).abs() < 1.0e-6);

    // High inertia ratio beta = 1e10 previously suffered g_diag^2 - g_off^2 cancellation.
    let high_beta = simultaneous_solve(10.0, 1.0e10, [-2.0, -2.0]).expect("high-beta impact");
    assert_eq!(high_beta.post_contact_velocities, [0.0, 0.0]);
    assert!((high_beta.normal_impulses[0] - 10.0).abs() < 1.0e-6);
    assert!((high_beta.normal_impulses[1] - 10.0).abs() < 1.0e-6);

    // Small beta previously failed with spurious Err due to g_diag * p0 + g_off * p1 cancellation.
    let tiny_beta = simultaneous_solve(1.0, 1.0e-7, [-1.0, -1.1]).expect("small-beta impact");
    assert_eq!(tiny_beta.post_contact_velocities, [0.0, 0.0]);
    assert!(tiny_beta.energy_ratio.abs() < 1.0e-12);
    assert!((tiny_beta.normal_impulses[0] - 0.524_999_997_5).abs() < 1.0e-12);
    assert!((tiny_beta.normal_impulses[1] - 0.525_000_002_5).abs() < 1.0e-12);

    // Small approach speeds must not pass through with zero impulse / penetrating velocity.
    let slow = simultaneous_solve(1.0, 1.0 / 3.0, [-5.0e-12, -5.0e-12]).expect("slow impact");
    assert_eq!(slow.post_contact_velocities, [0.0, 0.0]);
    assert!(slow.energy_ratio.abs() < 1.0e-12);
    assert!((slow.normal_impulses[0] - 2.5e-12).abs() < 1.0e-22);
    assert!((slow.normal_impulses[1] - 2.5e-12).abs() < 1.0e-22);
}

#[test]
fn spectral_radius_2x2_handles_near_degenerate_triangular_matrices() {
    let m = [[0.7, 1.0], [0.0, 0.7 + 1.0e-12]];
    let rho = spectral_radius_2x2(m).expect("triangular spectral radius");
    assert!((rho - (0.7 + 1.0e-12)).abs() < 1.0e-15);
}

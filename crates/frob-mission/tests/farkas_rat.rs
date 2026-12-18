#![forbid(unsafe_code)]

//! Owned integration & negative-control test suite for `RCB-07E` (`frob-mission`):
//! - Comba–Stolfi affine correlation cancellation vs naive interval wrapping,
//! - 1D Krawczyk unique-root & no-root certification,
//! - Exact-rational Stern–Brocot Farkas refutation on under-torqued Threshold Cart variant
//!   and feasible primal synthesis on valid Threshold Cart variant,
//! - Negative controls: 1-bit dual tamper rejection and honest `UnknownBudgetExhausted` fallback.

use frob_core::proof::Ratio;
use frob_mission::exact::{
    AffineForm, FarkasSearchOutcome, Interval, KrawczykVerdict, krawczyk_step_1d,
    search_exact_farkas_1d, stern_brocot_approx, verify_exact_farkas_witness,
};

#[test]
fn affine_cancellation_and_krawczyk_contraction_hold() {
    let x = AffineForm::from_interval(Interval::new(1.0, 3.0).expect("box"), 1);
    // Exact cancellation: x - x = 0 (radius strictly ~O(eps), zero interval wrapping!)
    let diff = x.linear_comb(1.0, &x, -1.0, 0.0);
    let enc = diff.to_interval();
    assert!(enc.lo.abs() < 1e-12 && enc.hi.abs() < 1e-12);

    // Krawczyk certifies unique root of f(x) = x^2 - 2 on [1.4, 1.43] (sqrt(2) ≈ 1.41421356)
    let box_root = Interval::new(1.40, 1.43).expect("box");
    let mid = box_root.midpoint();
    let kv = krawczyk_step_1d(
        box_root,
        mid * mid - 2.0,
        Interval::new(2.80, 2.86).expect("df"),
    );
    assert!(matches!(kv, KrawczykVerdict::UniqueRootCertified { .. }));

    // Krawczyk certifies NO root of f(x) = x^2 + 1 on [0.5, 1.0]
    let box_none = Interval::new(0.5, 1.0).expect("box");
    let mid2 = box_none.midpoint();
    let kv_none = krawczyk_step_1d(
        box_none,
        mid2 * mid2 + 1.0,
        Interval::new(1.0, 2.0).expect("df"),
    );
    assert_eq!(kv_none, KrawczykVerdict::NoRootCertified);

    // Stern-Brocot finds exact rational 3/7 from float
    let sb = stern_brocot_approx(3.0 / 7.0, 20);
    assert_eq!(sb, Ratio::new(3, 7).expect("3/7"));
}

#[test]
fn exact_farkas_refutes_under_torqued_cart_synthesizes_feasible_cart_and_rejects_tamper() {
    // Threshold Cart (60 mm wheel): required tread push >= 40 N -> at 0.03 m radius needs >= 1.2 N*m.
    // Under-torqued motor variant capped at 0.9 N*m:
    //   x <= 9/10   (motor torque cap)
    //  -x <= -12/10 (minimum climb torque >= 1.2 N*m)
    let a = vec![Ratio::from_int(1), Ratio::from_int(-1)];
    let b_infeas = vec![
        Ratio::new(9, 10).expect("9/10"),
        Ratio::new(-12, 10).expect("-12/10"),
    ];
    let outcome = search_exact_farkas_1d(&a, &b_infeas, 64);
    let witness = match outcome {
        FarkasSearchOutcome::Refuted(w) => w,
        other => panic!("expected Refuted, got {other:?}"),
    };
    assert!(witness.y_dot_b.numer() < 0);

    // Negative control 1: tampering 1 dual entry so y^T A != 0 MUST be rejected!
    let a_rows: Vec<Vec<Ratio>> = a.iter().map(|&v| vec![v]).collect();
    let mut tampered_y = witness.dual_y.clone();
    tampered_y[0] = Ratio::from_int(2);
    assert!(verify_exact_farkas_witness(&a_rows, &b_infeas, &tampered_y).is_none());

    // Negative control 2: zero budget returns honest UnknownBudgetExhausted (INV-AUGUR-06)
    let exhausted = search_exact_farkas_1d(&a, &b_infeas, 0);
    assert_eq!(
        exhausted,
        FarkasSearchOutcome::UnknownBudgetExhausted { evaluations: 0 }
    );

    // Feasible Threshold Cart variant: motor cap 1.5 N*m >= 1.2 N*m climb requirement
    let b_feas = vec![
        Ratio::new(15, 10).expect("15/10"),
        Ratio::new(-12, 10).expect("-12/10"),
    ];
    match search_exact_farkas_1d(&a, &b_feas, 64) {
        FarkasSearchOutcome::Feasible(xs) => {
            assert_eq!(xs.len(), 1);
            assert!(xs[0] >= Ratio::new(12, 10).expect("lb"));
            assert!(xs[0] <= Ratio::new(15, 10).expect("ub"));
        }
        other => panic!("expected Feasible, got {other:?}"),
    }
}

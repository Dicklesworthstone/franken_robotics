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
    let a = [Ratio::from_int(1), Ratio::from_int(-1)];
    let b_infeas = [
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
    let b_feas = [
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

#[test]
fn farkas_never_emits_false_feasible_on_i128_overflow_and_krawczyk_guards_non_finite() {
    // Infeasible system whose exact cross-products overflow i128:
    //   a0 * x <= 1      (so x <= 1 / a0)
    //  -a1 * x <= -2     (so x >= 2 / a1)
    // Choose a0 = a1 = 2^70 so a0 * a1 = 2^140 > i128::MAX; system is infeasible (2/a > 1/a),
    // yet Farkas dual verification overflows i128. Must return UnknownBudgetExhausted, NEVER Feasible!
    let huge = 1_i128 << 70;
    let a = [Ratio::from_int(huge), Ratio::from_int(-huge)];
    let b = [Ratio::from_int(1), Ratio::from_int(-2)];
    assert!(matches!(
        search_exact_farkas_1d(&a, &b, 64),
        FarkasSearchOutcome::UnknownBudgetExhausted { .. }
    ));

    // Krawczyk must not fabricate UniqueRootCertified or NoRootCertified on non-finite f_mid.
    let box_ok = Interval::new(0.0, 1.0).expect("box");
    let df_ok = Interval::new(1.0, 2.0).expect("df");
    assert!(matches!(
        krawczyk_step_1d(box_ok, f64::NAN, df_ok),
        KrawczykVerdict::RefinedNotCertified { .. }
    ));

    // ChanceLevel::satisfied_by_counts must fail closed on i128 overflow rather than saturating both sides to i128::MAX.
    let huge_den: i128 = 1_i128 << 100;
    let level = frob_mission::chance::ChanceLevel(
        Ratio::new(huge_den - 1, huge_den).expect("huge ratio near 1"),
    );
    assert!(level.is_valid());
    assert!(!level.satisfied_by_counts(u64::MAX / 2, u64::MAX));
}

#[test]
fn answer_id_commits_to_status_and_bounds_and_stern_brocot_considers_unit_endpoint() {
    use frob_mission::answer::MissionAnswer;
    use frob_mission::kernel::{CellStatus, PartitionCell};

    // Flipping cell status or bounds must produce distinct content-addressed answer IDs
    let c_inner = PartitionCell::new(1, Ratio::from_int(0), Ratio::from_int(1), CellStatus::Inner);
    let c_excl = PartitionCell::new(
        1,
        Ratio::from_int(0),
        Ratio::from_int(1),
        CellStatus::Excluded,
    );
    let c_wide = PartitionCell::new(1, Ratio::from_int(0), Ratio::from_int(2), CellStatus::Inner);
    let a_inner = MissionAnswer::from_partition("m", &[c_inner]);
    let a_excl = MissionAnswer::from_partition("m", &[c_excl]);
    let a_wide = MissionAnswer::from_partition("m", &[c_wide]);
    assert_ne!(a_inner.answer_id, a_excl.answer_id);
    assert_ne!(a_inner.answer_id, a_wide.answer_id);

    // Inverted PartitionCell fails closed on bisect
    let inverted = PartitionCell::new(
        2,
        Ratio::from_int(5),
        Ratio::from_int(1),
        CellStatus::Unresolved,
    );
    assert!(inverted.bisect(3, 4).is_none());

    // Stern-Brocot considers upper endpoint (1, 1): 0.9999999 with max_den=10 must round to 1, not 9/10
    assert_eq!(stern_brocot_approx(0.999_999_9, 10), Ratio::from_int(1));

    // Extreme finite interval midpoint/radius remain finite
    let huge = Interval::new(-1e308, 1e308).expect("huge interval");
    assert!(huge.midpoint().is_finite());
    assert!(huge.radius().is_finite());
}

#[test]
fn krawczyk_soundness_affine_enclosure_and_chance_count_bounds() {
    // 1. Krawczyk soundness on exact linear root x = 0 in [0.0, 2e6]:
    //    - f(x) = 75*x previously returned false NoRootCertified because 1/75 rounds up and
    //      `k_rad` ignored cancellation error in `mid - y * f_mid`.
    //    - f(x) = 49*x previously returned UniqueRootCertified excluding the true root 0.0.
    let box_pos = Interval::new(0.0, 2.0e6).expect("box");
    let mid = box_pos.midpoint();
    for d in [49.0_f64, 75.0_f64, 77.0_f64, 91.0_f64, 98.0_f64] {
        let verdict = krawczyk_step_1d(box_pos, d * mid, Interval::new(d, d).expect("df"));
        match verdict {
            KrawczykVerdict::NoRootCertified => {
                panic!("false NoRootCertified for f(x) = {d}*x on [0, 2e6] with root at 0.0");
            }
            KrawczykVerdict::UniqueRootCertified { refined }
            | KrawczykVerdict::RefinedNotCertified { refined } => {
                assert!(
                    refined.lo <= 0.0 && 0.0 <= refined.hi,
                    "Krawczyk enclosure [{}, {}] excluded true root 0.0 for d={d}",
                    refined.lo,
                    refined.hi
                );
            }
        }
    }

    // 2. AffineForm::from_interval must remain outward-conservative on adjacent-ULP intervals,
    //    including normal [1.0, 1.0 + eps] and subnormal [0.0, 5e-324].
    for orig in [
        Interval::new(1.0, 1.0 + f64::EPSILON).expect("1+eps"),
        Interval::new(1.0e100, 1.0e100_f64.next_up()).expect("1e100+ulp"),
        Interval::new(0.0, f64::from_bits(1)).expect("subnormal"),
    ] {
        let enc = AffineForm::from_interval(orig, 7).to_interval();
        assert!(
            enc.contains_interval(orig),
            "affine enclosure [{}, {}] failed to enclose [{}, {}]",
            enc.lo,
            enc.hi,
            orig.lo,
            orig.hi
        );
    }

    // 3. ChanceLevel::satisfied_by_counts must reject impossible counts (passed > total).
    let level = frob_mission::chance::ChanceLevel(Ratio::new(9, 10).expect("0.9"));
    assert!(level.satisfied_by_counts(9, 10));
    assert!(!level.satisfied_by_counts(11, 10));
    assert!(!level.satisfied_by_counts(u64::MAX, u64::MAX - 1));
    assert!(frob_mission::chance::ChanceLevel(Ratio::from_int(1)).satisfied_by_counts(10, 10));
    assert!(!frob_mission::chance::ChanceLevel(Ratio::from_int(1)).satisfied_by_counts(11, 10));
}

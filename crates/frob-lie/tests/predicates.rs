#![forbid(unsafe_code)]
use frob_lie::{
    Vec3, cayley_admitted,
    exact::{Error, Int},
    predicates::{
        CAYLEY_KAPPA, CAYLEY_STEP, Comparator, InputRange, JOINT_LIMIT, Polynomial::*, Predicate,
        PredicateClass, PredicateSpec, Route, Sign, sign_exact,
    },
};
use std::io::Write as _;

#[cfg(feature = "testkit")]
#[path = "predicates/shapes.rs"]
mod shapes;

const NORMAL: InputRange = InputRange { lo: -10, hi: 10 };
const CONE: PredicateSpec<'static> = PredicateSpec {
    id: "x*x+y*y-z*z",
    polynomial: Sub(
        &Add(&Mul(&Input(0), &Input(0)), &Mul(&Input(1), &Input(1))),
        &Mul(&Input(2), &Input(2)),
    ),
    inputs: &[NORMAL; 3],
    comparator: Comparator::LessEq,
    class: PredicateClass::Guarded,
    outcome: "inside friction cone",
};

#[test]
fn int_16777216_vs_16777217() {
    use frob_lie::exact::Rational;
    let a = 16_777_216_i64;
    let b = a + 1;
    assert_eq!(&Int::from(b) - &Int::from(a), Int::one());
    assert_eq!(Rational::from(a).to_f32_exact().unwrap(), a as f32);
    assert_eq!(
        Rational::from(b).to_f32_exact(),
        Err(Error::NonRepresentable)
    );
    // Casting has already lost the low bit. The D0 predicate must answer
    // for those stored operands even though the design integers differ.
    let stored = [a as f32, b as f32];
    let p = Predicate::derive(PredicateSpec {
        id: "x-y",
        polynomial: Sub(&Input(0), &Input(1)),
        inputs: &[InputRange { lo: 0, hi: 25 }; 2],
        comparator: Comparator::Equal,
        outcome: "stored values equal",
        ..CONE
    })
    .unwrap();
    assert_eq!(p.sign_exact(&stored).unwrap(), Sign::Equal);
    let d = p.evaluate(&stored).unwrap();
    assert_eq!((d.route, d.accepted), (Route::Fallback, true));
}

#[test]
fn f32_03_04_05_exact_sign() {
    let stored = [0.3_f32, 0.4, 0.5];
    let predicate = Predicate::derive(CONE).unwrap();
    assert_eq!(predicate.budget_bits(), 91);
    assert_eq!(predicate.operations(), 5);
    let residual = predicate.exact_value(&stored).unwrap();
    assert_eq!(residual.coefficient, Int::from(13_421_773_i64));
    assert_eq!(residual.exponent, -50);
    assert_eq!(sign_exact(CONE, &stored).unwrap(), Sign::Greater);
    let guarded = predicate.evaluate(&stored).unwrap();
    assert_eq!(guarded.route, Route::Fallback);
    assert_eq!(guarded.sign, Sign::Greater);
    assert!(!guarded.accepted);
    assert_eq!(guarded.rounded, 0.0);
    assert!(guarded.bound > 0.0);
    let plain = Predicate::derive(PredicateSpec {
        class: PredicateClass::Plain,
        ..CONE
    })
    .unwrap()
    .evaluate(&stored)
    .unwrap();
    assert_eq!(plain.route, Route::Plain);
    assert_eq!(plain.sign, Sign::Equal);
    assert!(plain.accepted);
    let easy = predicate.evaluate(&[3., 4., 6.]).unwrap();
    assert_eq!(
        (easy.route, easy.sign, easy.accepted),
        (Route::Fast, Sign::Less, true)
    );
    assert!(easy.rounded.abs() > easy.bound);
}

#[test]
fn strict_nonstrict_and_equality_do_not_share_ties() {
    for (comparator, tie, below) in [
        (Comparator::Less, false, true),
        (Comparator::LessEq, true, true),
        (Comparator::Equal, true, false),
    ] {
        for class in [
            PredicateClass::Exact,
            PredicateClass::Guarded,
            PredicateClass::Plain,
        ] {
            let p = Predicate::derive(PredicateSpec {
                comparator,
                class,
                ..CONE
            })
            .unwrap();
            let on = p.evaluate(&[3., 4., 5.]).unwrap();
            assert_eq!((on.sign, on.accepted), (Sign::Equal, tie));
            assert_eq!(p.evaluate(&[3., 4., 6.]).unwrap().accepted, below);
            assert!(!p.evaluate(&[3., 4., 4.]).unwrap().accepted);
        }
    }
}

#[test]
fn budget_over_256_refused_215() {
    use frob_core::refusal::{RefusalCode, RetryPolicy};
    const WIDE: PredicateSpec<'static> = PredicateSpec {
        id: "x*x+y*y",
        polynomial: Add(&Mul(&Input(0), &Input(0)), &Mul(&Input(1), &Input(1))),
        inputs: &[InputRange { lo: -100, hi: 25 }; 2],
        ..CONE
    };
    let Err(Error::Budget(failure)) = Predicate::derive(WIDE) else {
        unreachable!("300-bit guarded derivation must refuse")
    };
    assert_eq!(failure.expression, WIDE.id);
    assert_eq!(failure.ranges, "[-100,25],[-100,25]");
    assert_eq!((failure.budget_bits, failure.cap_bits), (300, 256));
    let refusal = failure.refusal();
    refusal.validate_family_contract().unwrap();
    assert_eq!(refusal.code, RefusalCode::FrobRef215);
    assert_eq!(refusal.retry, RetryPolicy::AfterChange);
    assert_eq!(refusal.repairs.len(), 4);
    writeln!(
        std::io::stdout().lock(),
        "marrow_budget kind=guard code=FROB-REF-215 exit=3 {}",
        refusal.detail.unwrap()
    )
    .unwrap();
    // The independently requested unbounded oracle still exists above the device cap.
    let x = f32::from_bits((127 - 100) << 23);
    assert_eq!(sign_exact(WIDE, &[x, 0.]).unwrap(), Sign::Greater);
    let at_cap = Predicate::derive(PredicateSpec {
        inputs: &[InputRange { lo: -100, hi: 3 }; 2],
        ..WIDE
    })
    .unwrap();
    assert_eq!(at_cap.budget_bits(), 256);
    let small = at_cap.evaluate(&[x, 0.]).unwrap();
    assert_eq!(
        (small.rounded, small.route, small.sign),
        (0., Route::Fallback, Sign::Greater)
    );
}

#[test]
fn amplified_subnormal_difference_does_not_certify_the_wrong_sign() {
    const BIG: f32 = f32::from_bits(253 << 23); // 2^126
    const SMALL: f32 = f32::from_bits(115 << 23); // 2^-12
    const RANGE: InputRange = InputRange { lo: -126, hi: -125 };
    for op in [
        Sub(&Input(0), &Input(1)),
        Add(&Input(0), &Constant(-f32::MIN_POSITIVE)),
    ] {
        let product = Mul(&op, &Constant(BIG));
        let p = Predicate::derive(PredicateSpec {
            id: "amplified-cancellation",
            polynomial: Sub(&product, &Constant(SMALL)),
            inputs: &[RANGE; 2],
            ..CONE
        })
        .unwrap();
        let values = [1.5 * f32::MIN_POSITIVE, f32::MIN_POSITIVE];
        let d = p.evaluate(&values).unwrap();
        assert_eq!((d.route, d.sign), (Route::Fallback, Sign::Greater));
        let exact = p.exact_value(&values).unwrap();
        assert_eq!(
            (exact.coefficient, exact.exponent),
            (Int::from(2047_i64), -12)
        );
    }
}

#[test]
fn out_of_range_input_falls_through() {
    let p = Predicate::derive(PredicateSpec {
        inputs: &[InputRange { lo: -40, hi: 0 }; 3],
        ..CONE
    })
    .unwrap();
    let x = f32::from_bits(1 << 9); // 2^-140
    for (a, expected) in [
        ([x, 0., 0.], Sign::Greater),
        ([0., 0., x], Sign::Less),
        ([x, -0., x], Sign::Equal),
        ([x, 1., 1.], Sign::Greater),
        ([f32::MAX, x, f32::MAX], Sign::Greater),
        ([2., 0., 1.], Sign::Greater),
    ] {
        let d = p.evaluate(&a).unwrap();
        assert_eq!((d.route, d.sign), (Route::OutOfRange, expected));
        assert_eq!(p.sign_exact(&a).unwrap(), expected);
    }
    for x in [-0., 0., 1., -1., f32::from_bits((127 - 40) << 23)] {
        assert_ne!(p.evaluate(&[x, 0., 0.]).unwrap().route, Route::OutOfRange);
    }
}

#[test]
fn nonfinite_and_malformed_programs_are_rejected() {
    let p = Predicate::derive(CONE).unwrap();
    for x in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
        assert_eq!(p.evaluate(&[0., 0., x]).unwrap_err(), Error::NonFinite);
        assert_eq!(p.exact_value(&[0., 0., x]).unwrap_err(), Error::NonFinite);
        assert_eq!(
            Predicate::derive(PredicateSpec {
                polynomial: Constant(x),
                ..CONE
            })
            .unwrap_err(),
            Error::NonFinite
        );
    }
    for bad in [
        PredicateSpec { id: " ", ..CONE },
        PredicateSpec {
            polynomial: Input(3),
            ..CONE
        },
        PredicateSpec {
            inputs: &[InputRange { lo: 4, hi: 3 }; 3],
            ..CONE
        },
        PredicateSpec {
            inputs: &[InputRange { lo: -150, hi: 0 }; 3],
            ..CONE
        },
        PredicateSpec {
            inputs: &[InputRange { lo: 0, hi: 129 }; 3],
            ..CONE
        },
    ] {
        assert_eq!(Predicate::derive(bad).unwrap_err(), Error::InvalidShape);
    }
    assert_eq!(p.evaluate(&[0., 0.]).unwrap_err(), Error::InvalidShape);
    assert_eq!(p.evaluate(&[0.; 4]).unwrap_err(), Error::InvalidShape);
    // Build a heavily shared arithmetic expression without an exponentially
    // sized input. Derivation must stop at the operation limit.
    let mut tree = [Input(0); 12];
    fn squared<'a>(
        slots: &'a mut [frob_lie::predicates::Polynomial<'a>],
    ) -> &'a frob_lie::predicates::Polynomial<'a> {
        let (out, remaining) = slots.split_first_mut().unwrap();
        if !remaining.is_empty() {
            let base = squared(remaining);
            *out = Mul(base, base);
        }
        out
    }
    assert_eq!(
        Predicate::derive(PredicateSpec {
            polynomial: *squared(&mut tree),
            ..CONE
        })
        .unwrap_err(),
        Error::InvalidShape
    );
}

#[test]
fn joint_limits_and_cayley_use_their_stored_thresholds() {
    let step = Predicate::derive(CAYLEY_STEP).unwrap();
    assert_eq!(step.budget_bits(), 179);
    assert_eq!(CAYLEY_KAPPA.to_bits(), 0x3d23_d70a);
    for (x, expected) in [(3., true), (4., false)] {
        let d = step.evaluate(&[x, 0., 0., 0.0625]).unwrap();
        assert_eq!(d.accepted, expected);
        assert_eq!(
            d.accepted,
            cayley_admitted(Vec3::new(x.into(), 0., 0.), 0.0625).unwrap()
        );
    }
    let limit = Predicate::derive(JOINT_LIMIT).unwrap();
    assert_eq!(limit.budget_bits(), 131);
    let activated = limit.evaluate(&[-0.8, 0.6, 0., 1.]).unwrap();
    assert_eq!(activated.sign, Sign::Greater);
    assert!(!activated.accepted);
    assert_eq!(limit.evaluate(&[0., 1., 0., 1.]).unwrap().sign, Sign::Equal);
    let turn = Predicate::derive(PredicateSpec {
        id: "s",
        polynomial: Input(0),
        inputs: &[InputRange { lo: -149, hi: 0 }],
        comparator: Comparator::Less,
        outcome: "negative half-plane",
        ..CONE
    })
    .unwrap();
    for (s, sign) in [
        (-0., Sign::Equal),
        (0., Sign::Equal),
        (-f32::from_bits(1), Sign::Less),
        (1., Sign::Greater),
    ] {
        let d = turn.evaluate(&[s]).unwrap();
        assert_eq!((d.sign, d.route, d.bound), (sign, Route::Fast, 0.0));
    }
}

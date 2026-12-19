//! KA-253. Address streams by shape and index, independent of thread count.
//! A binary64 solve gives the fourth (or remaining) coordinate on the zero
//! set. Move at most three binary32 neighbours away from the nearest float.
//! The half-ulp rounding and solve error leave room within four neighbours.
use super::*;
use frob_lie::testkit::{Case, Group, LawId, LawSpec, Scalar};
use fs_math::det::no_fma::sqrt;

const PRODUCT: PredicateSpec<'static> = PredicateSpec {
    id: "a*b-c*d",
    polynomial: Sub(&Mul(&Input(0), &Input(1)), &Mul(&Input(2), &Input(3))),
    inputs: &[NORMAL; 4],
    outcome: "nonpositive determinant",
    ..CONE
};
const DIFFERENCE: PredicateSpec<'static> = PredicateSpec {
    id: "x-y",
    polynomial: Sub(&Input(0), &Input(1)),
    inputs: &[NORMAL; 2],
    outcome: "x does not exceed y",
    ..CONE
};
const SHAPES: [(&str, PredicateSpec<'static>); 5] = [
    ("cone", CONE),
    ("product", PRODUCT),
    ("limit", JOINT_LIMIT),
    ("cayley", CAYLEY_STEP),
    ("difference", DIFFERENCE),
];

// An adversarial member of the Cayley polynomial family with a different
// *stored coefficient*. It probes the error estimate, not the integrator's
// physical threshold. All 10^7 production cases keep the original κ.
fn undersized_error_control() {
    let [x, y, z, h, kappa] = [
        0x4237_fd2c,
        0x3f0f_3e7d,
        0x3c9b_b000,
        0x3c00_3d63,
        0x3e04_bfec,
    ]
    .map(f32::from_bits);
    let Sub(lhs, _) = CAYLEY_STEP.polynomial else {
        unreachable!()
    };
    let k = Constant(kappa);
    let p = Predicate::derive(PredicateSpec {
        id: "cayley-near-zero-general-coefficient",
        polynomial: Sub(lhs, &k),
        ..CAYLEY_STEP
    })
    .unwrap();
    let values = [x, y, z, h];
    let zero = sqrt(
        f64::from(kappa) / (f64::from(x).powi(2) + f64::from(y).powi(2) + f64::from(z).powi(2)),
    );
    assert!((zero as f32).to_bits().abs_diff(h.to_bits()) <= 3);
    let exact = p.exact_value(&values).unwrap();
    assert_eq!(
        exact.coefficient,
        Int::from(454_014_213_933_895_042_697_105_u128)
    );
    assert_eq!(exact.exponent, -108);
    let original = p.evaluate(&values).unwrap();
    let bad = p.undersized_bound(&values).unwrap();
    assert_eq!(
        (original.sign, original.route),
        (Sign::Greater, Route::Fallback)
    );
    assert_eq!((bad.sign, bad.route), (Sign::Less, Route::Fast));
    assert_ne!(bad.accepted, original.accepted);
    assert_eq!(original.rounded.to_bits(), bad.rounded.to_bits());
    assert!(bad.bound < bad.rounded.abs() && original.bound >= original.rounded.abs());
}

#[test]
fn c_over_ten_changes_the_wrong_sign() {
    undersized_error_control();
}

fn boundary(spec: LawSpec, shape: usize, i: u32) -> [f32; 4] {
    if shape == 0 && i == 0 {
        return [0.3, 0.4, 0.5, 0.];
    }
    let mut rng = Case::at(spec, i).stream(0, shape as u8);
    let step = (rng.next_u64() % 7) as i32 - 3;
    let mut sample = |base: f64, spread: f64| (base + spread * rng.next_f64()) as f32;
    let near = |root: f64| {
        let bits = (root as f32).to_bits().checked_add_signed(step).unwrap();
        f32::from_bits(bits)
    };
    match shape {
        0 => {
            let a = sample(0.25, 1.);
            let b = sample(0.25, 1.);
            [
                a,
                b,
                near(sqrt(f64::from(a).powi(2) + f64::from(b).powi(2))),
                0.,
            ]
        }
        1 => {
            let a = sample(0.25, 1.);
            let b = sample(0.25, 1.);
            let c = sample(0.25, 1.);
            [a, b, c, near(f64::from(a) * f64::from(b) / f64::from(c))]
        }
        2 => {
            let c = sample(0.125, 0.75);
            let s = sample(0.125, 0.25);
            let limit = sample(0.125, 0.75);
            [
                c,
                s,
                limit,
                near(f64::from(s) * (1. + f64::from(limit)) / (1. + f64::from(c))),
            ]
        }
        3 => {
            let x = sample(4., 92.);
            let y = sample(0.25, 12.);
            let z = sample(0.25, 12.);
            let squared = f64::from(x).powi(2) + f64::from(y).powi(2) + f64::from(z).powi(2);
            [x, y, z, near(sqrt(f64::from(CAYLEY_KAPPA) / squared))]
        }
        4 => {
            let x = sample(0.25, 1.);
            [x, near(f64::from(x)), 0., 0.]
        }
        _ => unreachable!(),
    }
}

fn spread(spec: LawSpec, shape: usize, i: u32, inputs: &[InputRange]) -> [f32; 4] {
    let mut rng = Case::at(spec, i).stream(1, shape as u8);
    let mut result = [0.; 4];
    for (slot, r) in result.iter_mut().zip(inputs) {
        let random = rng.next_u64();
        let exponent = r.lo + i16::try_from((random >> 32) % (r.hi - r.lo) as u64).unwrap();
        let magnitude = (((127 + exponent) as u32) << 23) | (random as u32 & 0x007f_ffff);
        let bits = match i {
            0 => ((127 + r.lo) as u32) << 23,
            1 => ((127 + r.hi) as u32) << 23,
            _ => magnitude,
        };
        *slot = f32::from_bits(bits | (random as u32 & 0x8000_0000));
    }
    result
}

#[derive(Clone, Copy, Default)]
struct Counts {
    fallback: u32,
    near: u32,
    wide: u32,
    peak: usize,
}

fn exercise(spec: LawSpec, shape: usize, near: u32, wide: u32) -> Counts {
    let (name, definition) = SHAPES[shape];
    let p = Predicate::derive(definition).unwrap();
    let mut counts = Counts::default();
    for i in 0..near + wide {
        let inputs = if i < near {
            boundary(spec, shape, i)
        } else {
            spread(spec, shape, i - near, definition.inputs)
        };
        let values = &inputs[..definition.inputs.len()];
        let exact = p.exact_value(values).unwrap();
        let observed = p.evaluate(values).unwrap();
        let correct = exact.sign() == observed.sign
            && definition.comparator.accepts(exact.sign()) == observed.accepted
            && exact.peak_bits <= p.budget_bits()
            && matches!(observed.route, Route::Fast | Route::Fallback);
        assert!(
            correct,
            "shape={name} seed={} i={i} bits={:08x?} residual={:?} bound={:?} exact={}*2^{} peak={} bits={} sign={:?} route={:?}",
            spec.seed,
            inputs.map(f32::to_bits),
            observed.rounded,
            observed.bound,
            exact.coefficient,
            exact.exponent,
            exact.peak_bits,
            p.budget_bits(),
            observed.sign,
            observed.route
        );
        counts.peak = counts.peak.max(exact.peak_bits);
        if i < near {
            counts.near += 1;
            counts.fallback += u32::from(observed.route == Route::Fallback);
        } else {
            counts.wide += 1;
        }
    }
    assert_eq!((counts.near, counts.wide), (near, wide));
    assert!(counts.peak > 0);
    counts
}

fn campaign(near: u32, wide: u32) {
    let spec = LawSpec::new(LawId::Predicates, Group::Discrete, Scalar::F32)
        .configured()
        .unwrap();
    assert_eq!(spec.id.known_answer(), 253);
    assert!((1..=8).contains(&spec.threads));
    let n = usize::from(spec.threads).min(SHAPES.len());
    let mut by_shape = [Counts::default(); 5];
    std::thread::scope(|scope| {
        let lanes = (0..n)
            .map(|lane| {
                scope.spawn(move || {
                    (lane..SHAPES.len())
                        .step_by(n)
                        .map(|shape| (shape, exercise(spec, shape, near, wide)))
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>();
        for lane in lanes {
            for (i, result) in lane.join().unwrap() {
                by_shape[i] = result;
            }
        }
    });
    for ((name, definition), counts) in SHAPES.into_iter().zip(by_shape) {
        assert_eq!((counts.near, counts.wide), (near, wide));
        let bits = Predicate::derive(definition).unwrap().budget_bits();
        if near > 0 {
            assert!(counts.fallback > 0);
        }
        if near == 10_000_000 && wide == 1_000_000 {
            writeln!(std::io::stdout().lock(),
                "marrow_predicate shape={name} seed={} inputs={} errors=0 fallback={} width_inputs={} peak={} budget={bits}",
                spec.seed,counts.near,counts.fallback,counts.wide,counts.peak).unwrap();
        }
    }
}

#[test]
fn guarded_agrees_with_exact_adversarial() {
    campaign(1024, 0);
}
#[test]
fn bit_budget_rule_is_upper_bound() {
    campaign(0, 1024);
}
#[test]
#[ignore = "KA-253 host campaign, five shapes and 55 million independent inputs"]
fn full_guarded_predicate_campaign() {
    campaign(10_000_000, 1_000_000);
    undersized_error_control();
}

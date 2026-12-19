#![forbid(unsafe_code)]
use frob_core::{
    canon::CanonWriter,
    exact::{Budget, Error, Int, Rational as Q, linalg},
    refusal::{RefusalCode, RetryPolicy},
};
use fs_rand::{Stream, StreamKey};
use std::{cmp::Ordering, io::Write as _};

fn stream(tile: u32) -> Stream {
    let seed = std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse().expect("decimal seed"));
    StreamKey {
        seed,
        kernel: 0x1310,
        tile,
    }
    .stream()
}
fn whole(n: i64) -> Q {
    Q::from(n)
}
fn q(s: &str) -> Q {
    s.parse().unwrap()
}
fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
fn ratio(n: i64, d: i64, b: &mut Budget) -> Q {
    Q::new(Int::from(n), Int::from(d), b).unwrap()
}

#[test]
fn limb_carries_signs_and_exact_division() {
    let one = Int::one();
    for n in [1, 31, 32, 33, 63, 64, 96, 127, 128, 160, 255, 256, 4095] {
        let base = one.times_pow2(n);
        let a = &base - &one;
        assert_eq!(&a + &one, base);
        let b = &base + &one;
        let expected = &one.times_pow2(2 * n) - &one;
        let product = &a * &b;
        assert_eq!(product, expected);
        assert_eq!(product.bit_len(), 2 * n);
        assert_eq!(product.divided_exactly(&a), Some(b.clone()));
        assert_eq!((-&product).divided_exactly(&b), Some(-&a));
        let mut dropped = product.magnitude_limbs().to_vec();
        dropped.pop();
        let bad = Int::from_le_limbs(false, dropped);
        assert_ne!(bad, expected);
        assert!(bad.bit_len() < 2 * n);
        let x = Int::from(-15_i64).times_pow2(n);
        let y = Int::from(21_i64).times_pow2(n + 1);
        assert_eq!(x.gcd(&y), Int::from(3_i64).times_pow2(n));
        assert_eq!(x.trunc_pow2(n), Int::from(-15_i64));
    }
    assert_eq!(one.div_rem(&Int::zero()), None);
    assert_eq!(Int::from(7_u64).divided_exactly(&Int::from(5_u64)), None);
    let mut rng = stream(1);
    for _ in 0..4096 {
        let a = rng.next_u64() as i64;
        let b = (rng.next_u64() as i64) | 1;
        let x = Int::from(a);
        let y = Int::from(b);
        let (a, b) = (i128::from(a), i128::from(b));
        assert_eq!(&x * &y, Int::from(a * b));
        assert_eq!(&x + &y, Int::from(a + b));
        assert_eq!(&x - &y, Int::from(a - b));
        assert_eq!(x.div_rem(&y), Some((Int::from(a / b), Int::from(a % b))));
    }
}

#[test]
fn rational_parse_design_decimals() {
    assert_eq!(q("0.42"), q("21/50"));
    assert_eq!(q("1/8 turn"), q("0.125"));
    assert_eq!(q("0.42e-2"), q("21/5000"));
    assert_eq!(q("-0.00007"), q("7/-100000"));
    assert_eq!(q("-7/-21"), q("1/3"));
    assert_eq!(q("0/-13").to_string(), "0");
    assert_eq!("1/0".parse::<Q>(), Err(Error::DivisionByZero));
    for bad in [
        "",
        "1/3/4",
        "1 /3",
        "0.42 m",
        "1.0 turns",
        "nan",
        "-",
        "1/2 turn turn",
    ] {
        assert!(bad.parse::<Q>().is_err(), "{bad}");
    }
    let number = q("0.42");
    let mut writer = CanonWriter::new();
    writer
        .value()
        .unwrap()
        .rational_pair(number.numerator(), number.denominator())
        .unwrap();
    assert_eq!(writer.finish().unwrap().as_str(), r#"["21","50"]"#);
    let mut malformed = CanonWriter::new();
    assert!(
        malformed
            .value()
            .unwrap()
            .rational_pair(&Int::from(42_u64), &Int::from(100_u64))
            .is_err()
    );
}

#[test]
fn rational_reduced_positive_denominator() {
    let mut rng = stream(2);
    let mut budget = Budget::default();
    for i in 0..1_000_000 {
        let mut draw = || (rng.next_u64() % 40_001) as i64 - 20_000;
        let (a, b, c, d) = (draw(), draw() | 1, draw() | 1, draw() | 1);
        let x = ratio(a, b, &mut budget);
        let y = ratio(c, d, &mut budget);
        let (answer, n, d) = match i % 4 {
            0 => (x.plus(&y, &mut budget), a * d + b * c, b * d),
            1 => (x.minus(&y, &mut budget), a * d - b * c, b * d),
            2 => (x.times(&y, &mut budget), a * c, b * d),
            _ => (x.divide(&y, &mut budget), a * d, b * c),
        };
        let z = answer.unwrap();
        let common = gcd(n.unsigned_abs(), d.unsigned_abs()) as i64;
        assert_eq!(
            z.numerator(),
            &Int::from(n * d.signum() / common),
            "trial {i}"
        );
        assert_eq!(z.denominator(), &Int::from(d.abs() / common), "trial {i}");
        assert!(z.denominator().is_positive());
    }
    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "marrow_exact kind=rational cases=1000000 peak_bits={} unreduced_rejected=true",
        budget.peak_bits()
    )
    .unwrap();
}

#[test]
fn from_f32_exact_roundtrip() {
    let mut rng = stream(3);
    let mut budget = Budget::default();
    let mut count = 0;
    while count < 1_000_000 {
        let x = f32::from_bits(rng.next_u64() as u32);
        if !x.is_finite() {
            continue;
        }
        let exact = Q::from_f32(x, &mut budget).unwrap();
        let roundtrip = exact.to_f32_exact().unwrap();
        assert_eq!(
            roundtrip.to_bits(),
            if x == 0. { 0 } else { x.to_bits() },
            "trial {count}"
        );
        assert_eq!(exact.to_f64_exact().unwrap(), f64::from(x));
        count += 1;
    }
    for x in [
        0.,
        -0.,
        f32::from_bits(1),
        f32::from_bits(0x007f_ffff),
        f32::MIN_POSITIVE,
        f32::MAX,
        f32::MIN,
    ] {
        assert_eq!(
            Q::from_f32(x, &mut budget).unwrap().to_f32_exact().unwrap(),
            x
        );
    }
    assert_eq!(
        Q::from_f32(f32::from_bits(1), &mut budget)
            .unwrap()
            .denominator(),
        &Int::one().times_pow2(149)
    );
    for x in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(Q::from_f32(x, &mut budget), Err(Error::NonFinite));
    }
    assert_eq!(q("1/3").to_f32_exact(), Err(Error::NonRepresentable));
    assert_eq!(q("16777217").to_f32_exact(), Err(Error::NonRepresentable));
    writeln!(
        std::io::stdout().lock(),
        "marrow_exact kind=f32 cases={count} peak_bits={}",
        budget.peak_bits()
    )
    .unwrap();
}

#[test]
fn finite_f64_extremes_and_nonfinite_refusals() {
    let mut b = Budget::default();
    for x in [
        0.,
        -0.,
        f64::from_bits(1),
        -f64::from_bits(1),
        f64::MIN_POSITIVE.next_down(),
        f64::MIN_POSITIVE,
        f64::MIN,
        f64::MAX,
        std::f64::consts::PI,
    ] {
        let exact = Q::from_f64(x, &mut b).unwrap();
        assert_eq!(exact.to_f64_exact().unwrap(), x);
        if x != 0. {
            assert_eq!(exact.to_f32_exact(), Err(Error::NonRepresentable));
        }
    }
    assert_eq!(b.peak_bits(), 1075);
    for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(Q::from_f64(x, &mut b), Err(Error::NonFinite));
    }
    let mut rng = stream(4);
    for _ in 0..4096 {
        let x = f64::from_bits(rng.next_u64());
        if x.is_finite() {
            assert_eq!(Q::from_f64(x, &mut b).unwrap().to_f64_exact().unwrap(), x);
        }
    }
}

fn matrix<const N: usize>(a: &[[i64; N]]) -> Vec<Vec<Q>> {
    a.iter()
        .map(|row| row.iter().copied().map(whole).collect())
        .collect()
}

#[test]
fn exact_linalg_rank_solve_ldlt() {
    let mut b = Budget::default();
    let tiny = q("1e-20");
    let mut inertia = matrix(&[[1, 2, 0, 0], [2, 4, 0, 0], [0, 0, 3, 0], [0, 0, 0, 7]]);
    assert_eq!(linalg::rank(&mut b, &inertia).unwrap(), 3);
    assert_eq!(linalg::determinant(&mut b, &inertia).unwrap(), whole(0));
    assert_eq!(
        linalg::nullspace(&mut b, &inertia).unwrap(),
        matrix(&[[-2, 1, 0, 0]])
    );
    assert_eq!(
        linalg::ldlt(&mut b, &inertia).unwrap().signs[1],
        Ordering::Equal
    );
    inertia[1][1] = whole(4).plus(&tiny, &mut b).unwrap();
    let l = linalg::ldlt(&mut b, &inertia).unwrap();
    assert_eq!(l.signs, [Ordering::Greater; 4]);
    assert_eq!(l.diagonal[1], tiny);
    assert_eq!(l.lower[1][0], whole(2));
    assert_eq!(linalg::determinant(&mut b, &inertia).unwrap(), q("21e-20"));
    let a = matrix(&[[0, 3], [2, 4]]);
    assert_eq!(
        linalg::solve(&mut b, &a, &[whole(6), whole(10)]).unwrap(),
        [whole(1), whole(2)]
    );
    assert_eq!(linalg::determinant(&mut b, &a).unwrap(), whole(-6));
    assert_eq!(linalg::ldlt(&mut b, &a), Err(Error::NotSymmetric));
    assert_eq!(
        linalg::ldlt(&mut b, &matrix(&[[0, 1], [1, 0]])),
        Err(Error::ZeroPivot(0))
    );
    assert_eq!(
        linalg::ldlt(&mut b, &matrix(&[[-1, 0], [0, 2]]))
            .unwrap()
            .signs,
        [Ordering::Less, Ordering::Greater]
    );
    let rect = matrix(&[[2, 0, 1], [0, 1, 3]]);
    assert_eq!(linalg::rref(&mut b, &rect).unwrap().pivots, [0, 1]);
    assert_eq!(
        linalg::nullspace(&mut b, &rect).unwrap(),
        [vec![q("-1/2"), whole(-3), whole(1)]]
    );
    assert_eq!(linalg::determinant(&mut b, &rect), Err(Error::InvalidShape));
    assert_eq!(
        linalg::solve(&mut b, &matrix(&[[1, 1], [2, 2]]), &[whole(1), whole(2)]),
        Err(Error::Singular)
    );
    assert_eq!(
        linalg::rank(&mut b, &[vec![whole(1)], vec![]]),
        Err(Error::InvalidShape)
    );
}

#[test]
fn source_budget_precedes_cancellation() {
    let mut b = Budget::new("source", "finite", 8);
    for token in ["65537/65537", "0/-65537", "1e-4096", "0.001", "1.024"] {
        assert!(
            matches!(Q::parse_design(token, &mut b), Err(Error::Budget(_))),
            "{token}"
        );
    }
    let digits = "9".repeat(100_000);
    for token in [&digits, &format!("1/{digits}")] {
        let Err(Error::Budget(bound)) = Q::parse_design(token, &mut b) else {
            panic!("oversized input must be refused before constructing limbs")
        };
        assert!(bound.budget_bits >= 299_998);
    }
    let large = Int::from(65537_u64);
    assert!(matches!(
        Q::new(large.clone(), large, &mut b),
        Err(Error::Budget(_))
    ));
    assert_eq!(Q::parse_design("255/255", &mut b).unwrap(), whole(1));
    // Internal transients have different, independently bounded width.
    let q = Q::parse_design("254/255", &mut b).unwrap();
    assert_eq!(q.divide(&q, &mut b).unwrap(), whole(1));
    assert_eq!(q.minus(&q, &mut b).unwrap(), whole(0));
}

#[test]
fn host_size_cap_refused_215() {
    let mut b = Budget::new("257 * 257", "257..257", 16);
    let n = whole(257);
    let error = n.times(&n, &mut b).unwrap_err();
    let Error::Budget(bound) = error else {
        unreachable!("expected an explicit size refusal")
    };
    assert_eq!(
        (bound.budget_bits, bound.cap_bits, b.peak_bits()),
        (17, 16, 17)
    );
    let refusal = bound.refusal();
    assert_eq!(refusal.code, RefusalCode::FrobRef215);
    assert_eq!(refusal.retry, RetryPolicy::AfterChange);
    assert_eq!(refusal.repairs.len(), 4);
    refusal.validate_family_contract().unwrap();
    assert_eq!(n.divide(&whole(0), &mut b), Err(Error::DivisionByZero));
    let mut larger = Budget::new("257 * 257", "257..257", 17);
    assert_eq!(n.times(&n, &mut larger).unwrap(), whole(66049));
    let half = q("1/257");
    assert_eq!(half.times(&half, &mut b).unwrap_err(), Error::Budget(bound));
    writeln!(
        std::io::stdout().lock(),
        "marrow_budget kind=host code=FROB-REF-215 exit=3 {}",
        refusal.detail.unwrap()
    )
    .unwrap();
}

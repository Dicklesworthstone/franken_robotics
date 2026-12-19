//! Independent numerical oracle. No Machin formula, interval operations,
//! roots of unity or production field reduction enter the computation of t.
use super::*;

const BITS: usize = 256;

// Bracket the largest root of the known-answer polynomial between adjacent
// dyadics at 256 bits. Evaluate each bisection predicate as an exact integer.
fn reference(m: u32, unit: &Int) -> Int {
    if m == 4 {
        return Int::zero();
    }
    let start = match m {
        8 | 12 => 16,
        20 => 30,
        _ => 31,
    };
    let mut lo = Int::from_i64(start).times_pow2(BITS - 4);
    let mut hi = unit.times_pow2(1);
    let scaled: Vec<Int> = oracle(m)
        .into_iter()
        .rev()
        .enumerate()
        .map(|(k, a)| Int::from(a).times_pow2(k * BITS))
        .collect();
    let predicate = |t: &Int| scaled.iter().fold(Int::zero(), |a, x| &(&a * t) + x);
    assert!(predicate(&lo).is_negative() && predicate(&hi).is_positive());
    while &hi - &lo > Int::one() {
        let mid = (&lo + &hi).trunc_pow2(1);
        if predicate(&mid).is_positive() {
            hi = mid
        } else {
            lo = mid
        }
    }
    lo
}

fn compare<const M: u32>() {
    let unit = Int::one().times_pow2(BITS);
    let root = reference(M, &unit);
    let mut f = field::<M>();
    let mut draw = Draw(seed() ^ 0x4f5241434c45 ^ u64::from(M));
    // S_j=2 cos(2πj/M). At most 20 steps of a recurrence with error
    // amplification <3 per step, at most 20 coefficients ≤17. The 56
    // guard bits cover the initial root error and per-step truncation.
    let mut sums = vec![unit.times_pow2(1), root.clone()];
    for j in 2..f.degree() {
        sums.push(&(&root * &sums[j - 1]).trunc_pow2(BITS) - &sums[j - 2]);
    }
    for _ in 0..1000 {
        let p: Vec<_> = sums
            .iter()
            .map(|_| (draw.next() % 35) as i64 - 17)
            .collect();
        let approx = sums
            .iter()
            .zip(&p)
            .fold(Int::zero(), |sum, (s, &c)| &sum + &(s * &Int::from(c)));
        let sign = if approx.bit_len() <= BITS - 200 {
            Ordering::Equal
        } else {
            approx.cmp(&Int::zero())
        };
        let x = f.ratio(&p, 1).unwrap();
        let cx = f.conjugate(&x).unwrap();
        let r = f.add(&x, &cx).unwrap();
        let real = f.real(&r).unwrap();
        assert_eq!(f.real_sign(&real).unwrap(), sign, "M={M} p={p:?} x={r:?}");
        assert_eq!(r.is_zero(), sign == Ordering::Equal);
    }

    // The true root is strictly between these adjacent dyadics for M>4.
    // Their separation 2^-256 is below 10^-60. M=4 has a rational root.
    let z = f.zeta(1).unwrap();
    let bar = f.conjugate(&z).unwrap();
    let t = f.add(&z, &bar).unwrap();
    let mut b = Budget::default();
    let lo = if M == 4 {
        &root - &Int::one()
    } else {
        root.clone()
    };
    for (n, expected) in [
        (lo, Ordering::Greater),
        (&root + &Int::one(), Ordering::Less),
    ] {
        let q = Q::new(n, unit.clone(), &mut b).unwrap();
        let lower = f.polynomial(&[q]).unwrap();
        let delta = f.sub(&t, &lower).unwrap();
        let real = f.real(&delta).unwrap();
        assert_eq!(f.real_sign(&real).unwrap(), expected);
        let bounds = f.bounds(&delta, 512).unwrap();
        assert!(bounds.imag.lo <= Q::from(0) && bounds.imag.hi >= Q::from(0));
        assert_eq!(bounds.real.lo.sign(), expected);
        assert_eq!(bounds.real.hi.sign(), expected);
    }
    let zero = f.sub(&t, &t).unwrap();
    let rzero = f.real(&zero).unwrap();
    assert_eq!(f.real_sign(&rzero).unwrap(), Ordering::Equal);
    writeln!(
        io::stdout().lock(),
        "cyclotomic_sign order={M} seed={} cases=1000 bits=200 close=2 exact_zero=1",
        seed()
    )
    .unwrap();
}

#[test]
fn real_sign_refinement() {
    compare::<4>();
    compare::<8>();
    compare::<12>();
    compare::<20>();
    compare::<28>();
    compare::<36>();
    compare::<44>();
}

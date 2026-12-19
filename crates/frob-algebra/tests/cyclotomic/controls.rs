use super::*;
fn q(n: i64, d: i64) -> Q {
    Q::new(Int::from(n), Int::from(d), &mut Budget::default()).unwrap()
}

#[test]
fn exact_isometry_orthogonality() {
    let mut b = Budget::default();
    let mut p = [[1, 0, 0], [0, -1, 0], [0, 0, 1]].map(|r| r.map(Q::from));
    assert!(ExactIsometry::is_orthogonal(&mut b, &p).unwrap());
    let tiny = Q::new(
        Int::one(),
        "1000000000000000000000000000000".parse().unwrap(),
        &mut b,
    )
    .unwrap();
    p[0][2] = tiny;
    assert!(!ExactIsometry::is_orthogonal(&mut b, &p).unwrap());
    assert!(ExactIsometry::new(&mut b, p, [0; 3].map(Q::from)).is_err());
    let mut f = field::<28>();
    let p = f.rotation_z(7).unwrap();
    assert!(ExactIsometry::is_orthogonal(&mut f, &p).unwrap());
    let t = [f.zero(), f.zero(), f.zeta(1).unwrap()];
    assert_eq!(
        ExactIsometry::new(&mut f, p, t),
        Err(Error::NonRepresentable)
    );
}

#[test]
fn parity_rule_exact_hand_values() {
    let mut b = Budget::default();
    let p = [[1, 0, 0], [0, -1, 0], [0, 0, 1]].map(|r| r.map(Q::from));
    let a = ExactIsometry::new(&mut b, p, [3, -2, 1].map(Q::from)).unwrap();
    assert_eq!(a.determinant(), -1);
    for x in [[1, 0, 0], [0, 1, 0], [0, 0, 1]] {
        let [i, j, k] = x;
        assert_eq!(
            a.axial(&mut b, &x.map(Q::from)).unwrap(),
            [-i, j, -k].map(Q::from)
        );
        assert_eq!(
            a.polar(&mut b, &x.map(Q::from)).unwrap(),
            [i, -j, k].map(Q::from)
        );
        assert_eq!(
            a.point(&mut b, &x.map(Q::from)).unwrap(),
            [i + 3, -j - 2, k + 1].map(Q::from)
        );
    }
    let inv = a.inverse(&mut b).unwrap();
    assert_eq!(
        inv.compose(&mut b, &a).unwrap(),
        ExactIsometry::identity(&b)
    );
    let n = [1, 2, 2];
    let mirror = from_fn(|i| from_fn(|j| q(9 * i64::from(i == j) - 2 * n[i] * n[j], 9)));
    let r = ExactIsometry::new(&mut b, mirror, [0; 3].map(Q::from)).unwrap();
    let x = [1, 0, 0].map(Q::from);
    assert_eq!(r.polar(&mut b, &x).unwrap(), [7, -4, -4].map(|i| q(i, 9)));
    assert_eq!(r.axial(&mut b, &x).unwrap(), [-7, 4, 4].map(|i| q(i, 9)));
}

#[test]
fn size_budget_refusal_215() {
    let mut f = C::<12>::new(Budget::new("x*x", "x=257", 16)).unwrap();
    let x = f.ratio(&[257], 1).unwrap();
    let Err(Error::Budget(e)) = f.mul(&x, &x) else {
        panic!("missing size refusal")
    };
    assert_eq!(e.refusal().code.as_str(), "FROB-REF-215");
    assert_eq!(
        (&*e.expression, &*e.ranges, e.budget_bits, e.cap_bits),
        ("x*x", "x=257", 17, 16)
    );
    writeln!(
        io::stdout().lock(),
        "cyclotomic_refusal code={} expression={} ranges={} budget_bits={} cap_bits={}",
        e.refusal().code,
        e.expression,
        e.ranges,
        e.budget_bits,
        e.cap_bits
    )
    .unwrap();
    let x = field::<12>().ratio(&[1], 65537).unwrap();
    assert!(matches!(f.ratio(&[65537], 65537), Err(Error::Budget(_))));
    assert!(matches!(f.sub(&x, &x), Err(Error::Budget(_))));
    let mut b = Budget::default();
    let big = Int::one().times_pow2(256);
    let x = field::<12>()
        .polynomial(&[Q::new(big, Int::one(), &mut b).unwrap()])
        .unwrap();
    assert!(matches!(f.mul(&x, &f.zero()), Err(Error::Budget(_))));
}

#[test]
fn wrong_modulus_mutant_fails() {
    let mut f = field::<12>();
    let terms = [1; 12];
    // Under x^12=1 alone, this degree-11 polynomial is already reduced.
    assert!(!terms.iter().all(|&a| a == 0));
    assert!(f.ratio(&terms, 1).unwrap().is_zero());
    let mut cyclotomic = f.modulus().unwrap();
    assert_eq!(cyclotomic, [1, 0, -1, 0, 1].map(Q::from));
    assert!(f.polynomial(&cyclotomic).unwrap().is_zero());
    cyclotomic[0] = Q::from(0);
    assert!(!f.polynomial(&cyclotomic).unwrap().is_zero());
}

#[test]
fn trig_missing_i_refused() {
    let mut f = field::<3>();
    assert_eq!(f.trig(3), Err(Error::IncompatibleField));
    assert_eq!(f.minimal_cosine().unwrap(), [1, 1].map(Q::from));
    assert!(C::<0>::new(Budget::default()).is_err());
    assert!(f.ratio(&[], 0).is_err());
}

#[test]
fn identity_conjugation_mutant_fails() {
    // Involution and multiplicativity alone also hold for identity.
    // The distinguishing law is ζ * conjugate(ζ) = 1.
    let mut f = field::<8>();
    let z = f.zeta(1).unwrap();
    let wrong = z.clone();
    assert_ne!(f.mul(&z, &wrong).unwrap(), f.one());
    let real_bar = f.conjugate(&z).unwrap();
    assert_eq!(f.mul(&z, &real_bar).unwrap(), f.one());
    assert_eq!(f.real(&z), Err(Error::NonRepresentable));
}

#[test]
fn tolerance_equality_mutant_fails() {
    let mut f = field::<4>();
    let tiny = Q::new(
        Int::one(),
        "100000000000000000000".parse().unwrap(),
        &mut Budget::default(),
    )
    .unwrap();
    let delta = f.polynomial(&[tiny]).unwrap();
    assert!(1e-20_f64.abs() < 1e-12);
    assert_ne!(f.one(), f.add(&f.one(), &delta).unwrap());
}

#[test]
fn common_embeddings_linalg_and_wide_reduction() {
    let mut a = field::<8>();
    let mut b = field::<12>();
    let mut f = field::<24>();
    let x = a.zeta(1).unwrap();
    let y = b.zeta(1).unwrap();
    assert!(b.embed(&x).is_err());
    let xx = f.embed(&x).unwrap();
    let yy = f.embed(&y).unwrap();
    assert_eq!(xx, f.zeta(3).unwrap());
    assert_eq!(yy, f.zeta(2).unwrap());
    assert_eq!(f.div(&xx, &yy).unwrap(), f.zeta(1).unwrap());
    let one = f.one();
    let square = f.mul(&xx, &xx).unwrap();
    assert_eq!(
        rank(
            &mut f,
            &[vec![one.clone(), xx.clone()], vec![xx.clone(), square]]
        )
        .unwrap(),
        1
    );
    let mut budget = Budget::default();
    let big = Q::new(Int::one().times_pow2(123), Int::from(5i64), &mut budget).unwrap();
    let x = f.polynomial(&[big.clone(), Q::from(1)]).unwrap();
    let product = f.mul(&x, &x).unwrap();
    let known = vec![
        big.times(&big, &mut budget).unwrap(),
        big.plus(&big, &mut budget).unwrap(),
        Q::from(1),
    ];
    assert_eq!(f.coefficients(&product).unwrap(), known);
    assert_eq!(f.div(&product, &x).unwrap(), x);
    assert!(f.coefficient_peaks().0 >= 247);
}

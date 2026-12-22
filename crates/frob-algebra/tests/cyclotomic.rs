//! N13-13. The integer polynomial rows below are independent known answers.
use frob_algebra::field::{Cyclotomic, CyclotomicField as C, ExactIsometry, rotation_field_order};
use frob_core::exact::{
    Budget, Error, Int, Rational as Q,
    linalg::{Field, rank},
};
use std::{
    array::from_fn,
    cmp::Ordering,
    io::{self, Write},
    time::Instant,
};

#[path = "cyclotomic/controls.rs"]
mod controls;
#[path = "cyclotomic/sign.rs"]
mod sign;

fn field<const M: u32>() -> C<M> {
    C::new(Budget::new("cyclotomic", format!("order={M}"), 4096)).unwrap()
}
fn seed() -> u64 {
    std::env::var("FROB_TEST_SEED").map_or(0, |v| v.parse().unwrap())
}
struct Draw(u64);
impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    }
    fn sample<const M: u32>(&mut self, f: &mut C<M>, terms: usize) -> Cyclotomic<M> {
        let mut p = vec![0; f.degree()];
        for _ in 0..terms {
            let i = (self.next() % p.len() as u64) as usize;
            p[i] += (self.next() % 7) as i64 - 3;
        }
        f.ratio(&p, (self.next() % 9 + 1) as i64).unwrap()
    }
}

const CASES: u64 = 100_000;

/// Part `part` of `parts` of the cases of order `M`. Each part draws from its own stream.
fn laws<const M: u32>(part: u64, parts: u64) -> Result<(), Error> {
    let started = Instant::now();
    let mut f = field::<M>();
    let mut draw = Draw(seed() ^ u64::from(M) ^ (part << 32));
    let mut inverted = 0;
    let cases = CASES * part / parts..CASES * (part + 1) / parts;
    for case in cases.clone() {
        let case = case as usize;
        // Vary all powers and denominators. Mix sparse and dense draws.
        let terms = if case.is_multiple_of(1000) {
            3 * f.degree()
        } else {
            2 + case % 3
        };
        let x = draw.sample(&mut f, terms);
        let y = draw.sample(&mut f, 4 + case % 7);
        let z = draw.sample(&mut f, 3 + case % 5);
        macro_rules! check {
            ($a:expr,$b:expr) => {
                assert_eq!(
                    $a,
                    $b,
                    "M={M} case={case} seed={} x={x:?} y={y:?} z={z:?}",
                    seed()
                )
            };
        }
        let sum = f.add(&x, &y)?;
        let prod = f.mul(&x, &y)?;
        check!(sum, f.add(&y, &x)?);
        check!(prod, f.mul(&y, &x)?);
        let yz = f.add(&y, &z)?;
        let yz_prod = f.mul(&y, &z)?;
        check!(f.add(&sum, &z)?, f.add(&x, &yz)?);
        check!(f.mul(&prod, &z)?, f.mul(&x, &yz_prod)?);
        let xz = f.mul(&x, &z)?;
        check!(f.mul(&x, &yz)?, f.add(&prod, &xz)?);
        check!(f.sub(&sum, &x)?, y);
        let cx = f.conjugate(&x)?;
        let cy = f.conjugate(&y)?;
        check!(f.conjugate(&cx)?, x);
        check!(f.conjugate(&prod)?, f.mul(&cx, &cy)?);
        if !x.is_zero() {
            let inverse = f.inverse(&x)?;
            check!(f.mul(&x, &inverse)?, f.one());
            inverted += 1;
        } else {
            check!(f.inverse(&x), Err(Error::DivisionByZero));
        }
    }
    let cases = cases.end - cases.start;
    assert!(inverted > cases / 10 * 9);
    let (n, d) = f.coefficient_peaks();
    writeln!(io::stdout().lock(),"cyclotomic_laws order={M} seed={} cases={cases} inverted={inverted} failures=0 numerator={n} denominator={d} cap={} wall_us={}",seed(),f.budget().cap_bits(),started.elapsed().as_micros()).unwrap();
    Ok(())
}

macro_rules! orders {
    ($check:ident) => {{
        $check::<4>();
        $check::<8>();
        $check::<12>();
        $check::<20>();
        $check::<28>();
        $check::<36>();
        $check::<44>();
    }};
}
macro_rules! suite {
    ($($name:ident:$order:literal),*)=>{$(#[test]fn $name(){laws::<$order>(0,1).unwrap()})*};
    ($order:literal in $parts:literal:$($name:ident $part:literal),*)=>{
        $(#[test]fn $name(){laws::<$order>($part,$parts).unwrap()})*
    };
}
suite!(cyclotomic_field_laws_4:4,cyclotomic_field_laws_8:8,cyclotomic_field_laws_12:12,
       cyclotomic_field_laws_20:20,cyclotomic_field_laws_28:28,cyclotomic_field_laws_36:36);
// One process took over 30 minutes for this order on a loaded machine.
suite!(44 in 8:cyclotomic_field_laws_44_0 0,cyclotomic_field_laws_44_1 1,cyclotomic_field_laws_44_2 2,
       cyclotomic_field_laws_44_3 3,cyclotomic_field_laws_44_4 4,cyclotomic_field_laws_44_5 5,
       cyclotomic_field_laws_44_6 6,cyclotomic_field_laws_44_7 7);

#[test]
fn roots_of_unity_identities() {
    fn check<const M: u32>() {
        let mut f = field::<M>();
        let (mut sum, mut power) = (f.zero(), f.one());
        let z = f.zeta(1).unwrap();
        for k in 0..M {
            assert_eq!(power, f.zeta(k).unwrap());
            if k > 0 {
                assert_ne!(power, f.one());
            }
            sum = f.add(&sum, &power).unwrap();
            power = f.mul(&power, &z).unwrap();
        }
        assert_eq!(power, f.one());
        assert_eq!(sum, f.zero());
        let bar = f.conjugate(&z).unwrap();
        assert_eq!(bar, f.zeta(M - 1).unwrap());
        assert_eq!(f.mul(&bar, &z).unwrap(), f.one());
    }
    orders!(check);
    check::<13>();
    check::<60>();
}

fn oracle(m: u32) -> Vec<i64> {
    match m {
        4 => vec![0, 1],
        8 => vec![-2, 0, 1],
        12 => vec![-3, 0, 1],
        20 => vec![5, 0, -5, 0, 1],
        28 => vec![-7, 0, 14, 0, -7, 0, 1],
        36 => vec![-3, 0, 9, 0, -6, 0, 1],
        44 => vec![-11, 0, 55, 0, -77, 0, 44, 0, -11, 0, 1],
        _ => panic!("missing reference polynomial"),
    }
}

#[test]
fn min_poly_table() {
    fn check<const M: u32>() {
        let mut f = field::<M>();
        assert_eq!(
            f.minimal_cosine().unwrap(),
            oracle(M).into_iter().map(Q::from).collect::<Vec<_>>()
        );
        assert_eq!(f.degree(), 2 * (oracle(M).len() - 1));
    }
    orders!(check);
    assert_eq!(
        field::<1>().minimal_cosine().unwrap(),
        vec![Q::from(-2), Q::from(1)]
    );
    assert_eq!(
        field::<2>().minimal_cosine().unwrap(),
        vec![Q::from(2), Q::from(1)]
    );
}

#[test]
fn trig_constants_exact_n1_to_12() {
    fn check<const M: u32>() {
        let mut f = field::<M>();
        for n in (1..=12).filter(|&n| rotation_field_order(n).unwrap() == M) {
            let (c, s) = f.trig(n).unwrap();
            assert!(f.is_real(&c).unwrap() && f.is_real(&s).unwrap());
            let c2 = f.mul(&c, &c).unwrap();
            let s2 = f.mul(&s, &s).unwrap();
            assert_eq!(f.add(&c2, &s2).unwrap(), f.one());
            let t = f.add(&c, &c).unwrap();
            let t2 = f.mul(&t, &t).unwrap();
            if n == 3 {
                assert!(!s.is_rational());
                assert_eq!(s2, f.ratio(&[3], 4).unwrap());
            }
            if n == 5 {
                assert_eq!(f.add(&t2, &t).unwrap(), f.one());
            }
            if n == 8 {
                assert_eq!(t2, f.ratio(&[2], 1).unwrap());
            }
        }
    }
    orders!(check);
    assert_eq!(
        (1..=12)
            .map(|n| rotation_field_order(n).unwrap())
            .collect::<Vec<_>>(),
        [4, 4, 12, 4, 20, 12, 28, 8, 36, 20, 44, 12]
    );
}

#[test]
fn rotation_order_exact() {
    fn check<const M: u32>() {
        let mut f = field::<M>();
        for n in (1..=12).filter(|&n| rotation_field_order(n).unwrap() == M) {
            for p in [
                f.rotation_x(n).unwrap(),
                f.rotation_y(n).unwrap(),
                f.rotation_z(n).unwrap(),
            ] {
                let origin = from_fn(|_| f.zero());
                assert!(ExactIsometry::is_orthogonal(&mut f, &p).unwrap());
                let r = ExactIsometry::new(&mut f, p, origin).unwrap();
                assert_eq!(r.determinant(), 1);
                let id = ExactIsometry::identity(&f);
                let mut power = id.clone();
                for k in 1..=n {
                    power = power.compose(&mut f, &r).unwrap();
                    assert_eq!(power == id, k == n, "n={n} k={k}");
                }
            }
        }
    }
    orders!(check);
}

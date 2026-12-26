#![forbid(unsafe_code)]

//! C-10. The algebraic clocks are exact. The oscillator and impact cases
//! are tests of explicit fixtures, with no inference about a real robot.

#[path = "support/c10.rs"]
mod c10;

use c10::{
    Atlas, Group, Mask, Matrix, Reference, Steady, Subject, add, members, ordered_impact, q, trot,
};
use frob_core::proof::Ratio;
use frob_gait::floquet::FloquetVerdict;
use std::collections::BTreeSet;
use std::io::Write;

// Independent of the subject's closure search, conjugation and generator
// test. Inspect all subsets with identity. Compare left and right cosets,
// then check whether one sequence of powers visits every coset.
fn exhaustive(group: Group) -> Atlas {
    let subgroups: BTreeSet<Mask> = (1..=group.all())
        .step_by(2)
        .filter(|&h| members(h).all(|a| members(h).all(|b| h & (1 << group.mul(a, b)) != 0)))
        .collect();
    let mut pairs = BTreeSet::new();
    for &h in &subgroups {
        for &k in &subgroups {
            let left = |x| members(k).fold(0u16, |m, y| m | (1 << group.mul(x, y)));
            let right = |x| members(k).fold(0u16, |m, y| m | (1 << group.mul(y, x)));
            if k & h != k || members(h).any(|x| left(x) != right(x)) {
                continue;
            }
            if members(h).any(|a| {
                let mut visited = 0;
                let mut power = 0;
                while visited & (1 << power) == 0 {
                    visited |= left(power);
                    power = group.mul(power, a);
                }
                visited == h
            }) {
                pairs.insert((h, k));
            }
        }
    }
    Atlas { subgroups, pairs }
}

#[test]
fn s1_enumeration_complete() {
    fn check<S: Subject>() {
        let mut differences = Vec::new();
        for (group, subgroups, pairs) in [
            (Group::Body, 2, 3),
            (Group::Klein, 5, 11),
            (Group::Clock, 8, 23),
            (Group::D3, 6, 11),
            (Group::D6, 16, 41),
        ] {
            let expected = exhaustive(group);
            assert_eq!(
                (expected.subgroups.len(), expected.pairs.len()),
                (subgroups, pairs)
            );
            let got = S::enumerate(group);
            assert_eq!(got.subgroups, expected.subgroups, "{group:?}");
            let full = got.pairs.iter().filter(|&&(h, _)| h == group.all()).count();
            writeln!(
                std::io::stderr().lock(),
                "c10_pairs group={group:?} subgroups={} count={} expected={pairs} full={full}",
                got.subgroups.len(),
                got.pairs.len()
            )
            .unwrap();
            if got.pairs != expected.pairs {
                differences.push(format!(
                    "{group:?} missing={:?} extra={:?} count={} expected={pairs} full={full}",
                    expected.pairs.difference(&got.pairs).next(),
                    got.pairs.difference(&expected.pairs).next(),
                    got.pairs.len()
                ));
            }
        }
        assert!(
            differences.is_empty(),
            "KA-072 observed pair differences against the coset oracle {differences:?}"
        );
    }
    check::<Reference>();
}

// Columns are LH, RH, LF, RF in quarter periods. Element i+4j stands
// for omega^i kappa^j. List K by its elements, not by its order.
const PRIMARY: [(&str, &[u8], [u8; 4]); 6] = [
    ("pronk", &[0, 1, 2, 3, 4, 5, 6, 7], [0, 0, 0, 0]),
    ("pace", &[0, 1, 2, 3], [0, 2, 0, 2]),
    ("bound", &[0, 2, 4, 6], [0, 0, 2, 2]),
    ("trot", &[0, 2, 5, 7], [0, 2, 2, 0]),
    ("jump", &[0, 4], [0, 0, 1, 1]),
    ("walk", &[0, 6], [0, 2, 1, 3]),
];

fn mask(indices: &[u8]) -> Mask {
    indices.iter().fold(0, |m, &i| m | (1 << i))
}

#[test]
fn s2_primary_gaits() {
    fn check<S: Subject>() {
        let clock = Group::Clock;
        let full: BTreeSet<_> = S::enumerate(clock)
            .pairs
            .into_iter()
            .filter_map(|(h, k)| (h == clock.all()).then_some(k))
            .collect();
        assert_eq!(full.len(), 6, "whole-network kernels {full:?}");
        for (name, k, expected) in PRIMARY {
            let k = mask(k);
            assert!(full.contains(&k), "{name} K={k:#x}");
            assert_eq!(S::quarter_phases(k), Some(expected), "{name} LH RH LF RF");
        }
        assert_eq!(S::quarter_phases(mask(&[0, 2])), None);
        assert_eq!(S::quarter_phases(mask(&[0])), None);
    }
    check::<Reference>();
}

#[test]
fn s3_body_group_classes() {
    fn check<S: Subject>() {
        let body = S::enumerate(Group::Body);
        assert_eq!(body.pairs, BTreeSet::from([(1, 1), (3, 1), (3, 3)]));
        for (name, k, _) in PRIMARY {
            let [lh, rh, lf, rf] = S::quarter_phases(mask(k)).expect("phase vector");
            let lag = (rh + 4 - lh) % 4;
            assert_eq!((rf + 4 - lf) % 4, lag, "{name}");
            let pair = match lag {
                0 => (3, 3),
                2 => (3, 1),
                _ => panic!("non-involutive body mirror for {name}"),
            };
            assert!(body.pairs.contains(&pair));
            assert_eq!(
                pair,
                if matches!(name, "pace" | "trot" | "walk") {
                    (3, 1)
                } else {
                    (3, 3)
                },
                "{name}"
            );
        }
    }
    check::<Reference>();
}

fn eigen(a: Matrix, period: Ratio, delay: Ratio) -> bool {
    let x = [Ratio::zero(), delay];
    a.iter()
        .zip(x)
        .all(|(row, xi)| row[0].max(add(row[1], delay)) == add(period, xi))
}

#[test]
fn s4_trot_eigen() {
    fn check<S: Subject>() {
        let a = trot(q(3, 10));
        assert_eq!(a, [[q(1, 2), q(1, 4)], [q(3, 4), q(1, 2)]]);
        let solution = S::steady(a);
        let Steady {
            period,
            first,
            last,
        } = solution;
        writeln!(
            std::io::stderr().lock(),
            "c10_trot period={period} unit=s first={first} last={last}"
        )
        .unwrap();
        assert_eq!(
            period,
            q(1, 2),
            "KA-073 observed stride {period} s vs 1/2 s"
        );
        assert_eq!((first, last), (q(1, 4), q(1, 4)));
        assert!(eigen(a, period, first));
        assert!(!eigen(a, a[1][0], first));
        let duty = q(3, 5);
        assert_eq!(
            q(3, 10),
            q(
                period.numer() * duty.numer(),
                (period.denom() * duty.denom()).try_into().unwrap()
            )
        );
    }
    check::<Reference>();
}

#[test]
fn s4_nonunique_eigenvector() {
    fn check<S: Subject>() {
        let a = trot(q(2, 5));
        assert_eq!(a, [[q(3, 5), q(1, 4)], [q(17, 20), q(3, 5)]]);
        let solution = S::steady(a);
        assert_eq!(
            solution,
            Steady {
                period: q(3, 5),
                first: q(1, 4),
                last: q(7, 20)
            }
        );
        for i in 0..=40 {
            assert_eq!(
                eigen(a, solution.period, q(i, 40)),
                (10..=14).contains(&i),
                "delay {i}/40"
            );
        }
    }
    check::<Reference>();
}

#[test]
fn s5_twisted_shooting() {
    fn check<S: Subject>() {
        use std::f64::consts::PI;
        let initial = [[0.6, 0.8], [-0.6, -0.8]];
        let swap = |[a, b]: [[f64; 2]; 2]| [b, a];
        let target = swap(initial);
        // Shoot for the first exchange. Project the boundary defect on
        // the target tangent. For unit rotation the derivative is the dot
        // product, which must be positive to exclude the antipodal root.
        let shoot = |mut tau: f64| {
            for _ in 0..8 {
                let end = S::advance(initial, tau);
                let (mut residual, mut slope) = (0.0_f64, 0.0);
                for ([x, y], [u, v]) in target.into_iter().zip(end) {
                    residual += x * v - y * u;
                    slope += x * u + y * v;
                }
                assert!(slope > 0.0 && tau > 2.0 && tau < 4.0);
                if residual.abs() < 1e-13 {
                    return tau;
                }
                tau -= residual / slope;
            }
            panic!("half-period shooting did not converge from the exchange bracket");
        };
        let tau = shoot(2.5);
        assert!((tau - shoot(3.7)).abs() < 1e-12);
        assert!((tau - PI).abs() < 1e-12);
        let seam = S::advance(initial, tau);
        for (got, wanted) in seam.into_iter().flatten().zip(target.into_iter().flatten()) {
            assert!((got - wanted).abs() < 1e-12);
        }
        let mut error = 0.0_f64;
        for i in 0..=64 {
            let t = tau * f64::from(i) / 64.0;
            let stitched = swap(S::advance(initial, t));
            let direct = S::advance(initial, tau + t);
            let (s, c) = (PI + t).sin_cos();
            let point = [0.6 * c - 0.8 * s, 0.6 * s + 0.8 * c];
            let analytic = [point, point.map(|x| -x)];
            for ((u, v), w) in stitched
                .into_iter()
                .flatten()
                .zip(direct.into_iter().flatten())
                .zip(analytic.into_iter().flatten())
            {
                assert!(u.is_finite() && v.is_finite());
                error = error.max((u - v).abs()).max((v - w).abs());
            }
        }
        assert!(error < 1e-9, "twisted orbit error {error}");
        assert!(
            (seam[0][0] - initial[0][0]).abs() > 1.0,
            "ordinary periodic seam must fail"
        );
    }
    check::<Reference>();
}

#[test]
fn s6_hidden_transverse_instability() {
    fn check<S: Subject>() {
        // Integrate both columns in the original coordinates of the
        // section. Projecting onto Fix(K) first would discard one column.
        let column = |mut x: [f64; 2]| {
            let rhs = |[u, v]: [f64; 2]| [-v, -u];
            let step = |[u, v]: [f64; 2], [a, b]: [f64; 2], h: f64| [u + h * a, v + h * b];
            let n = 1024;
            let h = 1.0 / f64::from(n);
            for _ in 0..n {
                let k1 = rhs(x);
                let k2 = rhs(step(x, k1, h / 2.0));
                let k3 = rhs(step(x, k2, h / 2.0));
                let k4 = rhs(step(x, k3, h));
                for i in 0..2 {
                    x[i] += h * (k1[i] + 2.0 * (k2[i] + k3[i]) + k4[i]) / 6.0;
                }
            }
            x
        };
        let [a, c] = column([1.0, 0.0]);
        let [b, d] = column([0.0, 1.0]);
        assert!((a - d).abs() < 1e-12 && (b - c).abs() < 1e-12);
        assert!((a - 1.0_f64.cosh()).abs() < 1e-12);
        assert!((b + 1.0_f64.sinh()).abs() < 1e-12);
        let common = a + b;
        let opposite = a - b;
        assert!((common - (-1.0_f64).exp()).abs() < 1e-12);
        assert!((opposite - 1.0_f64.exp()).abs() < 1e-12);
        assert_eq!(
            S::stability(common, None),
            FloquetVerdict::IncompleteRestrictedToFixK,
            "Fix(K) alone omits the transverse multiplier {opposite}"
        );
        assert_eq!(
            S::stability(common, Some(opposite)),
            FloquetVerdict::Unstable
        );
        assert_eq!(
            S::stability(common, Some(common)),
            FloquetVerdict::AsymptoticallyStable
        );
    }
    check::<Reference>();
}

#[test]
fn s7_simultaneity_not_refused() {
    fn check<S: Subject>() {
        // Test each simultaneous group in the two-support reduction.
        // For pronk each support carries a full side of the bar.
        let beta = 1.0 / 3.0;
        for (name, k, _) in PRIMARY {
            let expected: &[u8] = match name {
                "trot" => &[0b1001, 0b0110],
                "bound" => &[0b0011, 0b1100],
                "pronk" => &[0b1111],
                _ => continue,
            };
            let phase = S::quarter_phases(mask(k)).unwrap();
            let events: Vec<u8> = (0..4)
                .map(|tick| {
                    phase.iter().enumerate().fold(0, |feet, (i, &at)| {
                        if at == tick { feet | (1 << i) } else { feet }
                    })
                })
                .filter(|&feet| feet != 0)
                .collect();
            assert_eq!(events, expected, "{name}");
            for feet in events {
                let speed = f64::from(feet.count_ones()) / 2.0;
                let out = S::outgoing(speed, beta).expect("simultaneous contacts");
                assert!(
                    out.iter().all(|x| x.abs() < 1e-12),
                    "{name} simultaneous touchdowns, coupled impact solve expected rest, observed {out:?}"
                );
                for first in 0..2 {
                    let ordered = ordered_impact(speed, beta, first);
                    assert!((ordered[first] - speed / 4.0).abs() < 1e-12);
                    assert!(ordered[1 - first].abs() < 1e-12);
                }
            }
        }
    }
    check::<Reference>();
}

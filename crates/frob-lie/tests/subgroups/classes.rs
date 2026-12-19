//! A rational unit quaternion need not exist for an arbitrary angle.
//! Use the rotation matrix of (s,u) divided by s² + u·u, which is
//! exactly orthogonal for every nonzero integer tuple. Row shears,
//! permutations and nonzero rational scales then preserve the span.
use super::*;
use fs_rand::{Stream, StreamKey};
use std::{collections::BTreeSet, io::Write};

fn draw(rng: &mut Stream, n: u64) -> i64 {
    1 + (rng.next_u64() % n) as i64
}

fn move_joint(mut rows: Vec<Screw>, rng: &mut Stream) -> Vec<Screw> {
    let s = draw(rng, 11);
    let u: [i64; 3] = std::array::from_fn(|_| draw(rng, 10) - 5);
    let dot = u.iter().map(|x| x * x).sum::<i64>();
    let norm = s * s + dot;
    let mut budget = Budget::default();
    let p: [Q; 3] = std::array::from_fn(|_| q(draw(rng, 11) - 6, draw(rng, 5)));
    let mut rotate = |v: &[Q]| -> [Q; 3] {
        std::array::from_fn(|i| {
            let j = (i + 1) % 3;
            let k = (i + 2) % 3;
            let a = q(s * s - dot + 2 * u[i] * u[i], norm);
            let b = q(2 * (u[i] * u[j] - s * u[k]), norm);
            let c = q(2 * (u[i] * u[k] + s * u[j]), norm);
            let x = v[i].times(&a, &mut budget).unwrap();
            let y = v[j].times(&b, &mut budget).unwrap();
            let z = v[k].times(&c, &mut budget).unwrap();
            x.plus(&y, &mut budget)
                .unwrap()
                .plus(&z, &mut budget)
                .unwrap()
        })
    };
    let mut origin = Budget::default();
    for row in &mut rows {
        let w = rotate(&row[..3]);
        let v = rotate(&row[3..]);
        row[..3].clone_from_slice(&w);
        for i in 0..3 {
            let j = (i + 1) % 3;
            let k = (i + 2) % 3;
            let a = p[j].times(&w[k], &mut origin).unwrap();
            let b = p[k].times(&w[j], &mut origin).unwrap();
            row[i + 3] = v[i]
                .plus(&a, &mut origin)
                .unwrap()
                .minus(&b, &mut origin)
                .unwrap();
        }
    }
    rows
}

fn change_basis(mut rows: Vec<Screw>, rng: &mut Stream) -> Vec<Screw> {
    let n = rows.len();
    let mut budget = Budget::default();
    for i in 0..n {
        let sign = if rng.next_u64() & 1 == 0 { 1 } else { -1 };
        let scale = q(sign * draw(rng, 5), draw(rng, 4));
        let src = rows[(i + 1) % n].clone();
        let shear = q(draw(rng, 5), draw(rng, 3));
        for (value, x) in rows[i].iter_mut().zip(src) {
            *value = value.times(&scale, &mut budget).unwrap();
            if n > 1 {
                *value = value
                    .plus(&x.times(&shear, &mut budget).unwrap(), &mut budget)
                    .unwrap();
            }
        }
        let j = (rng.next_u64() % n as u64) as usize;
        rows.swap(i, j);
    }
    rows
}

fn battery(cases: u32) {
    let seed = std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse().unwrap());
    let mut digests = BTreeSet::new();
    for (number, (class, input)) in fixtures().into_iter().enumerate() {
        let reference = subgroup(input.clone());
        assert!(digests.insert(reference.digest));
        for i in 0..cases {
            let mut rng = StreamKey {
                seed,
                kernel: (247 << 16) | number as u32,
                tile: i,
            }
            .stream();
            let moved = move_joint(input.clone(), &mut rng);
            let rewritten = change_basis(moved.clone(), &mut rng);
            let result = classify(&ScrewBasis::new(rewritten.clone()));
            assert!(
                matches!(result, Ok(JointVerdict::Subgroup(_))),
                "seed={seed} case={i} expected={class:?} basis={rewritten:?} result={result:?}"
            );
            let verdict = result.unwrap();
            let group = verdict.generated_subgroup();
            assert_eq!(
                group.class, class,
                "seed={seed} case={i} basis={rewritten:?}"
            );
            assert_eq!(group.digest, reference.digest, "seed={seed} case={i}");
            // Frame identity should also agree with a second exact
            // reduction in the same frame, before changing the basis.
            let placed = subgroup(moved);
            assert_eq!(group.reduced, placed.reduced, "seed={seed} case={i}");
            assert_eq!(
                group.normal_form, placed.normal_form,
                "seed={seed} case={i}"
            );
            assert_eq!(
                group.frame_digest, placed.frame_digest,
                "seed={seed} case={i}"
            );
        }
        writeln!(
            std::io::stdout().lock(),
            "marrow_joint class={} seed={seed} instances={cases} errors=0 digest={}",
            class.label(),
            reference.digest.to_hex()
        )
        .expect("record class coverage");
    }
    assert_eq!(digests.len(), 12);
}

#[test]
fn herve_twelve_classes_conjugated() {
    battery(3);
}

#[test]
#[ignore = "full BD-046 exact campaign via marrow_laws.sh --suite subgroups"]
fn herve_twelve_classes_thousand_each() {
    battery(1000);
}

#[test]
fn digest_invariant_under_rewriting() {
    let a = subgroup(vec![axis(2)]);
    let mut displaced = axis(2);
    displaced[4] = (-1).into();
    let b = subgroup(vec![displaced.clone()]);
    let mut budget = Budget::default();
    let c = subgroup(vec![
        displaced.map(|x| x.times(&q(-7, 4), &mut budget).unwrap()),
    ]);
    assert_eq!(a.digest, b.digest);
    assert_ne!(a.frame_digest, b.frame_digest);
    assert_eq!(b.frame_digest, c.frame_digest);
    assert_eq!(b.normal_form, c.normal_form);
    assert_eq!(
        b.normal_form,
        NormalForm::Axis {
            direction: [0, 0, 1].map(Q::from),
            point: [1, 0, 0].map(Q::from)
        }
    );
    let pitch = |n| {
        let mut row = axis(2);
        row[5] = q(n, 1_000_000_000);
        subgroup(vec![row]).digest
    };
    assert_ne!(pitch(1), pitch(-1));
    assert_ne!(pitch(1), a.digest);
}

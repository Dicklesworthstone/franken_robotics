#![forbid(unsafe_code)]
#![cfg(feature = "testkit")]

use frob_algebra::{
    SignedPermOp,
    blocks::{
        Presentation,
        testkit::{PAIRS, SignedChallenges},
    },
    irreps::{Characters, Group, Projector, RationalMatrix},
};
use std::io::{self, Write};

fn seed() -> u64 {
    std::env::var("FROB_TEST_SEED").map_or(0, |v| v.parse().unwrap())
}

fn laws(g: &Group, t: &Characters<'_>, action: &[SignedPermOp]) {
    let dim = g.validate_action(action).unwrap();
    // Check the complete table independently of the generator-edge check.
    for (x, row) in g.table().iter().enumerate() {
        let a = &action[x];
        for (b, &k) in action.iter().zip(row) {
            let ab = &action[usize::from(k)];
            for (i, &j) in b.perm.iter().enumerate() {
                assert_eq!(
                    (ab.perm[i], ab.signs[i]),
                    (a.perm[j], a.signs[j] * b.signs[i])
                );
            }
        }
    }
    let mult = t.multiplicities(action).unwrap();
    let mut ps = vec![];
    let mut total = 0;
    for (i, (row, &m)) in t.rows().iter().zip(&mult).enumerate() {
        let p = t.projector(action, i).unwrap();
        assert_eq!(p.rank().unwrap(), m * row.degree);
        total += m * row.degree;
        for (op, &k) in action.iter().zip(g.class_map()) {
            assert!(p.commutes_with(op).unwrap());
            let got = p.trace_numerator(op).unwrap();
            let want = &row.values[k];
            let scale = (m * g.order()) as i64;
            assert_eq!(want.order(), got.order());
            if scale == 0 {
                assert_eq!(got.integer(), Some(0));
            } else {
                assert_eq!(got.coefficients().len(), want.coefficients().len());
                assert!(
                    got.coefficients()
                        .iter()
                        .zip(want.coefficients())
                        .all(|(&v, &w)| v == scale * w)
                );
            }
        }
        assert!(p.product_is(&p, Some(&p)).unwrap());
        for old in &ps {
            assert!(p.product_is(old, None).unwrap());
            assert!(old.product_is(&p, None).unwrap());
        }
        ps.push(p);
    }
    assert_eq!(total, dim);
    assert!(Projector::partition(&ps).unwrap());
}

#[test]
fn representations_law_exact() {
    let seed = seed();
    let mut n = 0;
    for shape in Presentation::gate_set() {
        let cases = SignedChallenges::new(shape, seed).unwrap();
        let g = cases.group();
        let t = g.characters().unwrap();
        for k in 0..PAIRS {
            let ab = cases.pair(k).unwrap();
            laws(g, &t, &ab.input);
            let ranks = t.count(&ab.input, &ab.output).unwrap();
            assert_eq!(
                ranks.free_parameters, ranks.reynolds_rank,
                "{shape:?} seed={seed} index={k}"
            );
            n += 1;
        }
        writeln!(
            io::stdout().lock(),
            "representation_law group={shape:?} seed={seed} cases={PAIRS} peak_bits={}",
            t.peak_coefficient_bits()
        )
        .unwrap();
    }
    assert_eq!(n, 4900);
}

#[test]
fn reynolds_idempotent_and_equivariant() {
    let seed = seed();
    let mut count = 0;
    for shape in Presentation::gate_set() {
        let cases = SignedChallenges::new(shape, seed).unwrap();
        let g = cases.group();
        for k in 0..PAIRS {
            let pair = cases.pair(k).unwrap();
            let (input, output) = (&pair.input, &pair.output);
            let (rows, cols) = (output[0].perm.len(), input[0].perm.len());
            // Ten independently addressed rational matrices per Hom space.
            for trial in 0..10 {
                let mut bytes = Vec::with_capacity(rows * cols + 1);
                for page in 0..=(rows * cols) / 32 {
                    let key = format!("frob.reynolds/1/{shape:?}/{seed}/{k}/{trial}/{page}");
                    bytes.extend_from_slice(frob_core::id::hash_blob(key.as_bytes()).as_bytes());
                }
                let den = i64::from(bytes[rows * cols]) + 1;
                let w = RationalMatrix::new(
                    rows,
                    cols,
                    bytes[..rows * cols]
                        .iter()
                        .map(|&v| i64::from(v) - 128)
                        .collect(),
                    den,
                )
                .unwrap();
                let p = g.reynolds(input, output, &w).unwrap();
                assert_eq!(
                    g.reynolds(input, output, &p).unwrap(),
                    p,
                    "{shape:?} {k} {trial}"
                );
                let v = p.numerators();
                for (a, b) in input.iter().zip(output) {
                    for (i, &dest) in b.perm.iter().enumerate() {
                        for (j, &src) in a.perm.iter().enumerate() {
                            assert_eq!(
                                v[dest * cols + src],
                                i64::from(a.signs[j] * b.signs[i]) * v[i * cols + j]
                            );
                        }
                    }
                }
                count += 1;
            }
        }
    }
    assert_eq!(count, 49000);
    writeln!(
        io::stdout().lock(),
        "reynolds_exact groups=49 matrices={count} seed={seed}"
    )
    .unwrap();
}

#[test]
fn projector_missing_conjugate_is_caught() {
    for n in 1..=12 {
        let g = Group::family(Presentation::Cyclic(n)).unwrap();
        let t = g.characters().unwrap();
        for j in 0..n {
            let p = t.projector(g.elements(), j).unwrap();
            assert!(p.fixes_fourier_mode(j).unwrap());
            for k in 0..n {
                let v = &t.rows()[j].values[g.classes()[g.class_map()[k]].inverse];
                assert_eq!(p.numerator(k, 0), Some(v));
            }
            if j * 2 % n == 0 {
                continue;
            }
            let wrong = t.projector_without_conjugate(g.elements(), j).unwrap();
            assert!(wrong.product_is(&wrong, Some(&wrong)).unwrap());
            assert!(!wrong.fixes_fourier_mode(j).unwrap());
            assert!(wrong.fixes_fourier_mode(n - j).unwrap());
            assert_ne!(wrong.numerator(1, 0), p.numerator(1, 0));
            assert_ne!(
                wrong.trace_numerator(&g.elements()[1]).unwrap(),
                p.trace_numerator(&g.elements()[1]).unwrap()
            );
        }
    }
}

#[test]
fn mixed_sign_composition_is_checked_at_the_permuted_index() {
    let g = Group::family(Presentation::Cyclic(3)).unwrap();
    let a = SignedPermOp::new(vec![1, 2, 0], vec![1, -1, -1]).unwrap();
    let mut action = g.extend(&[a]).unwrap();
    assert_eq!(action[2].signs, [-1, 1, -1]);
    // Applying both signs at the source would square each sign to +1.
    action[2].signs.fill(1);
    assert!(g.validate_action(&action).is_err());
}

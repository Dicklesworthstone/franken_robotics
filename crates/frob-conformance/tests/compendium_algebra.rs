//! Production algebra against Appendix D.5. The rational oracle stays in
//! the conformance crate and never depends on a production representation.
#![forbid(unsafe_code)]

use frob_algebra::{
    blocks::Presentation,
    irreps::{Group, Projector, RationalMatrix},
};
use frob_conformance::compendium::{
    d5::{self, MatQ},
    rat::{Rat, r, ri},
};

fn rational(p: &RationalMatrix) -> MatQ {
    MatQ::from_rows(
        p.numerators()
            .chunks_exact(p.shape().1)
            .map(|row| row.iter().map(|&v| r(v, p.denominator())).collect())
            .collect(),
    )
}

fn matrix(p: &Projector) -> MatQ {
    let n = p.dimension();
    let mut out = MatQ::zero(n, n);
    for (i, row) in out.data.iter_mut().enumerate() {
        for (j, x) in row.iter_mut().enumerate() {
            if let Some(v) = p.numerator(i, j) {
                *x = r(
                    v.integer().expect("rational character"),
                    p.denominator() as i64,
                );
            }
        }
    }
    out
}

fn projectors(presentation: Presentation, reference: &d5::FiniteGroup, rows: &[(usize, Vec<Rat>)]) {
    let g = Group::family(presentation).unwrap();
    let table = g.characters().unwrap();
    let rho: Vec<_> = reference.elements.iter().map(|x| x.perm_matrix()).collect();
    assert_eq!(g.order(), reference.order());
    assert_eq!(table.rows().len(), rows.len());
    // Match by actual permutation. The two enumerators need not visit
    // the same generator words or conjugacy classes in the same order.
    let ids: Vec<_> = reference
        .elements
        .iter()
        .map(|op| {
            g.elements()
                .iter()
                .position(|x| x.perm == op.images && x.signs.iter().all(|&s| s == 1))
                .unwrap()
        })
        .collect();
    for (a, (degree, chi)) in rows.iter().enumerate() {
        let matches: Vec<_> = table
            .rows()
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.degree == *degree
                    && ids
                        .iter()
                        .zip(chi)
                        .all(|(&id, v)| ri(row.values[g.class_map()[id]].integer().unwrap()) == *v)
            })
            .collect();
        assert_eq!(matches.len(), 1);
        for (b, (_, other)) in rows.iter().enumerate() {
            let target = if a == b { reference.order() as i64 } else { 0 };
            assert_eq!(
                d5::character_orthogonality_sum(reference, chi, other),
                ri(target)
            );
        }
        let p = matrix(&table.projector(g.elements(), matches[0].0).unwrap());
        assert_eq!(p, d5::isotypic_projector(reference, &rho, chi, *degree));
        assert_eq!(p.mul(&p), p);
        if presentation == Presentation::Cyclic(2) {
            let s = if chi[1] == ri(1) { 1 } else { -1 };
            assert_eq!(p, MatQ::from_ints(&[&[1, s], &[s, 1]]).scale(&r(1, 2)));
        }
        if *degree == 2 {
            let missing = d5::isotypic_projector_omit_degree(reference, &rho, chi);
            assert_eq!(missing.scale(&ri(2)), p);
            assert_ne!(missing.mul(&missing), missing);
        }
    }
}

#[test]
fn compendium_d5_cross_check() {
    let c2 = d5::group_c2();
    let d3 = d5::group_d3();
    projectors(
        Presentation::Cyclic(2),
        &c2,
        &[(1, vec![ri(1), ri(1)]), (1, vec![ri(1), ri(-1)])],
    );
    let chars: Vec<_> = d5::d3_irreducible_characters(&d3)
        .into_iter()
        .map(|(_, d, row)| (d, row))
        .collect();
    assert_eq!(chars.iter().filter(|(d, _)| *d == 2).count(), 1);
    projectors(Presentation::Dihedral(3), &d3, &chars);

    let swap = Group::family(Presentation::Cyclic(2)).unwrap();
    let cycle = Group::family(Presentation::Cyclic(3)).unwrap();
    let pair: Vec<_> = c2.elements.iter().map(|x| x.perm_matrix()).collect();
    let plane = d5::c3_lattice_representation();
    // The A2 basis e0-e1,e1-e2 embeds the exact integer action M in
    // a signed permutation. The chosen left inverse needs no division.
    let basis = MatQ::from_ints(&[&[1, 0], &[-1, 1], &[0, -1]]);
    let left = MatQ::from_ints(&[&[1, 0, 0], &[1, 1, 0]]);
    assert_eq!(left.mul(&basis), MatQ::eye(2));
    let generator = d5::group_c3().elements[1].perm_matrix();
    assert_eq!(generator.mul(&basis), basis.mul(&plane[1]));
    let seed = std::env::var("FROB_TEST_SEED").map_or(0, |v| v.parse::<u64>().unwrap());
    let mut inverse_catches = 0;
    for index in 0..100 {
        let key = format!("compendium-d5/{seed}/{index}");
        let digest = frob_core::id::hash_blob(key.as_bytes());
        let bytes = digest.as_bytes();
        let [a, b, c, d] = std::array::from_fn(|i| i64::from(bytes[i]) - 128);
        let den = 1 + i64::from(bytes[4]);
        let w = RationalMatrix::new(2, 2, vec![a, b, c, d], den).unwrap();
        let q = rational(&w);
        let p = rational(&swap.reynolds(swap.elements(), swap.elements(), &w).unwrap());
        assert_eq!(p, d5::reynolds_project(&pair, &pair, &q));
        assert_eq!(
            p,
            MatQ::from_ints(&[&[a + d, b + c], &[b + c, a + d]]).scale(&r(1, 2 * den))
        );
        let lift = RationalMatrix::new(
            3,
            3,
            vec![a + b, b, 0, c + d - a - b, d - b, 0, -c - d, -d, 0],
            den,
        )
        .unwrap();
        assert_eq!(rational(&lift), basis.mul(&q).mul(&left));
        let ambient = cycle
            .reynolds(cycle.elements(), cycle.elements(), &lift)
            .unwrap();
        let actual = left.mul(&rational(&ambient)).mul(&basis);
        assert_eq!(
            actual,
            d5::reynolds_project(&plane, &plane, &q),
            "seed={seed} index={index}"
        );
        assert_eq!(
            actual,
            d5::c3_commutant_lattice_matrix(&actual.data[0][0], &actual.data[1][0])
        );
        let wrong = d5::reynolds_project_no_inverse(&plane, &plane, &q);
        if !d5::is_equivariant_matrix(&plane, &plane, &wrong) {
            assert_ne!(actual, wrong);
            inverse_catches += 1;
        }
    }
    assert!(
        inverse_catches > 0,
        "the C3 inverse control must be exercised"
    );
}

/// Each output combines two sorted lookup tables by min or max. The
/// construction guarantees monotonicity independently of either solver.
#[test]
fn oracle_cross_check_d5_kleene() {
    use frob_algebra::order::{Chain, IterationError, Outcome, ProductN, kleene};
    use frob_core::testkit::prop::{Gen, base_seed};

    let env = std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse().unwrap());
    let seed = base_seed("frob-conformance", "oracle_cross_check_d5_kleene", env);
    for case in 0..1000 {
        let mut rng = Gen::new(seed, case);
        let n = (case % 4 + 1) as usize;
        let heights: Vec<_> = (0..n).map(|_| rng.u64_range(0, 1, 8) as usize).collect();
        let mut table = |top: usize| {
            let axis = rng.u64_range(1, 0, n as u64 - 1) as usize;
            let mut values: Vec<_> = (0..=heights[axis])
                .map(|_| rng.u64_range(2, 0, top as u64) as usize)
                .collect();
            values.sort_unstable();
            (axis, values)
        };
        let rows: Vec<_> = heights.iter().map(|&h| (table(h), table(h))).collect();
        let choose_max: Vec<_> = (0..n).map(|_| rng.u64_range(3, 0, 1) == 1).collect();
        let map = |x: &[usize]| -> Vec<usize> {
            rows.iter()
                .zip(&choose_max)
                .map(|(((i, a), (j, b)), &hi)| {
                    let (u, v) = (a[x[*i]], b[x[*j]]);
                    if hi { u.max(v) } else { u.min(v) }
                })
                .collect()
        };
        let expected = d5::brute_force_lfp_chain_product(&heights, map).unwrap();
        let height: usize = heights.iter().sum();
        let mut trace = vec![vec![0; n]];
        let outcome = kleene(
            |x| {
                let next = map(x);
                assert_eq!(trace.last(), Some(x), "seed={seed} case={case}");
                assert!(
                    x.iter().zip(&next).all(|(a, b)| a <= b),
                    "seed={seed} case={case} step={} {x:?} -> {next:?}",
                    trace.len() - 1
                );
                trace.push(next.clone());
                next
            },
            &ProductN(vec![Chain(0); n]),
            &heights,
            height + 1,
        )
        .unwrap();
        let Outcome::FixedPoint { value, iterations } = outcome else {
            panic!("seed={seed} case={case} heights={heights:?} trace={trace:?}")
        };
        assert!(iterations <= height, "seed={seed} case={case}");
        assert_eq!(trace.len(), iterations + 2);
        assert_eq!(trace[iterations], trace[iterations + 1]);
        assert_eq!(value, expected, "seed={seed} case={case} trace={trace:?}");
    }

    let flip = |x: &[usize]| vec![1 - x[0]];
    assert_eq!(d5::brute_force_lfp_chain_product(&[1], flip), None);
    assert_eq!(
        kleene(|x| flip(x), &ProductN(vec![Chain(0)]), &vec![1], 2),
        Err(IterationError::NotAscending {
            k: 1,
            x_k: vec![1],
            x_k1: vec![0]
        })
    );
}

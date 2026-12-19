#![forbid(unsafe_code)]

//! Independent small witnesses for the class calculus and tensor counts.
use frob_algebra::{
    SignedPermOp,
    blocks::Presentation::{self, *},
    group::quad::{Cohort, observations},
    irreps::{Error, Group, Projector, RationalMatrix, Space},
};

#[test]
fn character_table_matches_gate_presentations() {
    let mut tested = 0;
    for p in Presentation::gate_set() {
        let g = Group::family(p).unwrap();
        assert_eq!(g.order(), p.order().unwrap());
        let nclass = match p {
            Cyclic(n) => n,
            CyclicTimesC2(n) => 2 * n,
            Dihedral(n) | DihedralTimesC2(n) => {
                let r = if n % 2 == 0 { n / 2 + 3 } else { (n + 3) / 2 };
                if matches!(p, DihedralTimesC2(_)) {
                    2 * r
                } else {
                    r
                }
            }
            Symmetric4 => 5,
            Quaternion8 => unreachable!(),
        };
        assert_eq!(g.classes().len(), nclass);
        let table = g.characters().unwrap_or_else(|err| panic!("{p:?}: {err}"));
        assert_eq!(table.rows().len(), nclass);
        let reg = g.regular(1).unwrap();
        let degrees: Vec<_> = table.rows().iter().map(|c| c.degree).collect();
        assert_eq!(table.multiplicities(&reg).unwrap(), degrees);
        assert_eq!(table.count(&reg, &reg).unwrap().free_parameters, g.order());
        let ms = table.multiplicities(g.elements()).unwrap();
        let mut ps = Vec::new();
        for (row, chi) in table.rows().iter().enumerate() {
            let proj = table.projector(g.elements(), row).unwrap();
            assert_eq!(proj.rank().unwrap(), ms[row] * chi.degree);
            assert!(proj.product_is(&proj, Some(&proj)).unwrap());
            for prior in &ps {
                assert!(proj.product_is(prior, None).unwrap());
                assert!(prior.product_is(&proj, None).unwrap());
            }
            for (i, op) in g.elements().iter().enumerate() {
                let got = proj.trace_numerator(op).unwrap();
                let expected = &chi.values[g.class_map()[i]];
                for k in 0..g.exponent() {
                    let want = expected.coefficients().get(k).copied().unwrap_or(0);
                    assert_eq!(
                        got.coefficients().get(k).copied().unwrap_or(0),
                        want * (ms[row] * g.order()) as i64,
                        "{p:?}, {i}, {row}"
                    );
                }
            }
            ps.push(proj);
        }
        assert!(Projector::partition(&ps).unwrap());
        let c = table.rows().iter().filter(|r| r.indicator == 0).count();
        let pairs = match p {
            Cyclic(n) => (n - 1) / 2,
            CyclicTimesC2(n) => 2 * ((n - 1) / 2),
            _ => 0,
        };
        assert_eq!(c, pairs * 2);
        assert!(table.rows().iter().all(|r| r.indicator >= 0));
        tested += 1;
    }
    assert_eq!(tested, 49);
}

#[test]
fn peak_bits_include_the_requested_decomposition_and_projector_traces() {
    let g = Group::family(Cyclic(2)).unwrap();
    let regular = g.regular(512).unwrap();
    let chars = g.characters().unwrap();
    assert_eq!(chars.splitting_prime(), 3);
    assert!(chars.peak_coefficient_bits() < 11);
    assert_eq!(chars.multiplicities(&regular).unwrap(), [512, 512]);
    // The unscaled trace reaches 1024 before division by |C2|.
    assert_eq!(chars.peak_coefficient_bits(), 11);
    let fresh = g.characters().unwrap();
    let p = fresh.projector(&regular, 0).unwrap();
    assert!(fresh.peak_coefficient_bits() < 11);
    assert_eq!(p.rank().unwrap(), 512);
    assert_eq!(fresh.peak_coefficient_bits(), 11);
    assert_eq!(p, chars.projector(&regular, 0).unwrap());
    assert!(g.characters().unwrap().peak_coefficient_bits() < 11);
}

#[test]
fn s4_character_labels_include_both_degree_three_rows() {
    let g = Group::family(Symmetric4).unwrap();
    let sizes: Vec<_> = g.classes().iter().map(|c| c.members.len()).collect();
    // Canonical element order then class size puts (12)(34) before (12).
    assert_eq!(sizes, [1, 3, 6, 8, 6]);
    let mut rows: Vec<Vec<_>> = g
        .characters()
        .unwrap()
        .rows()
        .iter()
        .map(|r| r.values.iter().map(|v| v.integer().unwrap()).collect())
        .collect();
    rows.sort();
    assert_eq!(
        rows,
        [
            [1, 1, -1, 1, -1],
            [1, 1, 1, 1, 1],
            [2, 2, 0, -1, 0],
            [3, -1, -1, 0, 1],
            [3, -1, 1, 0, -1],
        ]
    );
}

#[test]
fn frobenius_schur_indicators_and_size_controls() {
    let g = Group::family(Quaternion8).unwrap();
    let t = g.characters().unwrap();
    let chi = t.rows().iter().position(|r| r.degree == 2).unwrap();
    assert_eq!(t.rows()[chi].indicator, -1);
    let mut lhs = 0;
    for &k in g.class_map() {
        // Wrong formula sum chi(g)^2 returns +1 here.
        lhs += t.rows()[chi].values[k].integer().unwrap().pow(2);
    }
    assert_eq!(lhs, 8);
    let reg = g.regular(1).unwrap();
    assert!(matches!(
        t.count(&reg, &reg),
        Err(Error::Quaternionic {
            order: 8,
            degree: 2,
            indicator: -1,
            ..
        })
    ));
    let perm = |x| SignedPermOp::new(x, vec![1; 6]).unwrap();
    let s6 = Group::generated(&[perm(vec![1, 0, 2, 3, 4, 5]), perm(vec![1, 2, 3, 4, 5, 0])]);
    assert!(matches!(s6, Err(Error::Unsupported { order: 257, .. })));
    assert!(matches!(
        Group::family(Cyclic(13)),
        Err(Error::Unsupported { order: 13, .. })
    ));
    assert!(matches!(
        g.regular(129),
        Err(Error::Budget {
            bits: 11,
            limit: 10,
            ..
        })
    ));
    assert!(g.regular(usize::MAX).is_err());
    assert!(g.regular(0).is_err());
    let mut malformed = g.elements().to_vec();
    malformed[3].perm[1] = usize::MAX;
    assert!(g.validate_action(&malformed).is_err());
    let c3 = Group::family(Cyclic(3)).unwrap();
    assert!(
        c3.extend(&[SignedPermOp::new(vec![0], vec![-1]).unwrap()])
            .is_err()
    );
}

#[test]
fn irreps_named_counts_and_conjugate_pair_controls() {
    for (p, name, free, unconstrained, bias, real, complex) in [
        (Cyclic(3), "permutation:3", 3, 9, 1, 1, 1),
        (Dihedral(3), "permutation:3", 2, 9, 1, 2, 0),
        (Cyclic(5), "permutation:5", 5, 25, 1, 1, 2),
        (Dihedral(6), "permutation:6", 4, 36, 1, 4, 0),
        (Cyclic(6), "permutation:6", 6, 36, 1, 2, 2),
        (CyclicTimesC2(2), "permutation:4", 4, 16, 1, 4, 0),
        (CyclicTimesC2(2), "regular*64", 16384, 65536, 64, 4, 0),
    ] {
        let g = Group::family(p).unwrap();
        let ops = name.parse::<Space>().unwrap().resolve(&g).unwrap();
        let table = g.characters().unwrap();
        let result = table.count(&ops, &ops).unwrap();
        assert_eq!(
            (
                result.free_parameters,
                result.unconstrained_parameters,
                result.bias_parameters,
                result.reynolds_rank
            ),
            (free, unconstrained, bias, free)
        );
        assert_eq!(result.input, result.output);
        assert_eq!(result.input.len(), real + complex);
        assert_eq!(
            result.input.iter().filter(|r| r.complex_pair()).count(),
            complex
        );
        if p == Cyclic(3) {
            assert_eq!(result.input.len(), 2);
            assert_ne!(result.input.len(), free);
        }
        if p == Cyclic(5) {
            let doubled: usize = result
                .input
                .iter()
                .map(|r| {
                    if r.complex_pair() {
                        2 * (2 * r.multiplicity).pow(2)
                    } else {
                        r.multiplicity.pow(2)
                    }
                })
                .sum();
            assert_eq!(doubled, 17);
            assert_ne!(doubled, result.reynolds_rank);
        }
    }
}

#[test]
fn redundant_generators_must_respect_their_defining_words() {
    let id = SignedPermOp::identity(2);
    let swap = SignedPermOp::new(vec![1, 0], vec![1, 1]).unwrap();
    let g = Group::generated(&[swap.clone(), swap.clone()]).unwrap();
    assert!(g.extend(&[swap.clone(), id.clone()]).is_err());
    assert_eq!(
        g.extend(&[swap.clone(), swap.clone()]).unwrap(),
        g.elements()
    );
    let identity = Group::generated(std::slice::from_ref(&id)).unwrap();
    let minus = SignedPermOp::new(vec![0, 1], vec![-1, -1]).unwrap();
    assert!(identity.extend(&[minus]).is_err());
    assert_eq!(
        identity.extend(std::slice::from_ref(&id)).unwrap(),
        identity.elements()
    );
    let with_identity = Group::generated(&[swap.clone(), id.clone()]).unwrap();
    assert!(with_identity.extend(&[id, swap]).is_err());
}

#[test]
fn fixed_subspace_dimensions() {
    let g = Group::family(Cyclic(2)).unwrap();
    let natural = g.elements();
    assert_eq!(g.fixed_subspace(natural, &[1]).unwrap(), [vec![1, 1]]);
    assert_eq!(g.fixed_subspace(natural, &[]).unwrap().len(), 2);
    assert!(g.fixed_subspace(natural, &[2]).is_err());
    let flip = g
        .extend(&[SignedPermOp::new(vec![0], vec![-1]).unwrap()])
        .unwrap();
    assert!(g.fixed_subspace(&flip, &[1]).unwrap().is_empty());
    let a = g.characters().unwrap().count(natural, &flip).unwrap();
    assert_eq!((a.free_parameters, a.bias_parameters), (1, 0));
}

#[test]
fn exact_reynolds_cancels_inconsistent_stabilizers() {
    let g = Group::family(Cyclic(2)).unwrap();
    let input = vec![SignedPermOp::identity(1); 2];
    let output = g
        .extend(&[SignedPermOp::new(vec![1, 0, 2], vec![-1, -1, -1]).unwrap()])
        .unwrap();
    let w = RationalMatrix::new(3, 1, vec![3, -2, 4], 7).unwrap();
    let y = g.reynolds(&input, &output, &w).unwrap();
    assert_eq!(y, RationalMatrix::new(3, 1, vec![5, -5, 0], 14).unwrap());
    assert_eq!(g.reynolds(&input, &output, &y).unwrap(), y);
    let huge = RationalMatrix::new(3, 1, vec![i64::MAX, -2, 3], 1).unwrap();
    assert!(matches!(
        g.reynolds(&input, &output, &huge),
        Err(Error::Budget { .. })
    ));
}

#[test]
fn observed_group_drives_counts_and_bias() {
    for (cohort, order) in [
        (Cohort::Symmetric, 4),
        (Cohort::FrontLidar, 2),
        (Cohort::PayloadLeft, 1),
    ] {
        let obs = observations(cohort).unwrap();
        let (g, a, b) = Group::observations(&obs).unwrap();
        assert_eq!(g.order(), order);
        let got = g.characters().unwrap().count(&a, &b).unwrap();
        assert_eq!(got.unconstrained_parameters, 120);
        assert_eq!(got.free_parameters, 120 / order);
        assert_eq!(got.bias_parameters, 8 / order);
        #[cfg(feature = "frontier-blocks")]
        {
            let inputs = obs
                .elements()
                .elements()
                .iter()
                .map(|&j| obs.channels(j).unwrap().0.clone())
                .collect::<Vec<_>>();
            let outputs = obs
                .elements()
                .elements()
                .iter()
                .map(|&j| obs.channels(j).unwrap().1.clone())
                .collect::<Vec<_>>();
            let layer = frob_algebra::EquivariantLinear::new(&obs, &inputs, &outputs).unwrap();
            assert_eq!(got.free_parameters, layer.parameter_count());
            assert_eq!(got.bias_parameters, layer.bias_count());
            assert_eq!(got.reynolds_rank, layer.audit().reynolds_rank);
            use std::io::{self, Write};
            writeln!(
                io::stdout().lock(),
                "quad_channel_count name={} order={order} weights={} rank={} bias={}",
                cohort.name(),
                layer.parameter_count(),
                layer.audit().reynolds_rank,
                layer.bias_count()
            )
            .unwrap();
        }
    }
}

#[cfg(feature = "testkit")]
#[test]
fn missing_conjugate_keeps_rank_but_fails_restriction_character() {
    for n in [3, 5, 7] {
        let g = Group::family(Cyclic(n)).unwrap();
        let t = g.characters().unwrap();
        let p = t.projector(g.elements(), 1).unwrap();
        let bad = t.projector_without_conjugate(g.elements(), 1).unwrap();
        assert!(bad.product_is(&bad, Some(&bad)).unwrap());
        assert_eq!(bad.rank().unwrap(), 1);
        assert_eq!(bad, t.projector(g.elements(), n - 1).unwrap());
        assert!(bad.product_is(&p, None).unwrap());
        assert_ne!(
            bad.trace_numerator(&g.elements()[1]).unwrap(),
            p.trace_numerator(&g.elements()[1]).unwrap()
        );
    }
}

#![cfg(feature = "frontier-blocks")]
#![forbid(unsafe_code)]

use frob_algebra::blocks::{Presentation, SchurType, reynolds_layer};
use frob_algebra::group::context::{
    Anchor, BodyLayout, Channel, Direction, Joint, Module, ObsGroup, Observation, Placement,
};
use frob_algebra::{
    AlgebraError, DenseMatrix, EquivariantLinear, FiniteGroup, LayerCache, SignedPermOp, regular,
};
use frob_core::{id::hash_blob, m1_contracts::ModelId};
use std::sync::Arc;

fn observed(n: usize, period: usize, model: &[u8], reverse: bool, lidar: bool) -> ObsGroup {
    // A period-three surface pattern on nine sites keeps rotations
    // 0,3,6 but no reflection. All sites are identical mechanically.
    let model = ModelId::from_canonical_bytes(model);
    let sites = (0..n)
        .map(|index| Module {
            at: Anchor::Spoke {
                index,
                radius_um: 100_000,
                z_um: 0,
            },
            card: hash_blob(b"hinge module"),
            joints: vec![Joint {
                axis: Direction { axis: 0, sign: 1 },
                limits: [-1000, 1000],
                gear: 1,
                motor_direction: 1,
                actuator_card: hash_blob(b"servo"),
            }],
        })
        .collect();
    let body = BodyLayout {
        model: model.clone(),
        candidates: FiniteGroup::Dn(n),
        chassis_moments: [7, 7, 8],
        sites,
    };
    let mut sensors: Vec<_> = (0..n).map(Channel::Velocity).collect();
    if reverse {
        sensors.reverse();
    }
    let calibration = if lidar {
        vec![Placement {
            at: Anchor::Spoke {
                index: 0,
                radius_um: 125_000,
                z_um: 0,
            },
            facing: None,
            card: hash_blob(b"forward range"),
        }]
    } else {
        Vec::new()
    };
    let obs = Observation {
        model,
        sensors,
        actuators: (0..n).collect(),
        calibration: Some(calibration),
        soles: Some((0..n).map(|i| hash_blob(&[(i % period) as u8])).collect()),
        payload: Some(vec![]),
        task: Some(vec![]),
    };
    body.discover().unwrap().observe(obs).unwrap()
}

fn group(n: usize) -> ObsGroup {
    observed(n, 1, b"blind", false, false)
}

fn sites(n: usize) -> Vec<SignedPermOp> {
    (0..2 * n)
        .map(|g| {
            SignedPermOp::new(
                (0..n)
                    .map(|j| (g + if g < n { j } else { n - j }) % n)
                    .collect(),
                vec![1; n],
            )
            .unwrap()
        })
        .collect()
}

fn samples(dim: usize, mut seed: u64) -> Vec<f64> {
    (0..dim)
        .map(|_| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            f64::from((seed >> 32) as i32) / 2147483648.
        })
        .collect()
}

fn near(x: &[f64], y: &[f64]) {
    assert_eq!(x.len(), y.len());
    for (&a, &b) in x.iter().zip(y) {
        assert!(
            (a - b).abs() <= 64. * f64::EPSILON * a.abs().max(b.abs()).max(1.),
            "got {a}, expected {b}"
        );
    }
}

fn compare(a: &DenseMatrix, b: &DenseMatrix) {
    assert_eq!((a.rows(), a.cols()), (b.rows(), b.cols()));
    for i in 0..a.rows() {
        for j in 0..a.cols() {
            near(&[a.get(i, j)], &[b.get(i, j)]);
        }
    }
}

#[test]
fn c3_antisymmetric_circulant_representable() {
    let c3 = observed(9, 3, b"striped", false, false);
    assert_eq!(c3.elements().elements(), &[0, 3, 6]);
    let op = regular(&c3, 1).unwrap();
    let layer = EquivariantLinear::new(&c3, &op, &op).unwrap();
    let skew =
        DenseMatrix::from_row_major(3, 3, vec![0., 1., -1., -1., 0., 1., 1., -1., 0.]).unwrap();
    let w = layer.transpose(&skew).unwrap();
    assert_eq!(w.len(), 3);
    assert_eq!(layer.audit().blocks[1].kind, SchurType::Complex);
    near(&w[..2], &[0., 0.]);
    near(&[w[2].abs()], &[6f64.sqrt()]);
    compare(&layer.expand(&w).unwrap(), &skew);
    // CX-122: a real-only implementation deletes the skew direction.
    compare(
        &layer.expand(&[w[0], w[1], 0.]).unwrap(),
        &DenseMatrix::zeros(3, 3),
    );
    let d3 = EquivariantLinear::new(&group(3), &sites(3), &sites(3)).unwrap();
    assert_eq!(d3.parameter_count(), 2);
    compare(&d3.reynolds(&skew).unwrap(), &DenseMatrix::zeros(3, 3));
    near(&d3.transpose(&skew).unwrap(), &[0., 0.]);
}

#[test]
fn complex_structure_squares_to_minus_identity() {
    let c = observed(9, 3, b"striped", false, false);
    let op = regular(&c, 1).unwrap();
    let layer = EquivariantLinear::new(&c, &op, &op).unwrap();
    let j = layer.expand(&[0., 0., 2f64.sqrt()]).unwrap();
    let plane = layer.expand(&[0., 2f64.sqrt(), 0.]).unwrap();
    compare(&j.matmul(&j).unwrap(), &plane.scale(-1.));
    compare(&j.transpose(), &j.scale(-1.));
    near(
        &layer.apply_blocks(&[0., 0., 1.], &[1., 2., 3.]).unwrap(),
        &j.scale(1. / 2f64.sqrt()).matvec(&[1., 2., 3.]).unwrap(),
    );
}

#[test]
fn c2xc2_regular_64_params_16384() {
    let g = group(2);
    let op = regular(&g, 64).unwrap();
    let layer = EquivariantLinear::new(&g, &op, &op).unwrap();
    assert_eq!(
        (
            layer.parameter_count(),
            layer.bias_count(),
            layer.num_params()
        ),
        (16384, 64, 16448)
    );
    let w = samples(16384, 55211);
    let m = layer.expand(&w).unwrap();
    near(&layer.transpose(&m).unwrap(), &w);
    for a in op {
        for i in 0..256 {
            for j in 0..256 {
                assert_eq!(m.get(i, j), m.get(a.perm[i], a.perm[j]));
            }
        }
    }
}

#[test]
fn expanded_layer_is_equivariant_f64() {
    for n in 2..=12 {
        let obs = group(n);
        let expected: Vec<_> = (0..2 * n).collect();
        assert_eq!(obs.elements().elements(), expected);
        let input = regular(&obs, 2).unwrap();
        let output = sites(n);
        let layer = EquivariantLinear::new(&obs, &input, &output).unwrap();
        let theta = samples(layer.parameter_count(), 7723 + n as u64);
        let w = layer.expand(&theta).unwrap();
        for (a, b) in input.iter().zip(&output) {
            assert_eq!((b.perm.len(), a.perm.len()), (n, 4 * n));
            for (i, &row) in b.perm.iter().enumerate() {
                for (j, &column) in a.perm.iter().enumerate() {
                    assert_eq!(w.get(i, j), w.get(row, column));
                }
            }
        }
        let x = samples(4 * n, 3293);
        near(
            &layer.apply_blocks(&theta, &x).unwrap(),
            &w.matvec(&x).unwrap(),
        );
    }
}

#[test]
fn blocks_equal_reynolds_image_random() {
    for n in 2..=12 {
        let g = group(n);
        let input = sites(n);
        let mut output = regular(&g, 1).unwrap();
        for op in &mut output[n..] {
            op.signs.fill(-1);
        }
        let layer = EquivariantLinear::new(&g, &input, &output).unwrap();
        for seed in 0..8 {
            let matrix = DenseMatrix::from_row_major(2 * n, n, samples(2 * n * n, seed)).unwrap();
            let projected = layer.reynolds(&matrix).unwrap();
            compare(
                &reynolds_layer(&g, &input, &output, &matrix).unwrap(),
                &projected,
            );
            compare(
                &projected,
                &layer.expand(&layer.transpose(&matrix).unwrap()).unwrap(),
            );
            assert_eq!(layer.reynolds(&projected).unwrap(), projected);
        }
    }
}

#[test]
fn reynolds_cancellation_preserves_the_exact_residual() {
    let c3 = observed(9, 3, b"striped", false, false);
    let action = regular(&c3, 1).unwrap();
    let layer = EquivariantLinear::new(&c3, &action, &action).unwrap();
    let small = 2.0_f64.powi(-100);
    for exp in [54, 100, 480, 1023] {
        let big = 1.5 * 2.0_f64.powi(exp);
        for (mut values, expected) in [
            ([big, -big.next_down(), -(big - big.next_down())], 0.0),
            ([big, -big, small], small / 3.0),
            ([-big, big, -small], -small / 3.0),
            ([big, big, -big], big / 3.0),
            ([-big, -big, big], -big / 3.0),
        ] {
            for _ in 0..3 {
                let mut matrix = DenseMatrix::zeros(3, 3);
                for (i, &x) in values.iter().enumerate() {
                    matrix.set(i, i, x);
                }
                let projected = layer.reynolds(&matrix).unwrap();
                for i in 0..3 {
                    assert_eq!(projected.get(i, i).to_bits(), expected.to_bits());
                    assert_eq!(projected.get(i, (i + 1) % 3), 0.0);
                }
                assert_eq!(layer.reynolds(&projected).unwrap(), projected);
                values.rotate_left(1);
            }
        }
    }
}

#[test]
fn reynolds_mean_rounds_once_even_at_binade_boundaries() {
    let g = group(2);
    let action = sites(2);
    let layer = EquivariantLinear::new(&g, &action, &action).unwrap();
    for even in [
        0.0,
        f64::from_bits(2),
        f64::MIN_POSITIVE,
        1.0,
        2.0_f64.powi(1000),
        f64::MAX.next_down(),
    ] {
        for odd in [even.next_down(), even.next_up()] {
            if odd < 0.0 {
                continue;
            }
            let matrix = DenseMatrix::from_row_major(2, 2, vec![odd, -even, -odd, even]).unwrap();
            let p = layer.reynolds(&matrix).unwrap();
            assert_eq!(p.get(0, 0).to_bits(), even.to_bits());
            assert_eq!(p.get(0, 1).to_bits(), (-even).to_bits());
        }
    }
}

#[test]
fn expand_adjoint() {
    for n in 2..=12 {
        let g = group(n);
        let layer = EquivariantLinear::new(&g, &regular(&g, 2).unwrap(), &sites(n)).unwrap();
        let params = samples(layer.parameter_count(), 21);
        let w = layer.expand(&params).unwrap();
        let grad = DenseMatrix::from_row_major(n, 4 * n, samples(4 * n * n, 27)).unwrap();
        let lhs: f64 = (0..n)
            .map(|i| {
                (0..4 * n)
                    .map(|j| w.get(i, j) * grad.get(i, j))
                    .sum::<f64>()
            })
            .sum();
        let rhs: f64 = params
            .iter()
            .zip(layer.transpose(&grad).unwrap())
            .map(|(x, y)| x * y)
            .sum();
        near(&[lhs], &[rhs]);
        near(&layer.transpose(&w).unwrap(), &params);
    }
}

#[test]
fn bias_in_fixed_subspace() {
    let g = group(6);
    let acts = regular(&g, 2).unwrap();
    let l = EquivariantLinear::new(&g, &sites(6), &acts).unwrap();
    assert_eq!(l.bias_count(), 2);
    let b = l.expand_bias(&[2., -4.]).unwrap();
    near(&l.transpose_bias(&b).unwrap(), &[2., -4.]);
    for op in &acts {
        assert_eq!(op.to_matrix().matvec(&b).unwrap(), b);
    }
    let mut unrestricted = b;
    unrestricted[0] += 1.;
    assert_ne!(
        acts[1].to_matrix().matvec(&unrestricted).unwrap(),
        unrestricted
    );
    let mut alt = vec![SignedPermOp::identity(1); 12];
    for op in &mut alt[6..] {
        op.signs[0] = -1;
    }
    let no_fixed = EquivariantLinear::new(&g, &acts, &alt).unwrap();
    assert_eq!(no_fixed.bias_count(), 0);
    assert!(no_fixed.expand_bias(&[1.]).is_err());
}

#[test]
fn cache_keyed_by_model_id() {
    let mut cache = LayerCache::default();
    let first = group(6);
    let a = regular(&first, 1).unwrap();
    let get = |c: &mut LayerCache, g: &ObsGroup| c.get_or_build(g, &a, &a).unwrap();
    let original = get(&mut cache, &first);
    assert!(Arc::ptr_eq(&original, &get(&mut cache, &first)));
    let other = observed(6, 1, b"other", false, false);
    let replacement = get(&mut cache, &other);
    assert!(!Arc::ptr_eq(&original, &replacement));
    let reordered = observed(6, 1, b"other", true, false);
    let changed = get(&mut cache, &reordered);
    assert!(!Arc::ptr_eq(&changed, &replacement));
    assert!(cache.get_or_build(&other, &a[..11], &a).is_err());
    assert!(Arc::ptr_eq(&changed, &get(&mut cache, &reordered)));
    let front = observed(6, 1, b"other", true, true);
    assert_eq!(front.elements().elements(), &[0, 6]);
    assert!(cache.get_or_build(&front, &a, &a).is_err());
    let reduced = regular(&front, 1).unwrap();
    assert_eq!(
        cache
            .get_or_build(&front, &reduced, &reduced)
            .unwrap()
            .parameter_count(),
        2
    );
}

#[test]
fn malformed_actions_and_nonfinite_values_are_refused() {
    let g = group(5);
    let op = sites(5);
    let mut bad = op.clone();
    bad[1].signs[0] = -1;
    assert!(EquivariantLinear::new(&g, &bad, &op).is_err());
    bad[1].perm[0] = usize::MAX;
    assert!(EquivariantLinear::new(&g, &op, &bad).is_err());
    assert!(regular(&g, usize::MAX).is_err());
    let layer = EquivariantLinear::new(&g, &op, &op).unwrap();
    assert!(
        layer
            .expand(&vec![f64::NAN; layer.parameter_count()])
            .is_err()
    );
    assert!(layer.transpose(&DenseMatrix::zeros(1, 2)).is_err());
    assert!(
        layer
            .reynolds(&DenseMatrix::from_row_major(5, 5, vec![f64::INFINITY; 25]).unwrap())
            .is_err()
    );
    for value in [f64::MAX, f64::from_bits(1)] {
        let matrix = DenseMatrix::from_row_major(5, 5, vec![value; 25]).unwrap();
        assert_eq!(layer.reynolds(&matrix).unwrap(), matrix);
    }
}

#[test]
fn q8_refused() {
    assert!(matches!(
        Presentation::Quaternion8.order(),
        Err(AlgebraError::UnsupportedConstituent(_))
    ));
    for n in [0, 13, usize::MAX] {
        assert!(Presentation::DihedralTimesC2(n).order().is_err());
    }
}

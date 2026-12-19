#![cfg(feature = "frontier-equivariant")]
#![forbid(unsafe_code)]

#[path = "equivariant/fixtures.rs"]
mod fixtures;
#[path = "equivariant/laws.rs"]
mod laws;
#[path = "equivariant/velocity.rs"]
mod velocity;

use fixtures::{act, axes, defect, fixture, net, vector, with_sensor};
use frob_algebra::group::context::Breaker;
use frob_algebra::{DenseMatrix, EquivariantLinear, FiniteGroup, SignedPermOp, regular};
use frob_learn::policy::equivariant::{Architecture, DenseLayer, Error, Request, admit};
use std::io::{self, Write};

const GROUPS: [FiniteGroup; 3] = [FiniteGroup::C2, FiniteGroup::D2, FiniteGroup::Dn(3)];
const ULP4: f64 = 4. * f64::EPSILON;

fn row_major(w: &DenseMatrix) -> Vec<f64> {
    (0..w.rows())
        .flat_map(|r| (0..w.cols()).map(move |c| w.get(r, c)))
        .collect()
}

fn commutation(group: FiniteGroup) {
    let obs = fixture(group);
    let sizes = [4, 3, 2];
    let shape = net(&obs, &sizes);
    let model = shape
        .expand(&vector(shape.manifest().free_parameters, 311))
        .unwrap();
    let ids = obs.elements().elements();
    let hidden = sizes.map(|n| regular(&obs, n).unwrap());
    let trivial = SignedPermOp::identity(1);
    let mut worst = 0_f64;
    for (k, &g) in ids.iter().enumerate() {
        let (input, action) = obs.channels(g).unwrap();
        for (layers, output) in [(model.actor(), action), (model.critic(), &trivial)] {
            let mut p = input;
            for (i, layer) in layers.iter().enumerate() {
                let q = hidden.get(i).map_or(output, |perms| &perms[k]);
                let left = q.to_matrix().matmul(layer.weights()).unwrap();
                let right = layer.weights().matmul(&p.to_matrix()).unwrap();
                let matrix = defect(&row_major(&left), &row_major(&right));
                let offset = defect(layer.bias(), &act(q, layer.bias()));
                worst = worst.max(matrix).max(offset);
                assert!(matrix <= ULP4 && offset <= ULP4, "{group:?} g={g}, i={i}");
                p = q;
            }
        }
    }
    writeln!(
        io::stdout().lock(),
        "commutation group={group:?} worst={worst:e} threshold={ULP4:e}"
    )
    .unwrap();
}

#[test]
fn equiv_layers_commute_with_generators_c2() {
    commutation(FiniteGroup::C2);
}

#[test]
fn equiv_layers_commute_with_generators_c2xc2() {
    commutation(FiniteGroup::D2);
}

#[test]
fn equiv_layers_commute_with_generators_c3() {
    commutation(FiniteGroup::Dn(3));
}

#[test]
fn equiv_layer_equals_reynolds_projection() {
    for group in GROUPS {
        let obs = fixture(group);
        let shape = net(&obs, &[5, 3]);
        let params = vector(shape.manifest().free_parameters, 9);
        let dense = shape.expand(&params).unwrap();
        let mut adjoint = vec![];
        for (branch, layers) in [
            (shape.actor(), dense.actor()),
            (shape.critic(), dense.critic()),
        ] {
            for (layer, m) in branch.layers().iter().zip(layers) {
                let w = m.weights();
                let reprojected = layer.operator().reynolds(w).unwrap();
                assert!(defect(&row_major(&reprojected), &row_major(w)) <= ULP4);
                adjoint.extend(layer.transpose(w, m.bias()).unwrap());
            }
        }
        assert!(defect(&adjoint, &params) < 1e-13);
        // Central difference of ||expand(theta)||²/2 through both
        // branches. This includes biases and the complex J coordinate.
        let dir = vector(params.len(), 13);
        let loss = |step: f64| {
            let moved = params
                .iter()
                .zip(&dir)
                .map(|(x, d)| x + d * step)
                .collect::<Vec<_>>();
            let m = shape.expand(&moved).unwrap();
            0.5 * m
                .actor()
                .iter()
                .chain(m.critic())
                .map(|l| {
                    l.weights().frobenius_norm().powi(2)
                        + l.bias().iter().map(|b| b * b).sum::<f64>()
                })
                .sum::<f64>()
        };
        let fd = (loss(1e-4) - loss(-1e-4)) / 2e-4;
        let gradient = adjoint.iter().zip(&dir).map(|(g, d)| g * d).sum::<f64>();
        assert!((fd - gradient).abs() < 1e-8);
    }
}

#[test]
fn complex_scalar_mutant_loses_the_antisymmetric_circulant() {
    let obs = fixture(FiniteGroup::Dn(3));
    assert_eq!(obs.elements().elements(), [0, 1, 2]);
    let action = regular(&obs, 1).unwrap();
    let layer = EquivariantLinear::new(&obs, &action, &action).unwrap();
    let anti =
        DenseMatrix::from_row_major(3, 3, vec![0., 1., -1., -1., 0., 1., 1., -1., 0.]).unwrap();
    let mut theta = layer.transpose(&anti).unwrap();
    assert_eq!(theta.len(), 3);
    assert!(
        defect(
            &row_major(&layer.expand(&theta).unwrap()),
            &row_major(&anti)
        ) <= ULP4
    );
    // Keeping only real scalars forces a symmetric circulant. Its rank
    // as a parameter space drops from 3 to 2.
    let plane = layer
        .audit()
        .blocks
        .iter()
        .find(|b| b.dimension == 2)
        .unwrap();
    assert_eq!(plane.weight_count, 2);
    theta[plane.first_weight + 1] = 0.;
    assert!(layer.expand(&theta).unwrap().frobenius_norm() < 1e-13);
}

fn f32_forward(layers: &[DenseLayer], x: &[f64]) -> Vec<f64> {
    let mut h = x.iter().map(|&v| v as f32).collect::<Vec<_>>();
    for (i, l) in layers.iter().enumerate() {
        h = l
            .bias()
            .iter()
            .enumerate()
            .map(|(r, &b)| {
                let y = h
                    .iter()
                    .enumerate()
                    .fold(b as f32, |s, (j, x)| s + l.weights().get(r, j) as f32 * x);
                if i + 1 == layers.len() { y } else { y.tanh() }
            })
            .collect();
    }
    h.into_iter().map(f64::from).collect()
}

#[test]
fn equiv_network_mean_and_value() {
    for group in GROUPS {
        let observed = fixture(group);
        let mut key = observed.key().clone();
        key.sensors.reverse();
        let privileged = observed.mechanical().clone().observe(key).unwrap();
        let shape = Architecture::new(
            &observed,
            &privileged,
            &axes(observed.key().actuators.len()),
            &[6, 5],
        )
        .unwrap();
        let model = shape
            .expand(&vector(shape.manifest().free_parameters, 969))
            .unwrap();
        for &g in observed.elements().elements() {
            let (p, u) = observed.channels(g).unwrap();
            let q = privileged.channels(g).unwrap().0;
            let x = vector(p.perm.len(), 224);
            let y = vector(q.perm.len(), 225);
            let target = act(u, model.policy(&x).unwrap().mean());
            assert!(defect(&target, model.policy(&act(p, &x)).unwrap().mean()) < 1e-13);
            assert!((model.value(&y).unwrap() - model.value(&act(q, &y)).unwrap()).abs() < 1e-13);
            let image = f32_forward(model.actor(), &act(p, &x));
            assert!(defect(&image, &act(u, &f32_forward(model.actor(), &x))) <= 1e-5);
            assert!(
                defect(
                    &f32_forward(model.critic(), &y),
                    &f32_forward(model.critic(), &act(q, &y))
                ) <= 1e-5
            );
        }
    }
}

#[test]
fn equivariance_under_random_group_elements() {
    for group in GROUPS {
        let obs = fixture(group);
        let shape = net(&obs, &[4, 2]);
        let model = shape
            .expand(&vector(shape.manifest().free_parameters, 2))
            .unwrap();
        let ids = obs.elements().elements();
        for seed in 1..=125 {
            let idx = ((vector(1, seed)[0] + 1.) * 0.5 * ids.len() as f64) as usize;
            let (p, u) = obs.channels(ids[idx]).unwrap();
            let x = vector(p.perm.len(), seed + 123);
            let y = act(p, &x);
            assert!(
                defect(
                    &act(u, model.policy(&x).unwrap().mean()),
                    model.policy(&y).unwrap().mean()
                ) < 1e-12
            );
            assert!((model.value(&x).unwrap() - model.value(&y).unwrap()).abs() < 1e-12);
        }
    }
}

#[test]
fn flipping_all_axial_channels_breaks_sagittal_mirror() {
    let obs = fixture(FiniteGroup::D2);
    let shape = net(&obs, &[8]);
    let model = shape
        .expand(&vector(shape.manifest().free_parameters, 151))
        .unwrap();
    let (p, u) = obs.channels(1).unwrap();
    let x = vector(p.perm.len(), 71);
    let mut y = act(p, &x);
    assert_eq!(&p.signs[4..], [-1, 1, -1]);
    y[5] = -y[5];
    assert!(
        defect(
            &act(u, model.policy(&x).unwrap().mean()),
            model.policy(&y).unwrap().mean()
        ) > 1e-4
    );
}

#[test]
fn equiv_free_parameter_count_16384() {
    for (group, expected) in [(FiniteGroup::C2, 8192), (FiniteGroup::D2, 16384)] {
        let shape = net(&fixture(group), &[64, 64, 32]);
        let middle = &shape.actor().layers()[1];
        assert_eq!(middle.weights(), expected);
        assert_eq!(middle.biases(), 64);
        assert_eq!(
            shape.manifest().free_parameters,
            shape.actor().count() + shape.critic().count()
        );
        assert_eq!(shape.critic().layers()[1].weights(), expected);
        assert_eq!(
            middle.operator().input_dim() * middle.operator().output_dim(),
            expected * expected / 4096
        );
    }
}

#[test]
fn front_lidar_gamma_obs_is_c2_and_mech_refused() {
    let observed = fixture(FiniteGroup::D2);
    let lidar = with_sensor(&observed, false);
    let shape = net(&lidar, &[4]);
    assert_eq!(shape.manifest().mech, "C2xC2");
    assert_eq!(shape.manifest().obs, "C2");
    assert_eq!(
        admit(&lidar, Request::Mech),
        Err(Error::NotObserved {
            generator: 2,
            breaker: Breaker::Calibration,
            requested: 4,
            observed: 2,
        })
    );
    assert_eq!(admit(&observed, Request::Mech), Ok(()));
}

#[test]
fn payload_edit_invalidates_checkpoint_531() {
    let observed = fixture(FiniteGroup::D2);
    let left = with_sensor(&observed, true);
    let shape = net(&observed, &[4]);
    assert_eq!(shape.check_binding(&observed, &observed), Ok(()));
    assert_eq!(shape.check_binding(&left, &left), Err(Error::Mapping));
    assert!(matches!(
        admit(&left, Request::Mech),
        Err(Error::NotObserved {
            generator: 1,
            breaker: Breaker::Payload,
            ..
        })
    ));
}

#[test]
fn trivial_gamma_obs_refused_tying_group_trivial() {
    let trivial = with_sensor(&with_sensor(&fixture(FiniteGroup::D2), false), true);
    assert_eq!(admit(&trivial, Request::Obs), Err(Error::Trivial));
    let msg = Architecture::new(&trivial, &trivial, &axes(4), &[4]).unwrap_err();
    assert_eq!(msg, Error::Trivial);
}

#[test]
fn bounds_invariant_under_action_rep() {
    let obs = fixture(FiniteGroup::D2);
    let mut law = axes(4);
    law[0].lower = -0.1;
    assert!(matches!(
        Architecture::new(&obs, &obs, &law, &[4]),
        Err(Error::ActionLaw { .. })
    ));
    let mut one_sided = axes(4);
    for axis in &mut one_sided {
        axis.lower = -0.75;
    }
    assert!(matches!(
        Architecture::new(&obs, &obs, &one_sided, &[4]),
        Err(Error::ActionLaw { .. })
    ));
    for invalid in [0, usize::MAX] {
        assert!(Architecture::new(&obs, &obs, &axes(4), &[invalid]).is_err());
    }
}

//! The shipped URDF fixtures provide actuator order and effort bounds.
//! The basis loads below check the kernel independently of the QP.

use frob_core::id::hash_blob;
use frob_core::qty::{Force, QuantityAlias, Torque};
use frob_kir::emit::{emit_dialect, emit_rust};
use frob_kir::ir::{Dim, Ty};
use frob_kir::stance::{
    Fallback, Layout, StanceKernel, solver_stance_program, stance_program, torque_reference,
};

const G1: &str = include_str!("../../../apps/kitchen_world_wasm/tests/fixtures/g1.urdf");
const OPTIMUS: &str = include_str!("../../../apps/kitchen_world_wasm/tests/fixtures/optimus.urdf");

#[test]
fn native_qp_ports_keep_jacobians_in_metres_and_apply_weight_once() {
    let mut hashes = std::collections::BTreeSet::new();
    for count in 1..=8 {
        let program = solver_stance_program(count).unwrap();
        program.typecheck().unwrap();
        let hash = program.content_hash().unwrap().to_hex();
        assert!(emit_rust(&program).unwrap().contains(&hash));
        assert!(hashes.insert(hash));
        assert!(
            emit_dialect(&program).is_err(),
            "the device dialect is f32 only"
        );
        assert_eq!(program.inputs.len(), 3 + count * 6);
        assert!(program.inputs.iter().all(|p| p.ty == Ty::F64));
        assert_eq!(program.inputs[2].dim, Dim(Force::DIMENSION));
        let (pairs, remainder) = program.inputs[3..].as_chunks::<2>();
        assert!(remainder.is_empty(), "unpaired Jacobian or force port");
        for (k, pair) in pairs.iter().enumerate() {
            let axis = ["x", "y", "z"][k % 3];
            assert_eq!(pair[0].name, format!("j_world_{}_{axis}", k / 3));
            assert_eq!(pair[1].name, format!("fraction_world_{}_{axis}", k / 3));
            assert_eq!(pair[0].dim, Dim::LENGTH);
            assert_eq!(pair[1].dim, Dim::DIMENSIONLESS);
        }
        for (output, _) in &program.outputs {
            assert_eq!(output.ty, Ty::F64);
            assert_eq!(output.dim, Dim(Torque::DIMENSION));
        }
        let mut double_scaled = program.clone();
        double_scaled.inputs[4].dim = Dim(Force::DIMENSION);
        assert!(double_scaled.typecheck().is_err());
    }
}

fn layout(urdf: &str, expected: usize) -> Layout {
    let effort_nm: Vec<f32> = urdf
        .split("<joint ")
        .skip(1)
        .map(|s| s.split_once("</joint>").unwrap().0)
        .filter(|s| s.contains("type=\"revolute\""))
        .map(|joint| {
            joint
                .split_once(" effort=\"")
                .unwrap()
                .1
                .split_once('"')
                .unwrap()
                .0
                .parse()
                .unwrap()
        })
        .collect();
    assert_eq!(effort_nm.len(), expected);
    Layout {
        model: hash_blob(urdf.as_bytes()),
        admitted_context: Some(hash_blob(b"two contacts, original order")),
        contacts: vec![2, 5],
        actuators: (6..6 + expected).collect(),
        effort_nm,
    }
}

#[test]
fn one_program_preserves_both_effort_tables_and_clamps_only_the_sum() {
    let program = stance_program(2).unwrap();
    let hash = program.content_hash().unwrap();
    assert!(emit_rust(&program).unwrap().contains(&hash.to_hex()));
    assert!(emit_dialect(&program).unwrap().contains(&hash.to_hex()));
    for l in [layout(G1, 29), layout(OPTIMUS, 54)] {
        let k = StanceKernel::new(l.clone()).unwrap();
        assert_eq!(k.program().content_hash().unwrap(), hash);
        let n = l.actuators.len();
        let columns = vec![[0.25, 0., 0.]; 2 * n];
        let inertial = vec![1.; n];
        for tail in [-4000., 0., 8000.] {
            let commands = k.evaluate_or_full(
                &l,
                &inertial,
                &columns,
                &[[-4000., 0., 0.], [tail, 0., 0.]],
                |why| panic!("{why:?}"),
            );
            let expected = 1. - 0.25 * (-4000. + tail);
            assert_eq!(commands.len(), n);
            for (command, &limit) in commands.iter().zip(&l.effort_nm) {
                assert_eq!(*command, expected.clamp(-limit, limit));
            }
        }
    }
}

#[test]
fn impulses_power_singular_support_and_world_yaw_match_scalar_reference() {
    let p = stance_program(1).unwrap();
    let run = |j: [f32; 3], f: [f32; 3]| {
        let y = p
            .eval_f32(&[0., 100., j[0], f[0], j[1], f[1], j[2], f[2]])
            .unwrap();
        let expected = torque_reference(0., 100., &[(j.map(f64::from), f.map(f64::from))]);
        assert!((f64::from(y[0]) - expected.0).abs() < 1e-6);
        assert!((f64::from(y[1]) - expected.1).abs() < 1e-6);
        y[0]
    };
    let j = [0.125, -0.25, 0.5];
    for i in 0..3 {
        let mut e = [0.; 3];
        e[i] = 1.;
        assert_eq!(run(j, e), -j[i]);
    }
    let f = [0.9, 0.9, 2.];
    assert_eq!(run([0.; 3], f), 0.);
    let qdot = -2.;
    let velocity = j.map(|x| x * qdot);
    let work: f32 = velocity.into_iter().zip(f).map(|(v, x)| v * x).sum();
    assert!((run(j, f) * qdot + work).abs() < 1e-6);
    let yaw = |[x, y, z]: [f32; 3]| {
        [
            (x - y) * std::f32::consts::FRAC_1_SQRT_2,
            (x + y) * std::f32::consts::FRAC_1_SQRT_2,
            z,
        ]
    };
    assert!((run(yaw(j), yaw(f)) - run(j, f)).abs() < 1e-6);
    // Virtual work is invariant, the axis-aligned friction pyramid is not.
    let feasible = |[x, y, z]: [f32; 3]| x.abs().max(y.abs()) <= 0.5 * z;
    assert!(feasible(f));
    assert!(!feasible(yaw(f)));
}

#[test]
fn changed_constraints_discard_the_entire_candidate_on_the_same_tick() {
    let key = layout(G1, 29);
    let k = StanceKernel::new(key.clone()).unwrap();
    for expected in [
        Fallback::ActiveSet,
        Fallback::ActuatorLayout,
        Fallback::UnknownContext,
        Fallback::InvalidData,
    ] {
        let mut live = key.clone();
        let mut j = vec![[0.; 3]; 58];
        match expected {
            Fallback::ActiveSet => live.contacts[1] = 7,
            Fallback::ActuatorLayout => live.actuators.swap(0, 1),
            Fallback::UnknownContext => live.admitted_context = None,
            Fallback::InvalidData => j[57][2] = f32::INFINITY,
        }
        let result = k.evaluate_or_full(&live, &[1.; 29], &j, &[[1.; 3]; 2], |why| {
            assert_eq!(why, expected);
            vec![-2.; 29]
        });
        assert_eq!(result, [-2.; 29]);
    }
}

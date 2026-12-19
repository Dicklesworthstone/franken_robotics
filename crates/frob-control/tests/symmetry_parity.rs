//! KA-068 and CX-032. The reflection-to-SE(3) negative compile test
//! lives on the public symmetry::parity module as a compile_fail doctest.
#![forbid(unsafe_code)]

use frob_algebra::FiniteGroup;
use frob_algebra::group::context::{Direction, Frame};
use frob_control::symmetry::{
    fixtures::leg_design,
    parity::{Action, StepControl, isometry, step_residual},
};
use frob_lie::Parity;

#[test]
fn axial_image_sagittal() {
    let p = isometry(Frame::new(FiniteGroup::D2, 1).unwrap()).unwrap();
    assert_eq!(p.parity(), Parity::Improper);
    for (axis, expected) in [
        ([0, 1, 0], [0, 1, 0]),
        ([1, 0, 0], [-1, 0, 0]),
        ([0, 0, 1], [0, 0, -1]),
        ([1, 2, 3], [-1, 2, -3]),
    ] {
        assert_eq!(p.axial_exact(axis), Some(expected));
    }
    assert_eq!(p.polar_exact([1, 2, 3]), Some([1, -2, 3]));
    assert_eq!(p.axial_exact([i64::MIN, 0, 0]), None);
    assert_eq!(p.axial_exact([0, i64::MIN, 0]), Some([0, i64::MIN, 0]));
}

#[test]
fn half_turn_axial() {
    let p = isometry(Frame::new(FiniteGroup::D2, 3).unwrap()).unwrap();
    assert_eq!(p.parity(), Parity::Proper);
    assert_eq!(p.axial_exact([1, 2, 3]), Some([-1, -2, 3]));
    assert_eq!(p.polar_exact([1, 2, 3]), Some([-1, -2, 3]));
    assert!(isometry(Frame::new(FiniteGroup::Dn(6), 1).unwrap()).is_err());
}

#[test]
fn encoder_signs_mirrored_leg() {
    let group = leg_design("mirrored-leg").unwrap();
    let m = Action::new(&group, 1).unwrap();
    assert_eq!(m.sites(), &[1, 0]);
    assert_eq!(m.positions().perm, [3, 4, 5, 0, 1, 2]);
    assert_eq!(m.positions().signs, [-1, 1, 1, -1, 1, 1]);
    assert_eq!(m.velocities(), m.positions());
    assert_eq!(
        m.observations().signs,
        [-1, 1, 1, -1, 1, 1, -1, 1, 1, -1, 1, 1]
    );
    assert_eq!(m.actuators(), m.positions());
}

#[test]
fn destination_screw_reversed_gear_and_tensor_order_enter_the_action() {
    let group = leg_design("mirrored-leg").unwrap();
    let mut body = group.mechanical().layout().clone();
    let mut key = group.key().clone();
    for site in &mut body.sites {
        site.joints[2].axis = Direction { axis: 2, sign: 1 };
    }
    body.sites[1].joints[0].axis.sign = -1;
    body.sites[1].joints[1].gear *= -1;
    body.sites[1].joints[1].motor_direction = -1;
    key.actuators = vec![4, 3, 5, 2, 1, 0];
    let changed = body.discover().unwrap().observe(key).unwrap();
    let action = Action::new(&changed, 1).unwrap();
    assert_eq!(action.positions().signs, [1, 1, -1, 1, 1, -1]);
    assert_eq!(action.actuators().perm, [4, 5, 3, 2, 0, 1]);
    assert_eq!(action.actuators().signs, [-1, 1, -1, -1, -1, 1]);
}

#[test]
fn flip_all_or_none_fails() {
    let correct = step_residual(StepControl::Computed).unwrap().value();
    assert!(correct <= 1e-12, "computed residual {correct:e}");
    for control in [StepControl::FlipAll, StepControl::FlipNone] {
        let residual = step_residual(control).unwrap().value();
        assert!(residual > 1e-6, "{control:?} residual {residual:e}");
    }
}

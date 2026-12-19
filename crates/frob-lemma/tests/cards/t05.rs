use super::{Poly, RigidCard::*, expand, residual, specimen};

#[test]
fn t05_pairing_identity_expands() {
    let (left, right) = expand(Pairing);
    assert_eq!(left, right);
    assert_eq!(left.len(), 60);
    assert_eq!(left.values().map(|x| x.abs()).sum::<i64>(), 96);
    for powers in left.keys() {
        assert_eq!(powers.iter().sum::<u8>(), 6);
        assert_eq!(&powers[4..7], &[0, 0, 0], "translation survived");
        assert_eq!(powers[..4].iter().sum::<u8>(), 4);
    }
}

#[test]
fn t05_specimen_accepts() {
    specimen(
        Pairing,
        include_bytes!("../../../frob-cert/tests/specimens/poly-identity/accept-T-05.frobcert"),
    );
    assert!(residual(Pairing).is_empty());
}

#[test]
fn t05_twist_map_on_wrench_rejects() {
    specimen(
        WrenchAsTwist,
        include_bytes!(
            "../../../frob-cert/tests/specimens/poly-identity/reject-T-05-twist.frobcert"
        ),
    );
    assert_eq!(residual(WrenchAsTwist).len(), 654);
}

#[test]
fn t05_changed_coefficient_rejects() {
    specimen(
        WrongMoment,
        include_bytes!(
            "../../../frob-cert/tests/specimens/poly-identity/reject-T-05-coefficient.frobcert"
        ),
    );
    assert_eq!(residual(WrongMoment).len(), 104);
}

#[test]
fn t05_missing_rotation_relation_rejects() {
    specimen(
        FreeRotationEntry,
        include_bytes!(
            "../../../frob-cert/tests/specimens/poly-identity/reject-T-05-rotation.frobcert"
        ),
    );
    let terms = residual(FreeRotationEntry);
    assert_eq!(terms.len(), 102);
    assert!(terms.keys().any(|x| x[19] != 0));
}

#[test]
fn t05_moment_arm_spot_check() {
    // s=1 (identity), p_x=1, f_z=1, omega_y=1. Every other variable
    // vanishes. Evaluate the actual residual of each emitted equation.
    let watts = |poly: Poly| {
        poly.iter()
            .filter(|(key, _)| {
                key.iter()
                    .enumerate()
                    .all(|(i, &pow)| pow == 0 || [0, 4, 12, 14].contains(&i))
            })
            .map(|(_, a)| *a)
            .sum::<i64>()
    };
    assert_eq!(watts(residual(Pairing)), 0);
    assert_eq!(watts(residual(WrenchAsTwist)), 1);
    assert_eq!(watts(residual(WrongMoment)), 2);
}

#[test]
fn t05_planar_2r_power() {
    // Integers in millimetres, newtons and milliradians per second.
    let point = [400_i64, 300];
    let joints = [[0, 0], [400, 0]];
    let columns = joints.map(|[x, y]| [y - point[1], point[0] - x]);
    assert_eq!(columns, [[-300, 400], [-300, 0]]);
    let force = [10, 0];
    let speed = [200, -100];
    let dot = |a: [i64; 2], b: [i64; 2]| a[0] * b[0] + a[1] * b[1];
    let torque = columns.map(|v| dot(v, force));
    let velocity = [0, 1].map(|i| dot([columns[0][i], columns[1][i]], speed));
    assert_eq!(torque, [-3000, -3000]); // mN m
    assert_eq!(velocity, [-30_000, 80_000]); // micrometres/s
    assert_eq!(dot(torque, speed), -300_000); // microwatts
    assert_eq!(dot(force, velocity), dot(torque, speed));
    let screw_linear = joints.map(|[x, y]| [y, -x]);
    let wrong = screw_linear.map(|v| dot(v, force));
    assert_eq!(wrong, [0, 0]);
    assert_ne!(dot(wrong, speed), dot(force, velocity));
}

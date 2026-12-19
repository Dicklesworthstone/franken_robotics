//! T-05. Both twists and wrenches start in frame b. The relative
//! translation is expressed in a. Clear the two factors of q dot q.
use super::{Dag, Equation, RigidCard};

const Q: [&str; 4] = ["s", "x", "y", "z"];
const P: [&str; 3] = ["px", "py", "pz"];
const TORQUE: [&str; 3] = ["tx", "ty", "tz"];
const FORCE: [&str; 3] = ["fx", "fy", "fz"];
const OMEGA: [&str; 3] = ["wx", "wy", "wz"];
const SPEED: [&str; 3] = ["vx", "vy", "vz"];

pub(super) fn equation(case: RigidCard) -> Equation {
    let mut variables = Q.to_vec();
    for block in [P, TORQUE, FORCE, OMEGA, SPEED] {
        variables.extend(block);
    }
    let mut d = Dag::default();
    let q = Q.map(|s| d.var(s));
    let mut r = d.rotation(q);
    if case == RigidCard::FreeRotationEntry {
        // Remove exactly one quaternion relation. Both maps use the
        // same new entry and the denominator remains unchanged.
        variables.push("free00");
        r[0][0] = d.var("free00");
    }
    let p = d.vector(P);
    let [t, f, w, v] = [TORQUE, FORCE, OMEGA, SPEED].map(|names| {
        let x = d.vector(names);
        d.apply(r, x)
    });
    let arm = d.cross(p, w);
    let velocity = d.plus(v, arm);
    let (moment, force) = if case == RigidCard::WrenchAsTwist {
        let wrong_arm = d.cross(p, t);
        (t, d.plus(f, wrong_arm))
    } else {
        let mut moment = d.cross(p, f);
        if case == RigidCard::WrongMoment {
            moment[1] = d.neg(moment[1]);
        }
        (d.plus(t, moment), f)
    };
    let angular = d.dot(moment, w);
    let linear = d.dot(force, velocity);
    let output = d.sum([angular, linear]);
    let lhs = d.finish(output);

    let mut d = Dag::default();
    let q = Q.map(|s| d.var(s));
    let h = d.norm(q);
    let [t, f, w, v] = [TORQUE, FORCE, OMEGA, SPEED].map(|names| d.vector(names));
    let angular = d.dot(t, w);
    let linear = d.dot(f, v);
    let original = d.sum([angular, linear]);
    let scaled = d.mul([h, h, original]);
    Equation {
        model: "T-05:power-pairing",
        frames: "twist and wrench in b, both mapped to a, translation in a",
        variables,
        lhs,
        rhs: d.finish(scaled),
    }
}

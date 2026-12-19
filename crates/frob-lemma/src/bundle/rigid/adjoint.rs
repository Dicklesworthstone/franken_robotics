//! T-04. Verify the full spatial maps by composing their linear actions.
//! Write A = R_h omega, B = R_h v. They are arbitrary, independently:
//! for every h, R_h is invertible. For the reversed-order falsifier it
//! suffices to choose R_h = I, leaving h an arbitrary pure translation.
use super::{Dag, Equation, Expression, Id, Matrix, RigidCard, Vector};

const Q: [&str; 4] = ["s", "x", "y", "z"];
const P: [&str; 3] = ["px", "py", "pz"];
const SHIFT: [&str; 3] = ["rx", "ry", "rz"];
const ANG: [&str; 3] = ["ax", "ay", "az"];
const VEL: [&str; 3] = ["bx", "by", "bz"];
const TORQUE: [&str; 3] = ["tx", "ty", "tz"];
const FORCE: [&str; 3] = ["fx", "fy", "fz"];
const TEST_U: [&str; 3] = ["ux", "uy", "uz"];
const TEST_V: [&str; 3] = ["vx", "vy", "vz"];

pub(super) fn equation(case: RigidCard) -> Equation {
    let mut variables = Q.to_vec();
    for block in [P, SHIFT, ANG, VEL, TORQUE, FORCE, TEST_U, TEST_V] {
        variables.extend(block);
    }
    Equation {
        model: "T-04:adjoint-composition-and-dual",
        frames: "g maps b to a, h maps c to b, coadjoint maps a wrench from b to a",
        variables,
        lhs: build(case, true),
        rhs: build(case, false),
    }
}

fn scaled(d: &mut Dag, k: Id, xs: Vector) -> Vector {
    xs.map(|x| d.mul([k, x]))
}

fn shifted(d: &mut Dag, v: Vector, p: Vector, w: Vector) -> Vector {
    let arm = d.cross(p, w);
    d.plus(v, arm)
}

/// Evaluate the numerator of the three assignments in Ad_g.
fn adjoint(d: &mut Dag, r: Matrix, p: Vector, x: Vector, y: Vector) -> [Vector; 2] {
    let w = d.apply(r, x);
    let v = d.apply(r, y);
    [w, shifted(d, v, p, w)]
}

/// Pull back by the actual transpose with columns of [Q 0; p^Q Q].
/// Keeping these columns explicit also checks the order of the cross product.
fn pull(d: &mut Dag, r: Matrix, p: Vector, t: Vector, f: Vector) -> [Vector; 2] {
    let columns: Matrix = std::array::from_fn(|i| r.map(|row| row[i]));
    let moment = columns.map(|column| {
        let arm = d.cross(p, column);
        let pure = d.dot(column, t);
        let offset = d.dot(arm, f);
        d.sum([pure, offset])
    });
    [moment, d.apply(columns, f)]
}

fn build(case: RigidCard, lhs: bool) -> Expression {
    let mut d = Dag::default();
    let q = Q.map(|s| d.var(s));
    let k = d.norm(q);
    let mut g = if case == RigidCard::TripleSkew {
        d.rotation_with_skew(q, 3)
    } else {
        d.rotation(q)
    };
    if case == RigidCard::DropProperness {
        // A reflection times any rotation still obeys R^T R = I. This
        // makes det R = +1 the only omitted side relation.
        g[1] = g[1].map(|x| d.neg(x));
    }
    let [p, r, a, b, t, f, u, v] =
        [P, SHIFT, ANG, VEL, TORQUE, FORCE, TEST_U, TEST_V].map(|names| d.vector(names));

    // Both sides below are multiplied by k^2, k = q dot q.
    let [ang, vel] = if lhs {
        let gr = d.apply(g, r);
        let kp = scaled(&mut d, k, p);
        let displacement = d.plus(gr, kp);
        let ga = d.apply(g, a);
        let gb = d.apply(g, b);
        let angular = scaled(&mut d, k, ga);
        let linear = scaled(&mut d, k, gb);
        [angular, shifted(&mut d, linear, displacement, ga)]
    } else {
        let result = if case == RigidCard::ReversedAdjoint {
            let [w, z] = adjoint(&mut d, g, p, a, b);
            [w, shifted(&mut d, z, r, w)]
        } else {
            let intermediate = shifted(&mut d, b, r, a);
            adjoint(&mut d, g, p, a, intermediate)
        };
        result.map(|x| scaled(&mut d, k, x))
    };

    let [moment, force] = if lhs {
        let [w, z] = if case == RigidCard::TransposeOnly {
            pull(&mut d, g, p, t, f)
        } else {
            let gt = d.apply(g, t);
            let gf = d.apply(g, f);
            [shifted(&mut d, gt, p, gf), gf]
        };
        pull(&mut d, g, p, w, z)
    } else {
        let kk = d.mul([k, k]);
        [t, f].map(|x| scaled(&mut d, kk, x))
    };

    // u,v extract six components. The two equalities have disjoint
    // input variables (a,b versus t,f), so they cannot cancel each other.
    let terms = [
        d.dot(u, ang),
        d.dot(v, vel),
        d.dot(u, moment),
        d.dot(v, force),
    ];
    let root = d.sum(terms);
    d.finish(root)
}

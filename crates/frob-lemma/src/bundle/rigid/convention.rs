//! T-16. The algebra coadjoint is the transpose of ad. For improper
//! isometries the angular slot of a spatial vector is axial.
use super::{Dag, Equation, Expression, Id, Matrix, RigidCard, Vector};

type Spatial = [Vector; 2];
const TWISTS: [[&str; 3]; 6] = [
    ["wx", "wy", "wz"],
    ["vx", "vy", "vz"],
    ["ax", "ay", "az"],
    ["bx", "by", "bz"],
    ["tx", "ty", "tz"],
    ["fx", "fy", "fz"],
];
const Q: [&str; 4] = ["s", "x", "y", "z"];

fn bracket(d: &mut Dag, [w, v]: Spatial, [a, b]: Spatial) -> Spatial {
    let angular = d.cross(w, a);
    let wb = d.cross(w, b);
    let va = d.cross(v, a);
    [angular, d.plus(wb, va)]
}

fn pair(d: &mut Dag, [t, f]: Spatial, [a, b]: Spatial) -> Id {
    let angular = d.dot(t, a);
    let linear = d.dot(f, b);
    d.sum([angular, linear])
}

fn inputs(d: &mut Dag) -> [Spatial; 3] {
    let [w, v, a, b, t, f] = TWISTS.map(|names| d.vector(names));
    [[w, v], [a, b], [t, f]]
}

pub(super) fn coadjoint(case: RigidCard) -> Equation {
    let mut d = Dag::default();
    let [[w, v], eta, [t, f]] = inputs(&mut d);
    let tw = d.cross(t, w);
    let mut fv = d.cross(f, v);
    if case == RigidCard::CoadjointCoefficient {
        // Double just one coefficient of (ell cross v)_x.
        let yz = d.mul([f[1], v[2]]);
        fv[0] = d.sum([fv[0], yz]);
    }
    let dual = [d.plus(tw, fv), d.cross(f, w)];
    let mut output = pair(&mut d, dual, eta);
    if case == RigidCard::MinusCoadjoint {
        output = d.neg(output);
    }
    let lhs = d.finish(output);
    let mut d = Dag::default();
    let [xi, eta, mu] = inputs(&mut d);
    let commutator = bracket(&mut d, xi, eta);
    let rhs = pair(&mut d, mu, commutator);
    Equation {
        model: "T-16:algebra-coadjoint",
        frames: "body coordinates, angular and torque first, common origin",
        variables: TWISTS.into_iter().flatten().collect(),
        lhs,
        rhs: d.finish(rhs),
    }
}

fn parity_map(d: &mut Dag, p: Matrix, polar: bool, [w, v]: Spatial) -> Spatial {
    let angular = d.apply(p, w);
    let axial = if polar {
        angular
    } else {
        angular.map(|x| d.neg(x))
    };
    [axial, d.apply(p, v)]
}

// For any improper P, compose with a fixed reflection to get a rotation.
// Q(s,u) homogenizes the Cayley formula, including half turns at s=0.
// Each chart gets an independent polynomial coefficient. The terms
// constant and linear in eta check pairing and bracket respectively.
fn charts(polar: bool, lhs: bool) -> Expression {
    let mut d = Dag::default();
    let [xi, eta, mu] = inputs(&mut d);
    let q = Q.map(|s| d.var(s));
    let g = d.rotation(q);
    let k = d.norm(q);
    let chart = d.var("chart");
    let [sagittal, lateral] = [1usize, 0].map(|axis| {
        let mut p = g;
        p[axis] = p[axis].map(|x| d.neg(x));
        let (power, projected) = if lhs {
            let a = parity_map(&mut d, p, polar, xi);
            let b = parity_map(&mut d, p, polar, eta);
            let w = parity_map(&mut d, p, polar, mu);
            let commutator = bracket(&mut d, a, b);
            (pair(&mut d, w, a), pair(&mut d, mu, commutator))
        } else {
            let term = pair(&mut d, mu, xi);
            let commutator = bracket(&mut d, xi, eta);
            let mapped = parity_map(&mut d, p, polar, commutator);
            let contraction = pair(&mut d, mu, mapped);
            (d.mul([k, k, term]), d.mul([k, contraction]))
        };
        d.sum([power, projected])
    });
    let second = d.mul([chart, lateral]);
    let root = d.sum([sagittal, second]);
    d.finish(root)
}

pub(super) fn parity(case: RigidCard) -> Equation {
    let polar = case == RigidCard::AxialAsPolar;
    let mut variables: Vec<_> = TWISTS.into_iter().flatten().collect();
    variables.extend(Q);
    variables.push("chart");
    Equation {
        model: "T-16:reflection-parity",
        frames: "twists and wrench at a common origin, reflected along y and x separately",
        variables,
        lhs: charts(polar, true),
        rhs: charts(polar, false),
    }
}

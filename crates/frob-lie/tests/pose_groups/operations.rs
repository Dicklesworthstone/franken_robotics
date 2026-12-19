//! KA-239 through KA-246. Keep rigid-vector scale floors separate from
//! unit rotation floors. At an identity with exact zero translation use
//! the magnitude of the two cancelling vectors. For a power contraction
//! the scale is the largest component product, in watts.

use super::*;
use frob_lie::testkit::{Boundary, Case, LawId, Residual};
use frob_lie::{FromFactors, Se3Ops};
use std::array::from_fn;

pub(super) type Verdict = Result<Residual, LieError>;

fn norm<const N: usize>(x: [f64; N]) -> f64 {
    x.into_iter().map(f64::abs).fold(0., f64::max)
}
fn xyz(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}
fn rot(a: So3, b: So3) -> Residual {
    Residual::components(a.matrix().m, b.matrix().m, 1.)
}
fn position(a: Vec3, b: Vec3) -> Residual {
    Residual::vector(xyz(a), xyz(b))
}

fn full_turn(c: Case) -> bool {
    matches!(c.boundary, Some(Boundary::FullTurn33))
}

fn plane(c: Case, i: u16) -> Result<Se2, LieError> {
    let v = c.translation(i);
    Se2::from_parts(c.so2(i)?, [v.x, v.y])
}
fn plane_v(c: Case, i: u16) -> Result<Se2Tangent, LieError> {
    let x = c.twist(i)?;
    Ok(Se2Tangent::new(x.angular.z, [x.linear.x, x.linear.y]))
}
fn plane_s(a: Se2, b: Se2, scale: f64) -> Residual {
    Residual::components(a.unit_complex(), b.unit_complex(), 1.).worst(Residual::components(
        a.translation(),
        b.translation(),
        scale.max(norm(a.translation())).max(norm(b.translation())),
    ))
}
fn planar_array(x: Se2Tangent) -> [f64; 3] {
    [x.angular, x.linear[0], x.linear[1]]
}
fn plane_force(f: Se2Wrench) -> [f64; 3] {
    [f.torque, f.force[0], f.force[1]]
}
fn planar_power_scale(v: Se2Tangent, f: Se2Wrench) -> f64 {
    let x = planar_array(v);
    let y = plane_force(f);
    norm([x[0] * y[0], x[1] * y[1], x[2] * y[2]])
}

fn planar_series(x: Se2Tangent, y: Se2Tangent) -> Se2Tangent {
    let mut sum = y;
    for n in (1..=32).rev() {
        let mut term = x.bracket(sum);
        for ((z, a), b) in term.linear.iter_mut().zip(y.linear).zip(&mut sum.linear) {
            *z /= f64::from(n);
            *b = a + *z;
        }
    }
    sum
}

pub(super) fn se2(c: Case) -> Verdict {
    let g = plane(c, 0)?;
    let h = plane(c, 1)?;
    let id = Se2::identity();
    let x = plane_v(c, 0)?;
    let y = plane_v(c, 1)?;
    let w = c.dual(0);
    let f = Se2Wrench {
        torque: w.torque.z,
        force: [w.force.x, w.force.y],
    };
    let x0 = Se2Tangent::new(0., [0.; 2]);
    let neg = Se2Tangent::new(-x.angular, x.linear.map(|v| -v));
    let same = |a, b| plane_s(a, b, 0.);
    let tangent = |a, b| Residual::vector(planar_array(a), planar_array(b));
    let dual = |a, b| Residual::vector(plane_force(a), plane_force(b));
    Ok(match c.law {
        LawId::GroupAxioms => {
            let k = plane(c, 2)?;
            let inv = g.inverse()?;
            same(g.compose(h)?.compose(k)?, g.compose(h.compose(k)?)?)
                .worst(same(id.compose(g)?, g))
                .worst(same(g.compose(id)?, g))
                .worst(plane_s(g.compose(inv)?, id, norm(g.translation())))
                .worst(plane_s(inv.compose(g)?, id, norm(inv.translation())))
        }
        LawId::Retraction => same(Se2::exp(x0)?, id)
            .worst(same(Se2::cay(x0)?, id))
            .worst(Residual::components(
                Se2::dexp(x0)?.m,
                Mat3::identity().m,
                1.,
            ))
            .worst(Residual::components(
                Se2::dcay(x0)?.m,
                Mat3::identity().m,
                1.,
            ))
            .worst(same(Se2::exp(x)?.inverse()?, Se2::exp(neg)?))
            .worst(same(Se2::cay(x)?.inverse()?, Se2::cay(neg)?)),
        LawId::RoundTrip => {
            let cay = tangent(x, Se2::cay(x)?.cay_inv()?);
            let log = Se2::exp(x)?.log()?;
            tangent(x, log).worst(cay)
        }
        LawId::Adjoint => {
            let current = g.adjoint();
            let forward = g.coadjoint(f)?;
            let z = current.transpose().apply(Vec3::new(
                forward.torque,
                forward.force[0],
                forward.force[1],
            ));
            let scale = norm(plane_force(forward)).max(norm(plane_force(f)));
            Residual::vector(g.compose(h)?.adjoint().m, current.compose(h.adjoint()).m)
                .worst(tangent(
                    Se2::exp(x)?.adjoint().apply_to(y),
                    planar_series(x, y),
                ))
                .worst(Residual::components(xyz(z), plane_force(f), scale))
        }
        LawId::CoadjointPair => {
            let pushed = g.coadjoint(f)?;
            let a = x
                .ad()
                .transpose()
                .apply(Vec3::new(f.torque, f.force[0], f.force[1]));
            let rec = g.inverse()?.coadjoint(pushed)?;
            let scale = norm(plane_force(pushed)).max(norm(plane_force(f)));
            Residual::vector(plane_force(x.coad(f)), xyz(a)).worst(Residual::components(
                plane_force(f),
                plane_force(rec),
                scale,
            ))
        }
        LawId::Pairing => {
            let v = g.adjoint().apply_to(y);
            let u = g.coadjoint(f)?;
            Residual::scalar(
                v.pair(u).value(),
                y.pair(f).value(),
                planar_power_scale(y, f).max(planar_power_scale(v, u)),
            )
        }
        LawId::FreeBody => {
            // Differentiate (τ+p×Rf, Rf) at the identity in direction x.
            // The spatial rate is Ad*_g times (μdot + this derivative).
            let [vx, vy] = x.linear;
            let [fx, fy] = f.force;
            let minus_rate = Se2Wrench {
                torque: vy * fx - vx * fy,
                force: [x.angular * fy, -x.angular * fx],
            };
            dual(x.coad(f), minus_rate)
                .worst(dual(g.coadjoint(x.coad(f))?, g.coadjoint(minus_rate)?))
        }
        LawId::Jacobians => {
            let d = Se2::dexp_with_ops(x, c.ops)?;
            Residual::vector(d.m, oracle::planar_jacobian(x, false).m).worst(Residual::vector(
                Se2::dcay(x)?.m,
                oracle::planar_jacobian(x, true).m,
            ))
        }
        _ => unreachable!(),
    })
}

fn columns<const N: usize>(c: Case, i: u16) -> [Vec3; N] {
    from_fn(|j| c.translation(i + 3 * j as u16))
}
fn ext<const N: usize>(c: Case, i: u16) -> Result<ExtendedPose<N>, LieError> {
    ExtendedPose::from_parts(c.so3(i)?, columns(c, i))
}
fn ext_v<const N: usize>(c: Case, i: u16) -> Result<ExtendedTangent<N>, LieError> {
    Ok(ExtendedTangent::new(c.twist(i)?.angular, columns(c, i)))
}
fn size<const N: usize>(angular: Vec3, linear: [Vec3; N]) -> f64 {
    linear
        .into_iter()
        .fold(norm(xyz(angular)), |s, v| s.max(norm(xyz(v))))
}
fn block_diff<const N: usize>(
    a: Vec3,
    u: [Vec3; N],
    b: Vec3,
    v: [Vec3; N],
    floor: f64,
) -> Residual {
    let s = size(a, u).max(size(b, v)).max(floor);
    u.into_iter()
        .zip(v)
        .fold(Residual::components(xyz(a), xyz(b), s), |r, (x, y)| {
            r.worst(Residual::components(xyz(x), xyz(y), s))
        })
}
fn tangent<const N: usize>(a: ExtendedTangent<N>, b: ExtendedTangent<N>) -> Residual {
    block_diff(a.angular, a.linear, b.angular, b.linear, 0.)
}
fn force<const N: usize>(a: ExtendedDual<N>, b: ExtendedDual<N>, floor: f64) -> Residual {
    block_diff(a.torque, a.forces, b.torque, b.forces, floor)
}
fn same<const N: usize>(a: ExtendedPose<N>, b: ExtendedPose<N>) -> Residual {
    a.columns()
        .iter()
        .zip(b.columns())
        .fold(rot(a.rotation(), b.rotation()), |r, (&p, &q)| {
            r.worst(position(p, q))
        })
}

fn series<const N: usize>(x: ExtendedTangent<N>, y: ExtendedTangent<N>) -> ExtendedTangent<N> {
    // Horner action of the exponential of ad. Split the full-turn
    // boundary so a zero of sin never requires subtracting large terms.
    let n = if x.angular.norm() > PI { 4 } else { 1 };
    let mut out = y;
    for _ in 0..n {
        let base = out;
        for j in (1..=32).rev() {
            let term = x.bracket(out);
            let s = 1. / f64::from(n * j);
            out.angular = base.angular + term.angular.scale(s);
            for ((v, u), w) in out.linear.iter_mut().zip(base.linear).zip(term.linear) {
                *v = u + w.scale(s);
            }
        }
    }
    out
}

fn ext_jacobian<const N: usize>(x: ExtendedTangent<N>) -> Verdict {
    let mut worst = Residual::exact(0, 0);
    for (cayley, op) in [
        (false, ExtendedPose::dexp(x)?),
        (true, ExtendedPose::dcay(x)?),
    ] {
        for (i, v) in x.linear.into_iter().enumerate() {
            let expected = oracle::body_jacobian(Twist::new(x.angular, v), cayley);
            for (m, base) in [(op.angular, 0), (op.linear, 21), (op.coupling[i], 18)] {
                // Scale by the complete derivative operator, including
                // the two rotation blocks when this coupling is zero.
                let b = from_fn(|k| expected.m[base + 6 * (k / 3) + k % 3]);
                worst = worst.worst(Residual::components(m.m, b, norm(expected.m)));
            }
        }
    }
    Ok(worst)
}

fn contraction_scale(a: Vec3, b: Vec3) -> f64 {
    norm([a.x * b.x, a.y * b.y, a.z * b.z])
}
fn power_scale<const N: usize>(x: ExtendedTangent<N>, f: ExtendedDual<N>) -> f64 {
    x.linear
        .into_iter()
        .zip(f.forces)
        .fold(contraction_scale(x.angular, f.torque), |s, (v, a)| {
            s.max(contraction_scale(v, a))
        })
}

fn push_derivative<const N: usize>(x: ExtendedTangent<N>, f: ExtendedDual<N>) -> ExtendedDual<N> {
    // The derivative of R f at identity is ω × f, and the velocity
    // of each moment arm contributes u_i × f_i to the angular block.
    let mut torque = x.angular.cross(f.torque);
    for (v, load) in x.linear.into_iter().zip(f.forces) {
        torque = torque + v.cross(load);
    }
    ExtendedDual {
        torque,
        forces: f.forces.map(|v| x.angular.cross(v)),
    }
}
fn negative<const N: usize>(x: ExtendedDual<N>) -> ExtendedDual<N> {
    ExtendedDual {
        torque: x.torque.scale(-1.),
        forces: x.forces.map(|v| v.scale(-1.)),
    }
}

pub(super) fn extended<const N: usize>(c: Case) -> Verdict {
    type L = LawId;
    let g = ext::<N>(c, 0)?;
    let id = ExtendedPose::identity();
    let x = ext_v::<N>(c, 0)?;
    let zero = ExtendedTangent::new(Vec3::default(), [Vec3::default(); N]);
    let neg = ExtendedTangent::new(x.angular.scale(-1.), x.linear.map(|v| v.scale(-1.)));
    let load = || ExtendedDual::<N> {
        torque: c.dual(0).torque,
        forces: from_fn(|i| c.dual(i as u16).force),
    };
    Ok(match c.law {
        L::GroupAxioms => {
            let h = ext::<N>(c, 1)?;
            let k = ext::<N>(c, 2)?;
            let r = same(g.compose(h)?.compose(k)?, g.compose(h.compose(k)?)?)
                .worst(same(id.compose(g)?, g))
                .worst(same(g.compose(id)?, g));
            let inv = g.inverse()?;
            let mut residual = r;
            for (a, b) in [(g, inv), (inv, g)] {
                let product = a.compose(b)?;
                residual = residual.worst(rot(product.rotation(), id.rotation()));
                for (&p, &v) in product.columns().iter().zip(a.columns()) {
                    residual = residual.worst(Residual::components(xyz(p), [0.; 3], norm(xyz(v))));
                }
            }
            residual
        }
        L::Retraction => {
            let y = ext_v::<N>(c, 1)?;
            let a = ExtendedPose::exp(x)?;
            let b = ExtendedPose::cay(x)?;
            same(ExtendedPose::exp(zero)?, id)
                .worst(same(ExtendedPose::cay(zero)?, id))
                .worst(tangent(ExtendedPose::dexp(zero)?.apply(y), y))
                .worst(tangent(ExtendedPose::dcay(zero)?.apply(y), y))
                .worst(same(a.inverse()?, ExtendedPose::exp(neg)?))
                .worst(same(b.inverse()?, ExtendedPose::cay(neg)?))
        }
        L::RoundTrip => {
            let cay = tangent(x, ExtendedPose::cay(x)?.cay_inv()?);
            let a = ExtendedPose::exp(x)?;
            let log = a.log()?;
            // A full turn has no inverse in this chart. Its canonical
            // logarithm must still exponentiate to the original pose.
            if full_turn(c) {
                cay.worst(same(a, ExtendedPose::exp(log)?))
            } else {
                cay.worst(tangent(log, x))
            }
        }
        L::Adjoint => {
            let h = ext::<N>(c, 1)?;
            let y = ext_v::<N>(c, 2)?;
            let f = load();
            let u = g.coadjoint(f);
            let a = g.adjoint();
            let s = size(u.torque, u.forces);
            tangent(
                g.compose(h)?.adjoint().apply(y),
                a.apply(h.adjoint().apply(y)),
            )
            .worst(tangent(
                ExtendedPose::exp(x)?.adjoint().apply(y),
                series(x, y),
            ))
            .worst(force(a.pullback(u), f, s))
        }
        L::CoadjointPair => {
            let f = load();
            let pushed = g.coadjoint(f);
            let s = size(pushed.torque, pushed.forces);
            force(x.ad().pullback(f), x.coad(f), 0.)
                .worst(force(negative(push_derivative(x, f)), x.coad(f), 0.))
                .worst(force(g.inverse()?.coadjoint(pushed), f, s))
        }
        L::Pairing => {
            let y = ext_v::<N>(c, 1)?;
            let f = load();
            let a = g.adjoint().apply(y);
            let b = g.coadjoint(f);
            Residual::scalar(
                a.pair(b).value(),
                y.pair(f).value(),
                power_scale(a, b).max(power_scale(y, f)),
            )
        }
        L::FreeBody => {
            let f = load();
            let rate = x.coad(f);
            let cancel = negative(push_derivative(x, f));
            force(g.coadjoint(rate), g.coadjoint(cancel), 0.)
        }
        L::Jacobians => ext_jacobian(x)?,
        _ => unreachable!(),
    })
}

pub(super) fn host(c: Case) -> Verdict {
    let u = c.twist(0)?;
    let x = ExtendedTangent::new(u.angular, [u.linear]);
    let h = c.se3(1)?;
    let v = ext::<1>(c, 1)?;
    let mut error = Residual::exact(0, 0);
    for (a, b) in [
        (Se3::exp(u)?, ExtendedPose::exp(x)?),
        (Se3::cay(u)?, ExtendedPose::cay(x)?),
    ] {
        for (pose, extended) in [
            (a, b),
            (a.inverse()?, b.inverse()?),
            (a.compose(h)?, b.compose(v)?),
        ] {
            error = error
                .worst(rot(pose.rotation(), extended.rotation()))
                .worst(position(pose.translation(), extended.columns()[0]));
        }
        let y = c.twist(2)?;
        let pushed = b
            .adjoint()
            .apply(ExtendedTangent::new(y.angular, [y.linear]));
        error = error.worst(Residual::vector(
            a.adjoint_twist(y).to_array(),
            Twist::new(pushed.angular, pushed.linear[0]).to_array(),
        ));
    }
    Ok(error)
}

type State = Product<Se3, So2>;
type Velocity = Product<Twist, So2Tangent>;
type Momentum = Product<Wrench, f64>;

fn config(c: Case, i: u16) -> Result<State, LieError> {
    Ok(Product(c.se3(i)?, c.so2(i + 3)?))
}

fn angle(c: Case, i: u16) -> f64 {
    // Restrict a joint logarithm to the open principal chart. Joint
    // branch crossings are separately exercised by group composition.
    (c.stream(i, 8).next_f64() - 0.5) * 2. * (PI - frob_lie::charts::LOG_CUT_MARGIN_RAD)
}
fn speed(c: Case, i: u16) -> Result<Velocity, LieError> {
    Ok(Product(c.twist(i)?, So2Tangent(angle(c, i + 3))))
}
fn joint(a: So2, b: So2) -> Residual {
    let z = Residual::components([a.cos(), a.sin()], [b.cos(), b.sin()], 1.);
    if a.turns() == b.turns() {
        z
    } else {
        z.worst(Residual::scalar(
            a.total_angle_rad(),
            b.total_angle_rad(),
            1.,
        ))
    }
}
fn state(a: State, b: State, floor: f64) -> Residual {
    let p = xyz(a.0.translation());
    let q = xyz(b.0.translation());
    rot(a.0.rotation(), b.0.rotation())
        .worst(joint(a.1, b.1))
        .worst(Residual::components(p, q, floor.max(norm(p)).max(norm(q))))
}
fn velocity(a: Velocity, b: Velocity) -> Residual {
    Residual::vector(a.0.to_array(), b.0.to_array()).worst(Residual::scalar(a.1.0, b.1.0, 0.))
}
fn momentum(a: Momentum, b: Momentum, scale: f64) -> Residual {
    let s = norm(a.0.to_array()).max(norm(b.0.to_array())).max(scale);
    Residual::components(a.0.to_array(), b.0.to_array(), s).worst(Residual::scalar(a.1, b.1, 0.))
}
fn push(g: State, f: Momentum) -> Momentum {
    Product(g.0.coadjoint_wrench(f.0), f.1)
}
fn mv(x: Twist) -> ExtendedTangent<1> {
    ExtendedTangent::new(x.angular, [x.linear])
}
fn mf(f: Wrench) -> ExtendedDual<1> {
    ExtendedDual {
        torque: f.torque,
        forces: [f.force],
    }
}
fn prod_scale(x: Velocity, f: Momentum) -> f64 {
    power_scale(mv(x.0), mf(f.0)).max((x.1.0 * f.1).abs())
}
fn joint_jacobian(w: So2Tangent, cay: bool) -> f64 {
    let zero = fs_ad::Dual64::<1>::constant(0.);
    let x = [zero, zero, fs_ad::Dual64::<1>::variable(w.0, 0)];
    let q = if cay {
        frob_lie::reference::so3_cay(x)
    } else {
        frob_lie::reference::so3_exp(x)
    };
    2. * (q[0].re * q[3].eps[0] - q[3].re * q[0].eps[0])
}

pub(super) fn product(c: Case) -> Verdict {
    use LawId::*;
    let g = config(c, 0)?;
    let x = speed(c, 0)?;
    let y = speed(c, 1)?;
    let f = Product(c.dual(0), c.dual(3).torque.x);
    let id = State::identity();
    let zero = Product(Twist::default(), So2Tangent(0.));
    let neg = Product(
        Twist::new(x.0.angular.scale(-1.), x.0.linear.scale(-1.)),
        So2Tangent(-x.1.0),
    );
    Ok(match c.law {
        GroupAxioms => {
            let h = config(c, 1)?;
            let k = config(c, 2)?;
            let inv = g.inverse()?;
            let component = Product(g.0.compose(h.0)?, g.1.compose(h.1)?);
            state(g.compose(h)?.compose(k)?, g.compose(h.compose(k)?)?, 0.)
                .worst(state(g.compose(id)?, g, 0.))
                .worst(state(id.compose(g)?, g, 0.))
                .worst(state(g.compose(h)?, component, 0.))
                .worst(state(g.compose(inv)?, id, norm(xyz(g.0.translation()))))
                .worst(state(inv.compose(g)?, id, norm(xyz(inv.0.translation()))))
        }
        Retraction => state(State::exp(zero)?, id, 0.)
            .worst(state(State::cay(zero)?, id, 0.))
            .worst(velocity(State::dexp(zero)?.apply_to(y), y))
            .worst(velocity(State::dcay(zero)?.apply_to(y), y))
            .worst(state(State::exp(x)?.inverse()?, State::exp(neg)?, 0.))
            .worst(state(State::cay(x)?.inverse()?, State::cay(neg)?, 0.)),
        RoundTrip => {
            let z = velocity(x, State::cay(x)?.cay_inv()?);
            let a = State::exp(x)?;
            let log = a.log()?;
            if full_turn(c) {
                z.worst(state(a, State::exp(log)?, 0.))
            } else {
                z.worst(velocity(log, x))
            }
        }
        Adjoint => {
            let h = config(c, 1)?;
            let a = g.adjoint();
            let b = h.adjoint();
            let z = g.compose(h)?.adjoint();
            let v = State::exp(x)?.adjoint().apply_to(y);
            let u = push(g, f);
            let back = Product(a.0.transpose().apply_wrench(u.0), a.1 * u.1);
            Residual::vector(z.0.m, a.0.compose(b.0).m)
                .worst(Residual::scalar(z.1, a.1 * b.1, 1.))
                .worst(tangent(mv(v.0), series(mv(x.0), mv(y.0))))
                .worst(Residual::scalar(v.1.0, y.1.0, 0.))
                .worst(momentum(back, f, norm(u.0.to_array())))
        }
        CoadjointPair => {
            let a = x.ad();
            let pushed = push(g, f);
            let back = push(g.inverse()?, pushed);
            let force_ref = Product(a.0.transpose().apply_wrench(f.0), a.1 * f.1);
            momentum(x.coad(f), force_ref, 0.)
                .worst(momentum(f, back, norm(pushed.0.to_array())))
                .worst(velocity(x.bracket(y), a.apply_to(y)))
        }
        Pairing => {
            let a = g.adjoint().apply_to(y);
            let b = push(g, f);
            Residual::scalar(
                a.pair(b).value(),
                y.pair(f).value(),
                prod_scale(a, b).max(prod_scale(y, f)),
            )
        }
        FreeBody => {
            let rate = negative(push_derivative(mv(x.0), mf(f.0)));
            let reference = Product(Wrench::new(rate.torque, rate.forces[0]), 0.);
            momentum(push(g, x.coad(f)), push(g, reference), 0.)
        }
        Jacobians => {
            let mut r = Residual::exact(0, 0);
            for (cay, op) in [(false, State::dexp(x)?), (true, State::dcay(x)?)] {
                r = r
                    .worst(Residual::vector(op.0.m, oracle::body_jacobian(x.0, cay).m))
                    .worst(Residual::scalar(op.1, joint_jacobian(x.1, cay), 1.));
            }
            r
        }
        _ => unreachable!(),
    })
}

const JOINTS: usize = 12;
type Motion = DynProduct<FactorTangent>;
type Load = DynProduct<FactorDual>;

fn machine(c: Case, i: u16) -> Result<DynProduct, LieError> {
    let mut list = vec![Factor::Se3(c.se3(i)?)];
    for j in 1..=JOINTS {
        list.push(Factor::So2(c.so2(i + 3 * j as u16)?));
    }
    Ok(DynProduct::new(list))
}

fn speeds(c: Case, i: u16, scale: f64) -> Result<Motion, LieError> {
    let v = c.twist(i)?;
    let mut list = vec![FactorTangent::Se3(Twist::new(
        v.angular.scale(scale),
        v.linear.scale(scale),
    ))];
    for j in 1..=JOINTS {
        list.push(FactorTangent::So2(So2Tangent(
            scale * angle(c, i + 3 * j as u16),
        )));
    }
    Ok(Motion::new(list))
}
fn loads(c: Case) -> Load {
    let mut list = vec![FactorDual::Se3(c.dual(0))];
    for j in 1..=JOINTS {
        list.push(FactorDual::So2(c.dual(3 * j as u16).torque.z));
    }
    Load::new(list)
}

// A wrong layout has no finite discrepancy. Preserve the first bad
// factor and both tags in the case receipt instead of aborting the run.
fn wrong_factor(component: usize, left: FactorKind, right: FactorKind) -> Residual {
    Residual {
        ulp: f64::INFINITY,
        component,
        left: left as u64,
        right: right as u64,
    }
}

fn machine_diff(a: &DynProduct, b: &DynProduct, floor: f64) -> Residual {
    assert_eq!(a.dim(), 18);
    assert_eq!(b.dim(), 18);
    assert_eq!(a.factors().len(), JOINTS + 1);
    assert_eq!(b.factors().len(), JOINTS + 1);
    let mut r = Residual::exact(0, 0);
    for (i, (x, y)) in a.factors().iter().zip(b.factors()).enumerate() {
        r = r.worst(match (*x, *y) {
            (Factor::Se3(x), Factor::Se3(y)) => state(
                Product(x, So2::identity()),
                Product(y, So2::identity()),
                floor,
            ),
            (Factor::So2(x), Factor::So2(y)) => joint(x, y),
            _ => wrong_factor(i, x.kind(), y.kind()),
        });
    }
    r
}
fn motion_diff(a: &Motion, b: &Motion) -> Residual {
    assert_eq!(a.factors().len(), JOINTS + 1);
    assert_eq!(b.factors().len(), JOINTS + 1);
    let mut r = Residual::exact(0, 0);
    for (i, (x, y)) in a.factors().iter().zip(b.factors()).enumerate() {
        r = r.worst(match (*x, *y) {
            (FactorTangent::Se3(x), FactorTangent::Se3(y)) => {
                Residual::vector(x.to_array(), y.to_array())
            }
            (FactorTangent::So2(x), FactorTangent::So2(y)) => Residual::scalar(x.0, y.0, 0.),
            _ => wrong_factor(i, x.kind(), y.kind()),
        });
    }
    r
}
fn load_diff(a: &Load, b: &Load, scale: f64) -> Residual {
    assert_eq!(a.factors().len(), JOINTS + 1);
    assert_eq!(b.factors().len(), JOINTS + 1);
    let mut r = Residual::exact(0, 0);
    for (i, (x, y)) in a.factors().iter().zip(b.factors()).enumerate() {
        r = r.worst(match (*x, *y) {
            (FactorDual::Se3(x), FactorDual::Se3(y)) => {
                momentum(Product(x, 0.), Product(y, 0.), scale)
            }
            (FactorDual::So2(x), FactorDual::So2(y)) => Residual::scalar(x, y, 0.),
            _ => wrong_factor(i, x.kind(), y.kind()),
        });
    }
    r
}
fn dyn_power_scale(v: &Motion, f: &Load) -> f64 {
    let mut scale = 0f64;
    for (x, y) in v.factors().iter().zip(f.factors()) {
        scale = scale.max(match (*x, *y) {
            (FactorTangent::Se3(x), FactorDual::Se3(y)) => power_scale(mv(x), mf(y)),
            (FactorTangent::So2(x), FactorDual::So2(y)) => (x.0 * y).abs(),
            _ => return f64::INFINITY,
        });
    }
    scale
}
fn expected_rate(c: Case, x: Twist) -> Load {
    let a = negative(push_derivative(mv(x), mf(c.dual(0))));
    let mut list = vec![FactorDual::So2(0.); JOINTS + 1];
    list[0] = FactorDual::Se3(Wrench::new(a.torque, a.forces[0]));
    Load::new(list)
}

fn dyn_jacobian(x: &Motion) -> Verdict {
    use frob_lie::FactorOperator;
    let mut r = Residual::exact(0, 0);
    for (cay, op) in [(false, DynProduct::dexp(x)?), (true, DynProduct::dcay(x)?)] {
        assert_eq!(op.factors().len(), JOINTS + 1);
        for (i, (v, m)) in x.factors().iter().zip(op.factors()).enumerate() {
            r = r.worst(match (*v, m) {
                (FactorTangent::Se3(a), FactorOperator::Se3(z)) => {
                    Residual::vector(z.m, oracle::body_jacobian(a, cay).m)
                }
                (FactorTangent::So2(a), FactorOperator::So2(z)) => {
                    Residual::scalar(*z, joint_jacobian(a, cay), 1.)
                }
                _ => wrong_factor(i, v.kind(), m.kind()),
            });
        }
    }
    Ok(r)
}

pub(super) fn dynamic(c: Case) -> Verdict {
    use LawId::*;
    let g = machine(c, 0)?;
    let x = speeds(c, 0, 1.)?;
    let v = c.twist(0)?;
    let mut kinds = [FactorKind::So2; JOINTS + 1];
    kinds[0] = FactorKind::Se3;
    let id = DynProduct::identity(&kinds);
    let mut r = match c.law {
        GroupAxioms => {
            let h = machine(c, 1)?;
            let k = machine(c, 2)?;
            let inv = g.inverse()?;
            let scale = norm(xyz(c.translation(0)));
            machine_diff(
                &g.compose(&h)?.compose(&k)?,
                &g.compose(&h.compose(&k)?)?,
                0.,
            )
            .worst(machine_diff(&g.compose(&id)?, &g, 0.))
            .worst(machine_diff(&id.compose(&g)?, &g, 0.))
            .worst(machine_diff(&g.compose(&inv)?, &id, scale))
            .worst(machine_diff(&inv.compose(&g)?, &id, scale))
        }
        Retraction => {
            let zero = speeds(c, 0, 0.)?;
            let neg = speeds(c, 0, -1.)?;
            machine_diff(&DynProduct::exp(&zero)?, &id, 0.)
                .worst(machine_diff(&DynProduct::cay(&zero)?, &id, 0.))
                .worst(motion_diff(&DynProduct::dexp(&zero)?.apply(&x)?, &x))
                .worst(motion_diff(&DynProduct::dcay(&zero)?.apply(&x)?, &x))
                .worst(machine_diff(
                    &DynProduct::exp(&x)?.inverse()?,
                    &DynProduct::exp(&neg)?,
                    0.,
                ))
                .worst(machine_diff(
                    &DynProduct::cay(&x)?.inverse()?,
                    &DynProduct::cay(&neg)?,
                    0.,
                ))
        }
        RoundTrip => {
            let cay = motion_diff(&DynProduct::cay(&x)?.cay_inv()?, &x);
            let exp = DynProduct::exp(&x)?;
            let log = exp.log()?;
            if full_turn(c) {
                cay.worst(machine_diff(&exp, &DynProduct::exp(&log)?, 0.))
            } else {
                cay.worst(motion_diff(&log, &x))
            }
        }
        Adjoint => {
            let h = machine(c, 1)?;
            let y = speeds(c, 2, 1.)?;
            let a = g.adjoint().apply(&h.adjoint().apply(&y)?)?;
            let b = g.compose(&h)?.adjoint().apply(&y)?;
            let acted = DynProduct::exp(&x)?.adjoint().apply(&y)?;
            let mut expected = y.factors().to_vec();
            let s = series(mv(v), mv(c.twist(2)?));
            expected[0] = FactorTangent::Se3(Twist::new(s.angular, s.linear[0]));
            motion_diff(&a, &b).worst(motion_diff(&acted, &Motion::new(expected)))
        }
        CoadjointPair => {
            let f = loads(c);
            let pushed = g.coadjoint(&f)?;
            let back = g.inverse()?.coadjoint(&pushed)?;
            let FactorDual::Se3(w) = pushed.factors()[0] else {
                return Ok(wrong_factor(0, FactorKind::Se3, pushed.factors()[0].kind()));
            };
            let y = speeds(c, 1, 1.)?;
            load_diff(&back, &f, norm(w.to_array()))
                .worst(load_diff(&x.coad(&f)?, &expected_rate(c, v), 0.))
                .worst(motion_diff(&x.bracket(&y)?, &x.ad().apply(&y)?))
        }
        Pairing => {
            let y = speeds(c, 1, 1.)?;
            let f = loads(c);
            let a = g.adjoint().apply(&y)?;
            let b = g.coadjoint(&f)?;
            Residual::scalar(
                a.pair(&b)?.value(),
                y.pair(&f)?.value(),
                dyn_power_scale(&a, &b).max(dyn_power_scale(&y, &f)),
            )
        }
        FreeBody => {
            let f = loads(c);
            load_diff(
                &g.coadjoint(&x.coad(&f)?)?,
                &g.coadjoint(&expected_rate(c, v))?,
                0.,
            )
        }
        Jacobians => dyn_jacobian(&x)?,
        _ => unreachable!(),
    };
    // The first two runtime factors must agree with a typed product
    // in exactly the same order. Keep each factor’s own law visible.
    let typed: State = State::from_factors(&g.factors()[..2])?;
    let expected = config(c, 0)?;
    r = r.worst(state(typed, expected, 0.));
    Ok(r)
}

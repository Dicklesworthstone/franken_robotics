//! One semi-implicit step of the four-legged design linearized at stance.
//! The torso can rotate about each axis. Point feet carry mass, so the
//! 15-by-15 system couples the hip, knee and torso rates. Twelve independent
//! odd oscillators would be equivariant even under both incorrect tables.

use super::{Action, Error};
use crate::symmetry::fixtures::leg_design;
use frob_algebra::group::context::{Anchor, BodyLayout};
use frob_algebra::{DenseMatrix, SignedPermOp, solve_dense};
use frob_core::qty::Ratio;

const N: usize = 15;
const DT: f64 = 0.001;

/// Negative controls are available only on this comparison. The
/// production channel constructor has no override for a supplied sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepControl {
    Computed,
    FlipAll,
    FlipNone,
}

fn axis_cross(axis: usize, sign: i8, [x, y, z]: [f64; 3]) -> [f64; 3] {
    let v = match axis {
        0 => [0., -z, y],
        1 => [z, 0., -x],
        _ => [-y, x, 0.],
    };
    v.map(|u| u * f64::from(sign))
}

fn mass(body: &BodyLayout) -> Result<DenseMatrix, Error> {
    let mut m = DenseMatrix::zeros(N, N);
    for (i, moment) in body.chassis_moments.iter().enumerate() {
        m.set(i, i, *moment as f64 * 0.01);
    }
    for (k, site) in body.sites.iter().enumerate() {
        let Anchor::Grid(hip) = site.at else {
            return Err(Error::Invalid("expected Cartesian leg"));
        };
        let mut foot = hip.map(|x| x as f64 * 1e-6);
        foot[2] -= 0.4;
        let mut jac = [[0.; 3]; N];
        for (i, col) in jac[..3].iter_mut().enumerate() {
            *col = axis_cross(i, 1, foot);
        }
        for (j, joint) in site.joints.iter().enumerate() {
            let i = 3 + 3 * k + j;
            let arm = if j == 2 { 0.2 } else { 0.4 };
            jac[i] = axis_cross(joint.axis.axis, joint.axis.sign, [0., 0., -arm]);
            m.set(i, i, 0.008);
        }
        for (i, a) in jac.iter().enumerate() {
            for (j, b) in jac.iter().enumerate() {
                let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
                m.set(i, j, m.get(i, j) + 0.32 * dot);
            }
        }
    }
    Ok(m)
}

fn advance(
    body: &BodyLayout,
    m: &DenseMatrix,
    q: &[f64; N],
    v: &[f64; N],
    u: &[f64; 12],
) -> Result<([f64; N], [f64; N]), Error> {
    let mut torque = std::array::from_fn::<_, N, _>(|i| -0.8 * q[i] - 0.14 * v[i]);
    let joints = body.sites.iter().flat_map(|site| &site.joints);
    for ((tau, joint), motor) in torque[3..].iter_mut().zip(joints).zip(u) {
        *tau += f64::from(joint.gear) * motor;
    }
    let a = solve_dense(m, &torque)?;
    let rates = std::array::from_fn(|i| v[i] + DT * a[i]);
    Ok((std::array::from_fn(|i| q[i] + DT * rates[i]), rates))
}

/// Max discrepancy across torso/leg angles and rates in one coupled step,
/// normalized by one radian and one radian per second, respectively.
pub fn step_residual(control: StepControl) -> Result<Ratio, Error> {
    let group = leg_design("quad-sym")?;
    let body = group.mechanical().layout();
    let mirror = Action::new(&group, 1)?;
    let p = mirror.cartesian()?;
    let m = mass(body)?;
    let flip = |map: &SignedPermOp, src: &[f64], dst: &mut [f64]| {
        for ((&j, &s), x) in map.perm.iter().zip(&map.signs).zip(src) {
            let sign = match control {
                StepControl::Computed => s,
                StepControl::FlipAll => -1,
                StepControl::FlipNone => 1,
            };
            dst[j] = f64::from(sign) * x;
        }
    };
    let state = |map: &SignedPermOp, x: &[f64; N]| -> Result<[f64; N], Error> {
        let mut y = [0.; N];
        for (j, e) in [[1, 0, 0], [0, 1, 0], [0, 0, 1]].into_iter().enumerate() {
            let column = p
                .axial_exact(e)
                .ok_or(Error::Invalid("unrepresentable torso mirror"))?;
            for (dest, s) in y[..3].iter_mut().zip(column) {
                *dest += x[j] * s as f64;
            }
        }
        flip(map, &x[3..], &mut y[3..]);
        Ok(y)
    };
    let q = std::array::from_fn(|i| 0.013 * (i as f64 - 6.));
    let v = std::array::from_fn(|i| 0.021 * (i as f64 - 3.));
    let u = std::array::from_fn(|i| 0.04 * (i as f64 - 1.));
    let mut gu = [0.; 12];
    flip(mirror.actuators(), &u, &mut gu);
    let (x, dx) = advance(body, &m, &q, &v, &u)?;
    let (y, dy) = advance(
        body,
        &m,
        &state(mirror.positions(), &q)?,
        &state(mirror.velocities(), &v)?,
        &gu,
    )?;
    let mut residual = 0f64;
    for (expected, actual) in [
        (state(mirror.positions(), &x)?, y),
        (state(mirror.velocities(), &dx)?, dy),
    ] {
        for (a, b) in expected.into_iter().zip(actual) {
            let delta = (a - b).abs();
            if !delta.is_finite() {
                return Err(Error::Invalid("nonfinite parity step"));
            }
            residual = residual.max(delta);
        }
    }
    Ok(Ratio::new(residual))
}

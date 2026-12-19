//! Every random dimension is addressed by (seed, law, case, component,
//! distribution). Asking for a new dual cannot move any group sample.

use super::{Group, LawId, LawSpec, Ops};
use crate::{LieError, Quat, Se3, So2, So3, Twist, Vec3, Wrench, charts::LOG_CUT_MARGIN_RAD};
use fs_math::det::no_fma as det;
use fs_rand::{Stream, StreamKey};
use std::f64::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boundary {
    Identity,
    HalfTurn(u8),
    DiagonalHalfTurn,
    Small(u8),
    ZeroAngle,
    LargeTranslation,
    ZeroTranslation,
    RawSign(bool),
    ZeroTie(u8, bool),
    NegativeZero,
    NearPi(u8, bool),
    Translation33,
    FullTurn33,
    PlanarCut,
    PlanarBefore,
    PlanarAfter,
}

const SO3: &[Boundary] = &{
    use Boundary::*;
    [
        Identity,
        HalfTurn(0),
        HalfTurn(1),
        HalfTurn(2),
        DiagonalHalfTurn,
        Small(26),
        Small(40),
        Small(52),
        ZeroAngle,
        LargeTranslation,
        ZeroTranslation,
        RawSign(false),
        RawSign(true),
        ZeroTie(0, false),
        ZeroTie(0, true),
        ZeroTie(1, false),
        ZeroTie(1, true),
        ZeroTie(2, false),
        ZeroTie(2, true),
        NegativeZero,
        NearPi(4, false),
        NearPi(4, true),
        NearPi(10, false),
        NearPi(10, true),
        NearPi(20, false),
        NearPi(20, true),
        NearPi(30, false),
        NearPi(30, true),
    ]
};
const PLANAR: &[Boundary] = &{
    use Boundary::*;
    [
        Identity,
        PlanarCut,
        PlanarBefore,
        PlanarAfter,
        Small(26),
        Small(40),
        Small(52),
        ZeroAngle,
        LargeTranslation,
        ZeroTranslation,
        NegativeZero,
    ]
};

pub fn boundaries(group: Group) -> impl Iterator<Item = Boundary> {
    let (common, extra): (&[Boundary], &[Boundary]) = match group {
        Group::So2 | Group::Se2 => (PLANAR, &[]),
        Group::So3 | Group::Isometry => (SO3, &[]),
        Group::Discrete => (&[], &[]),
        Group::Se3 | Group::Product | Group::DynProduct | Group::Extended(_) => {
            (SO3, &[Boundary::Translation33, Boundary::FullTurn33])
        }
    };
    common.iter().chain(extra).copied()
}

#[derive(Clone, Copy, Debug)]
pub struct Case {
    pub index: u32,
    pub seed: u64,
    pub law: LawId,
    pub group: Group,
    pub boundary: Option<Boundary>,
    pub ops: Ops,
}

fn axis(i: u8) -> Vec3 {
    let mut xyz = [0.; 3];
    xyz[usize::from(i)] = 1.;
    Vec3::new(xyz[0], xyz[1], xyz[2])
}
fn direction(rng: &mut Stream) -> Vec3 {
    loop {
        let v = Vec3::new(rng.next_normal(), rng.next_normal(), rng.next_normal());
        let length = v.norm();
        if length > 0. && length.is_finite() {
            return v.scale(1. / length);
        }
    }
}
fn log_uniform(lo: f64, hi: f64, rng: &mut Stream) -> f64 {
    let a = det::ln(lo);
    det::exp(a + rng.next_f64() * (det::ln(hi) - a))
}

impl Case {
    pub fn at(spec: LawSpec, index: u32) -> Self {
        let boundary = if index as usize >= SO3.len() + 2 {
            None
        } else {
            boundaries(spec.group).nth(index as usize)
        };
        Self {
            index,
            seed: spec.seed,
            law: spec.id,
            group: spec.group,
            boundary,
            ops: spec.ops,
        }
    }

    /// The boundary is the first factor. Companion factors use independent
    /// streams even at the identity, so noncommuting controls remain live.
    fn special(self, component: u16) -> Option<Boundary> {
        if component == 0 { self.boundary } else { None }
    }

    pub fn stream(self, component: u16, channel: u8) -> Stream {
        StreamKey {
            seed: self.seed,
            kernel: (self.law as u32) << 24 | u32::from(component) << 8 | u32::from(channel),
            tile: self.index,
        }
        .stream()
    }

    pub fn raw_quat(self, component: u16) -> Quat {
        use Boundary::*;
        match self.special(component) {
            Some(HalfTurn(i) | ZeroTie(i, false)) => {
                let Vec3 { x, y, z } = axis(i);
                Quat { w: 0., x, y, z }
            }
            Some(ZeroTie(i, true)) => {
                let Vec3 { x, y, z } = axis(i).scale(-1.);
                Quat { w: 0., x, y, z }
            }
            Some(DiagonalHalfTurn) => {
                let v = 1. / det::sqrt(3.);
                Quat {
                    w: 0.,
                    x: v,
                    y: v,
                    z: v,
                }
            }
            Some(RawSign(negative)) => {
                let x = if negative { -0.5 } else { 0.5 };
                Quat {
                    w: x,
                    x,
                    y: x,
                    z: x,
                }
            }
            Some(NegativeZero) => Quat {
                w: 1.,
                x: -0.,
                y: 0.,
                z: -0.,
            },
            Some(Small(k)) => Quat::from_axis_angle(axis(0), 2_f64.powi(-i32::from(k))),
            Some(NearPi(k, positive)) => {
                let offset = 2_f64.powi(-i32::from(k));
                Quat::from_axis_angle(axis(1), PI + if positive { offset } else { -offset })
            }
            Some(ZeroTranslation) => Quat::from_axis_angle(axis(2), 0.75),
            Some(_) => Quat::identity(),
            None => {
                let mut rng = self.stream(component, 0);
                loop {
                    let [w, x, y, z] = std::array::from_fn(|_| rng.next_normal());
                    let n = det::sqrt(w * w + x * x + y * y + z * z);
                    if n > 0. && n.is_finite() {
                        return Quat {
                            w: w / n,
                            x: x / n,
                            y: y / n,
                            z: z / n,
                        };
                    }
                }
            }
        }
    }

    pub fn so3(self, component: u16) -> Result<So3, LieError> {
        Ok(So3::try_from_quat(self.raw_quat(component))?)
    }
    pub fn so2(self, component: u16) -> Result<So2, LieError> {
        use Boundary::*;
        match self.special(component) {
            Some(PlanarCut) => So2::try_from_unit_complex(-1., 0., 0),
            Some(PlanarBefore) => So2::try_from_unit_complex(-1., f64::from_bits(1), 0),
            Some(PlanarAfter) => So2::try_from_unit_complex(-1., -f64::from_bits(1), 0),
            Some(NegativeZero) => So2::try_from_unit_complex(1., -0., 0),
            Some(Small(k)) => So2::from_angle(2_f64.powi(-i32::from(k))),
            Some(ZeroTranslation) => So2::from_angle(0.75),
            Some(_) => So2::from_angle(0.),
            None => So2::from_angle(TAU * (self.stream(component, 1).next_f64() - 0.5)),
        }
    }
    pub fn translation(self, component: u16) -> Vec3 {
        use Boundary::*;
        match self.special(component) {
            Some(LargeTranslation) => Vec3::new(1e6, 0., 0.),
            Some(Translation33 | FullTurn33) => Vec3::new(33., 0., 0.),
            Some(ZeroAngle) => Vec3::new(-0.5, 0.25, 1.),
            Some(_) => Vec3::default(),
            None => {
                let mut rng = self.stream(component, 2);
                direction(&mut rng).scale(log_uniform(1e-6, 1e6, &mut rng))
            }
        }
    }
    pub fn se3(self, component: u16) -> Result<Se3, LieError> {
        Ok(Se3::from_parts(
            self.so3(component)?,
            self.translation(component),
        )?)
    }
    pub fn twist(self, component: u16) -> Result<Twist, LieError> {
        let phi = match self.special(component) {
            Some(Boundary::FullTurn33) => Vec3::new(0., 0., TAU),
            Some(_) if matches!(self.group, Group::So2 | Group::Se2) => {
                Vec3::new(0., 0., self.so2(component)?.principal_angle_rad())
            }
            Some(_) => self.so3(component)?.log().angular,
            None => {
                let mut rng = self.stream(component, 3);
                direction(&mut rng).scale(log_uniform(
                    2_f64.powi(-40),
                    PI - LOG_CUT_MARGIN_RAD,
                    &mut rng,
                ))
            }
        };
        Ok(Twist::new(phi, self.translation(component)))
    }
    pub fn dual(self, component: u16) -> Wrench {
        let mut rng = self.stream(component, 4);
        let mut sample = || direction(&mut rng).scale(log_uniform(1e-6, 1e6, &mut rng));
        Wrench::new(sample(), sample())
    }
}

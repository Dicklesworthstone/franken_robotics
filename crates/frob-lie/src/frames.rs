//! Frame-indexed rigid motions and their two distinct actions on loads.
//!
//! A transform reads from right to left. Its source frame is the frame
//! of the argument. A pullback takes a load in the destination frame.
//!
//! ```
//! use frob_lie::{Se3, Twist, Wrench, frames::*};
//! enum World {} impl Frame for World {}
//! enum Tool {} impl Frame for Tool {}
//! let g = Transform::<World, Tool>::new(Se3::identity());
//! let x = TwistIn::new(Twist::zero());
//! let w = WrenchIn::new(Wrench::new(x.raw().angular, x.raw().linear));
//! let a = g.compose(g.inverse()?)?;
//! let y = g.twist_map().apply(x);
//! let load = g.wrench_pushforward().apply(w);
//! assert_eq!(pair(load, y + y).value(), 0.);
//! assert_eq!(g.wrench_pullback().apply(load)?.raw(), w.raw());
//! # Ok::<(), frob_lie::LieError>(())
//! ```
//!
//! Both sides of a composition must name the same intermediate frame.
//! ```compile_fail,E0308
//! use frob_lie::frames::*;
//! fn chain<A: Frame, B: Frame, C: Frame, D: Frame>(ab: Transform<A,B>, cd: Transform<C,D>) {
//!     let _ = ab.compose(cd);
//! }
//! ```
//!
//! Addition and power pairing require equal frames.
//! ```compile_fail,E0308
//! use frob_lie::frames::*;
//! fn add<B: Frame, C: Frame>(b: TwistIn<B>, c: TwistIn<C>) { let _ = b + c; }
//! ```
//! ```compile_fail,E0308
//! use frob_lie::frames::*;
//! fn power<A: Frame,B: Frame>(w: WrenchIn<A>, v: TwistIn<B>) { let _ = pair(w,v); }
//! ```
//!
//! A wrench has its own moment-arm term, and the direction matters.
//! ```compile_fail,E0308
//! use frob_lie::frames::*;
//! fn wrong<A: Frame,B: Frame>(m: TwistMap<A,B>, w: WrenchIn<B>) { m.apply(w); }
//! ```
//! ```compile_fail,E0308
//! use frob_lie::frames::*;
//! fn push<A: Frame,B: Frame>(_: WrenchPushforward<A,B>) {}
//! fn wrong<A: Frame,B: Frame>(g: Transform<A,B>) { push(g.wrench_pullback()); }
//! ```

use crate::{LieAlgebra, LieError, Se3, Se3Ops, Twist, Vec3, Wrench};
use core::{
    fmt,
    marker::PhantomData,
    ops::{Add, Mul},
};
use frob_core::qty::Power;

/// Use a distinct marker for each compile-time coordinate frame.
pub trait Frame: 'static {}

// An invariant marker also prevents subtyping a frame through a function
// pointer. Copying a physical value requires no bounds on its marker.
type In<F> = PhantomData<fn(F) -> F>;

macro_rules! in_frame {
    ($(#[$attr:meta])* $name:ident, $value:ty) => {
        $(#[$attr])*
        #[repr(transparent)]
        pub struct $name<F: Frame>($value, In<F>);
        impl<F: Frame> Copy for $name<F> {}
        impl<F: Frame> Clone for $name<F> {
            fn clone(&self) -> Self { *self }
        }
        impl<F: Frame> fmt::Debug for $name<F> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_tuple(stringify!($name)).field(&self.0).finish()
            }
        }
        impl<F: Frame> PartialEq for $name<F> {
            fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
        }
        impl<F: Frame> $name<F> {
            #[must_use]
            pub const fn new(value: $value) -> Self { Self(value, PhantomData) }
            /// Strip the tag at a validated kernel boundary.
            #[must_use]
            pub const fn raw(self) -> $value { self.0 }
        }
    };
}

in_frame!(
    /// Spatial velocity about the frame origin, angular first.
    TwistIn,
    Twist
);
in_frame!(
    /// Torque about the frame origin and total force.
    WrenchIn,
    Wrench
);
in_frame!(
    /// Position relative to the frame origin.
    PointIn,
    Vec3
);
in_frame!(
    /// A force with no attached point of application.
    ForceIn,
    Vec3
);
in_frame!(
    /// Linear velocity at a point.
    VelocityIn,
    Vec3
);

impl<F: Frame> Add for TwistIn<F> {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::new(self.0.plus(rhs.0))
    }
}
impl<F: Frame> Add for WrenchIn<F> {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::new(Wrench::new(
            self.0.torque + rhs.0.torque,
            self.0.force + rhs.0.force,
        ))
    }
}

impl<F: Frame> TwistIn<F> {
    #[must_use]
    pub fn at(self, point: PointIn<F>) -> VelocityIn<F> {
        VelocityIn::new(self.0.linear + self.0.angular.cross(point.0))
    }
    #[must_use]
    pub fn bracket(self, rhs: Self) -> Self {
        Self::new(LieAlgebra::bracket(self.0, rhs.0))
    }
}
impl<F: Frame> ForceIn<F> {
    #[must_use]
    pub fn at(self, point: PointIn<F>) -> WrenchIn<F> {
        WrenchIn::new(Wrench::new(point.0.cross(self.0), self.0))
    }
    #[must_use]
    pub fn power(self, velocity: VelocityIn<F>) -> Power {
        Power::new(self.0.dot(velocity.0))
    }
}

/// Mechanical power at a common reference origin.
#[must_use]
pub fn pair<F: Frame>(load: WrenchIn<F>, motion: TwistIn<F>) -> Power {
    motion.0.pair(load.0)
}

// Retain the untagged host product bit for bit whenever it is admitted.
// For opposing long moment arms, multiplying the motors directly can
// leave an ideal-component roundoff term on the scale of the *inputs*
// while the unit check quite properly uses the near-zero output shift.
pub(crate) fn compose_pose(lhs: Se3, rhs: Se3) -> Result<Se3, LieError> {
    match lhs.compose(rhs) {
        Ok(motor) => return Ok(motor),
        Err(crate::GaError::NotUnit { .. }) => {}
        Err(e) => return Err(e.into()),
    }
    // Re-evaluate the group law in components. This neither projects
    // the rejected motor nor normalizes the two input rotations.
    let rotation = lhs.rotation();
    let shift = lhs.translation() + rotation.rotate(rhs.translation())?;
    Ok(Se3::from_parts(rotation.compose(rhs.rotation())?, shift)?)
}

/// The pose of B in A. Composition uses (RS, p + Rq). Both the rotation
/// and the resulting motor must pass the host's numerical checks.
#[repr(transparent)]
pub struct Transform<A: Frame, B: Frame>(Se3, In<(A, B)>);
impl<A: Frame, B: Frame> Copy for Transform<A, B> {}
impl<A: Frame, B: Frame> Clone for Transform<A, B> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<A: Frame, B: Frame> fmt::Debug for Transform<A, B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Transform").field(&self.0).finish()
    }
}
impl<A: Frame, B: Frame> Transform<A, B> {
    #[must_use]
    pub const fn new(pose: Se3) -> Self {
        Self(pose, PhantomData)
    }
    #[must_use]
    pub const fn raw(self) -> Se3 {
        self.0
    }
    pub fn compose<C: Frame>(self, rhs: Transform<B, C>) -> Result<Transform<A, C>, LieError> {
        Ok(Transform::new(compose_pose(self.0, rhs.0)?))
    }
    pub fn inverse(self) -> Result<Transform<B, A>, LieError> {
        Ok(Transform::new(self.0.inverse()?))
    }
    pub fn act(self, point: PointIn<B>) -> Result<PointIn<A>, LieError> {
        Ok(PointIn::new(self.0.transform_point_lie(point.0)?))
    }
    #[must_use]
    pub const fn twist_map(self) -> TwistMap<A, B> {
        TwistMap(self)
    }
    #[must_use]
    pub const fn wrench_pushforward(self) -> WrenchPushforward<A, B> {
        WrenchPushforward(self)
    }
    #[must_use]
    pub const fn wrench_pullback(self) -> WrenchPullback<A, B> {
        WrenchPullback(self)
    }
}

impl<F: Frame> Transform<F, F> {
    #[must_use]
    pub fn identity() -> Self {
        Self::new(Se3::identity())
    }
}
impl<A: Frame, B: Frame, C: Frame> Mul<Transform<B, C>> for Transform<A, B> {
    type Output = Result<Transform<A, C>, LieError>;
    fn mul(self, rhs: Transform<B, C>) -> Self::Output {
        self.compose(rhs)
    }
}

/// Adjoint on motions.
#[repr(transparent)]
pub struct TwistMap<A: Frame, B: Frame>(Transform<A, B>);
pub type AdjointMap<A, B> = TwistMap<A, B>;
/// Inverse transpose on loads, along the transform.
#[repr(transparent)]
pub struct WrenchPushforward<A: Frame, B: Frame>(Transform<A, B>);
/// Transpose on loads, opposite the transform.
#[repr(transparent)]
pub struct WrenchPullback<A: Frame, B: Frame>(Transform<A, B>);

impl<A: Frame, B: Frame> TwistMap<A, B> {
    #[inline]
    #[must_use]
    pub fn apply(&self, x: TwistIn<B>) -> TwistIn<A> {
        TwistIn::new(self.0.raw().adjoint_twist(x.0))
    }
}
impl<A: Frame, B: Frame> WrenchPushforward<A, B> {
    #[inline]
    #[must_use]
    pub fn apply(&self, w: WrenchIn<B>) -> WrenchIn<A> {
        WrenchIn::new(self.0.raw().coadjoint_wrench(w.0))
    }
}
impl<A: Frame, B: Frame> WrenchPullback<A, B> {
    #[inline]
    pub fn apply(&self, w: WrenchIn<A>) -> Result<WrenchIn<B>, LieError> {
        Ok(WrenchIn::new(self.0.raw().pullback_wrench(w.0)?))
    }
}

/// A run-time identifier scoped to one compiled model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameTag(pub u32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FrameError {
    FrameMismatch { expected: FrameTag, found: FrameTag },
    JointCount { expected: usize, found: usize },
    NonFinite,
    Pose(LieError),
}
pub use FrameError::FrameMismatch;
impl From<LieError> for FrameError {
    fn from(e: LieError) -> Self {
        Self::Pose(e)
    }
}
impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FrameMismatch { expected, found } => {
                write!(f, "expected frame {}, got {}", expected.0, found.0)
            }
            Self::JointCount { expected, found } => {
                write!(f, "expected {expected} joint values, got {found}")
            }
            Self::NonFinite => f.write_str("non-finite Jacobian input or output"),
            Self::Pose(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for FrameError {}

impl FrameTag {
    fn check(self, found: Self) -> Result<(), FrameError> {
        if self == found {
            Ok(())
        } else {
            Err(FrameMismatch {
                expected: self,
                found,
            })
        }
    }
    #[must_use]
    pub fn with<T>(self, value: T) -> Tagged<T> {
        Tagged { frame: self, value }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tagged<T> {
    pub frame: FrameTag,
    pub value: T,
}

/// For model assembly. Resolve tags here, before entering an untagged loop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TaggedTransform {
    pub a: FrameTag,
    pub b: FrameTag,
    pub motor: Se3,
}

impl TaggedTransform {
    pub fn compose_checked(self, rhs: Self) -> Result<Self, FrameError> {
        self.b.check(rhs.a)?;
        Ok(Self {
            a: self.a,
            b: rhs.b,
            motor: compose_pose(self.motor, rhs.motor)?,
        })
    }
    pub fn act(self, point: Tagged<Vec3>) -> Result<Tagged<Vec3>, FrameError> {
        self.b.check(point.frame)?;
        Ok(self.a.with(self.motor.transform_point_lie(point.value)?))
    }
    pub fn twist(self, x: Tagged<Twist>) -> Result<Tagged<Twist>, FrameError> {
        self.b.check(x.frame)?;
        Ok(self.a.with(self.motor.adjoint_twist(x.value)))
    }
    pub fn pushforward(self, w: Tagged<Wrench>) -> Result<Tagged<Wrench>, FrameError> {
        self.b.check(w.frame)?;
        Ok(self.a.with(self.motor.coadjoint_wrench(w.value)))
    }
    pub fn pullback(self, w: Tagged<Wrench>) -> Result<Tagged<Wrench>, FrameError> {
        self.a.check(w.frame)?;
        Ok(self.b.with(self.motor.pullback_wrench(w.value)?))
    }
}

fn finite(xs: &[f64]) -> Result<(), FrameError> {
    if xs.iter().all(|x| x.is_finite()) {
        Ok(())
    } else {
        Err(FrameError::NonFinite)
    }
}
fn finite_vector(v: Vec3) -> Result<(), FrameError> {
    finite(&[v.x, v.y, v.z])
}

fn rates(columns: usize, values: &[f64]) -> Result<(), FrameError> {
    if columns != values.len() {
        return Err(FrameError::JointCount {
            expected: columns,
            found: values.len(),
        });
    }
    finite(values)
}

/// Generalized forces in the Jacobian's column order.
#[derive(Clone, Debug, PartialEq)]
pub struct JointForces(Vec<f64>);
impl JointForces {
    fn checked(v: Vec<f64>) -> Result<Self, FrameError> {
        finite(&v)?;
        Ok(Self(v))
    }
    #[must_use]
    pub fn as_slice(&self) -> &[f64] {
        &self.0
    }
    pub fn power(&self, q_dot: &[f64]) -> Result<Power, FrameError> {
        rates(self.0.len(), q_dot)?;
        let value = self.0.iter().zip(q_dot).map(|(a, b)| a * b).sum();
        finite(&[value])?;
        Ok(Power::new(value))
    }
}

/// Space screw columns about the origin of F.
pub struct ScrewJacobian<F: Frame>(Vec<TwistIn<F>>);
impl<F: Frame> ScrewJacobian<F> {
    pub fn new(columns: Vec<TwistIn<F>>) -> Result<Self, FrameError> {
        for column in &columns {
            finite(&column.0.to_array())?;
        }
        Ok(Self(columns))
    }
    #[must_use]
    pub fn columns(&self) -> &[TwistIn<F>] {
        &self.0
    }
    pub fn apply(&self, q_dot: &[f64]) -> Result<TwistIn<F>, FrameError> {
        rates(self.0.len(), q_dot)?;
        let x = self
            .0
            .iter()
            .zip(q_dot)
            .fold(Twist::zero(), |sum, (col, rate)| {
                sum.plus(col.0.scale(*rate))
            });
        finite(&x.to_array())?;
        Ok(TwistIn::new(x))
    }
    pub fn transpose_apply(&self, load: WrenchIn<F>) -> Result<JointForces, FrameError> {
        finite(&load.0.to_array())?;
        JointForces::checked(self.0.iter().map(|&x| pair(load, x).value()).collect())
    }
    /// Each linear column at p includes the velocity from its angular part.
    pub fn at(&self, point: PointIn<F>) -> Result<PointJacobian<F>, FrameError> {
        finite_vector(point.0)?;
        let mut columns = Vec::with_capacity(self.0.len());
        for &screw in &self.0 {
            let col = screw.at(point);
            finite_vector(col.0)?;
            columns.push(col);
        }
        Ok(PointJacobian { point, columns })
    }
}

/// Point velocities at one specific tool point in F. Only a force pairs
/// with these columns. A moment about the origin requires the screw map.
pub struct PointJacobian<F: Frame> {
    point: PointIn<F>,
    columns: Vec<VelocityIn<F>>,
}
impl<F: Frame> PointJacobian<F> {
    #[must_use]
    pub fn point(&self) -> PointIn<F> {
        self.point
    }
    #[must_use]
    pub fn columns(&self) -> &[VelocityIn<F>] {
        &self.columns
    }
    pub fn apply(&self, q_dot: &[f64]) -> Result<VelocityIn<F>, FrameError> {
        rates(self.columns.len(), q_dot)?;
        let v = self
            .columns
            .iter()
            .zip(q_dot)
            .fold(Vec3::new(0., 0., 0.), |sum, (col, rate)| {
                sum + col.0.scale(*rate)
            });
        finite_vector(v)?;
        Ok(VelocityIn::new(v))
    }
    pub fn transpose_apply(&self, force: ForceIn<F>) -> Result<JointForces, FrameError> {
        finite_vector(force.0)?;
        JointForces::checked(self.columns.iter().map(|v| v.0.dot(force.0)).collect())
    }
}

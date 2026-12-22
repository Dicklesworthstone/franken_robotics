#![forbid(unsafe_code)]

//! Marrow Lie-theoretic vocabulary: `LieGroup` and `LieAlgebra` traits,
//! `SO(3)` and `SE(3)` bound directly onto `fs-ga` (ADR-MARROW-01),
//! the infinitesimal coadjoint `coad` (ADR-MARROW-05), and generic `fs_ad::Real`
//! reference kernels (`BD-010`).
//!
//! # Mutation guard (N38b-04, RC2-43)
//!
//! Negative-control defects (`twist-swap`, `ad-inverse`, `bracket-swap`,
//! `coadjoint-inverse`, and later Marrow controls) are compiled only under the
//! opt-in `planted` feature (which implies `conformance`, selected at runtime
//! via `FROB_PLANTED=frob-lie/<id>`), are never enabled by default, and fail
//! compilation under release builds (`not(debug_assertions)`).

#[cfg(all(
    any(feature = "conformance", feature = "planted"),
    not(debug_assertions)
))]
compile_error!(
    "frob-lie: feature `conformance` / `planted` (and its negative-control defects) is forbidden under release builds (N38b-04, RC2-43)."
);

pub mod charts;
pub mod connection;
pub mod extended;
pub mod frames;
pub mod isometry;
#[cfg(feature = "planted")]
pub mod planted;
pub mod predicates;
pub mod product;
pub mod reference;
pub mod se2;
pub mod se3;
pub mod so2;
pub mod so3;
pub mod steps;
pub mod subgroups;
#[cfg(feature = "testkit")]
pub mod testkit;
pub mod traits;

// ADR-MARROW-01: re-export `fs-ga` host representation directly; define no
// duplicate vector, quaternion, or pose structs in `frob-lie`.
pub use fs_ga::{GaError, Mat3, Mat6, Motor, Quat, Se3, So3, So3Tangent, Twist, Vec3, Wrench};

/// Even-grade PGA blade indices `(1, e23, e31, e12, e01, e02, e03, e0123)`
/// stored inside `fs_ga::Motor` (`fs_ga::Pga([f64; 16])`).
pub const MOTOR_EVEN_BLADES: [usize; 8] = [0, 3, 5, 6, 9, 10, 12, 15];

/// Unit-versor tolerance enforced by `fs-ga` (`4e-12`).
pub const UNIT_TOLERANCE: f64 = 4.0e-12;

pub use charts::{ChartCut, RotationChart};
pub use extended::{ExtendedDual, ExtendedOperator, ExtendedPose, ExtendedTangent};
pub use frames::{
    AdjointMap, ForceIn, Frame, FrameError, FrameMismatch, FrameTag, JointForces, PointIn,
    PointJacobian, ScrewJacobian, Tagged, TaggedTransform, Transform, TwistIn, TwistMap,
    VelocityIn, WrenchIn, WrenchPullback, WrenchPushforward, pair,
};
pub use frob_core::exact;
pub use isometry::{AxisConvention, Isometry, IsometryError, JointSign, MirroredJoint, Parity};
pub use product::{
    ApplyTangent, DynProduct, Factor, FactorDual, FactorKind, FactorOperator, FactorTangent,
    FromFactors, Product,
};
pub use se2::{Se2, Se2Tangent, Se2Wrench};
pub use se3::{Se3Ops, twist, wrench};
pub use so2::{So2, So2Tangent};
pub use so3::So3Ops;
pub use steps::{
    CAYLEY_BOUND_SQUARED, CAYLEY_BOUND_SQUARED_BITS, CayleyBound, CayleySubdivisionLimit, cay_step,
    cayley_admitted,
};
pub use subgroups::{
    ClassifyError, ClosureWitness, Coordinate, HerveClass, JointMap, JointSubgroup, JointVerdict,
    MapError, NormalForm, ScrewBasis, classify,
};
pub use traits::{FactorFailure, LieAlgebra, LieError, LieGroup};

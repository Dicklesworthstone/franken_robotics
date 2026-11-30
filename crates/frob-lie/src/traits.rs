//! Core Lie-group and Lie-algebra traits and error vocabulary (`BD-010`).

use core::fmt;

use frob_core::qty::Power;
use fs_ga::GaError;

use crate::charts::ChartCut;
use crate::steps::{CayleyBound, CayleySubdivisionLimit};

/// Error returned by fallible Lie-group operations in `frob-lie`.
///
/// Wraps `fs_ga::GaError` directly so non-finite inputs, degenerate norms, and
/// off-manifold defects above `fs_ga::UNIT_TOLERANCE` are always refused without
/// panicking or silent renormalization.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LieError {
    /// Underlying `fs-ga` host representation refusal.
    Host(GaError),
    /// A local inverse was requested too close to its rotation chart cut.
    ChartCut(ChartCut),
    /// A Cayley step exceeds its exact angular bound; an admitting subdivision
    /// is included in the payload (`FROB-REF-212`).
    CayleyBound(CayleyBound),
    /// Time steps must be finite and nonnegative. Reverse motion is expressed
    /// by negating the body velocity.
    InvalidStep { step_seconds: f64 },
    /// No representable `u64` subdivision count admits this angular step.
    /// This is a planning-range limit, not a singular group element.
    CayleySubdivisionLimit(CayleySubdivisionLimit),
    /// Operation declared in `BD-010` whose implementation lands in a later bead.
    DeferredOperation {
        op: &'static str,
        bead: &'static str,
    },
}

impl LieError {
    /// Return the underlying `fs_ga::GaError` when this refusal came from `fs-ga`.
    #[must_use]
    pub const fn ga_error(self) -> Option<GaError> {
        match self {
            Self::Host(err) => Some(err),
            Self::ChartCut(_)
            | Self::CayleyBound(_)
            | Self::InvalidStep { .. }
            | Self::CayleySubdivisionLimit(_)
            | Self::DeferredOperation { .. } => None,
        }
    }

    /// Stable refusal code when this error has a Marrow registry entry.
    #[must_use]
    pub const fn refusal_code(self) -> Option<&'static str> {
        match self {
            Self::ChartCut(_) => Some("FROB-REF-213"),
            Self::CayleyBound(_) => Some("FROB-REF-212"),
            Self::Host(_)
            | Self::InvalidStep { .. }
            | Self::CayleySubdivisionLimit(_)
            | Self::DeferredOperation { .. } => None,
        }
    }
}

impl From<GaError> for LieError {
    #[inline]
    fn from(err: GaError) -> Self {
        Self::Host(err)
    }
}

impl fmt::Display for LieError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Host(err) => write!(f, "fs-ga refusal: {err}"),
            Self::ChartCut(cut) => write!(
                f,
                "FROB-REF-213: {} is within {} rad of the {:?} chart cut; use {:?}",
                cut.operation, cut.margin_rad, cut.requested_chart, cut.suggested_chart
            ),
            Self::CayleyBound(bound) => write!(
                f,
                "FROB-REF-212: Cayley angular step {} rad exceeds the stored squared bound; use {} substeps of {} s or an exponential step",
                bound.omega_h, bound.substeps, bound.substep_seconds
            ),
            Self::InvalidStep { step_seconds } => write!(
                f,
                "Cayley time step must be finite and nonnegative, got {step_seconds} s"
            ),
            Self::CayleySubdivisionLimit(limit) => write!(
                f,
                "Cayley subdivision exceeds the supported planning range of {} substeps for a {} s interval",
                limit.maximum_substeps, limit.step_seconds
            ),
            Self::DeferredOperation { op, bead } => {
                write!(f, "operation `{op}` is deferred to bead {bead}")
            }
        }
    }
}

impl std::error::Error for LieError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Host(err) => Some(err),
            Self::ChartCut(_)
            | Self::CayleyBound(_)
            | Self::InvalidStep { .. }
            | Self::CayleySubdivisionLimit(_)
            | Self::DeferredOperation { .. } => None,
        }
    }
}

/// A finite-dimensional matrix/rigid-body Lie group backed by `fs-ga`.
///
/// Fallible operations return `Result<_, LieError>`, retaining an upstream
/// `fs_ga::GaError` for invalid host values or chart diagnostics for a local
/// inverse outside its domain. Invalid host representations are never silently
/// renormalized.
pub trait LieGroup: Copy + Sized {
    /// Associated Lie algebra `g`.
    type Algebra: LieAlgebra;

    /// Real dimension of the group manifold (`3` for `SO(3)`, `6` for `SE(3)`).
    const DIM: usize;

    /// Group identity element `e`.
    #[must_use]
    fn identity() -> Self;

    /// Group composition `self * rhs` (reads left-to-right cancelling inner frames:
    /// `a_from_b.compose(b_from_c) = a_from_c`).
    fn compose(self, rhs: Self) -> Result<Self, LieError>;

    /// Group inverse `self^{-1}`.
    fn inverse(self) -> Result<Self, LieError>;

    /// Exponential map `exp: g -> G` via deterministic elementary functions.
    fn exp(x: Self::Algebra) -> Result<Self, LieError>;

    /// Principal logarithm `log: G -> g`, refusing within the stated margin of π.
    /// Use [`crate::charts::RotationChart`] to select a covering chart explicitly.
    fn log(self) -> Result<Self::Algebra, LieError>;

    /// Left-trivialized exponential differential: `exp(x)^-1 D exp(x)[dx]`.
    /// This is the body-perturbation Jacobian, named the *right* Jacobian in
    /// `fs-ga`. The right-trivialized differential is `dexp(-x)`.
    fn dexp(x: Self::Algebra) -> Result<<Self::Algebra as LieAlgebra>::Operator, LieError>;

    /// Inverse of [`Self::dexp`] at the original algebra coordinate `x`.
    /// Refuses both the inverse-differential chart margin around pi and the
    /// genuine singularities at nonzero full turns. Coordinates are never
    /// silently replaced by `log(exp(x))`.
    fn dexp_inv(x: Self::Algebra) -> Result<<Self::Algebra as LieAlgebra>::Operator, LieError>;

    /// Bare Cayley retraction `cay: g -> G` (algebraic `+,-,*,/,sqrt`).
    /// This map does not impose the integrator's per-substep angle bound.
    fn cay(x: Self::Algebra) -> Result<Self, LieError>;

    /// Apply the body-velocity increment `self * cay(h * velocity)`.
    ///
    /// The finite, nonnegative time step is admitted only when the exact value
    /// of `(omega_x^2 + omega_y^2 + omega_z^2) * h^2`, evaluated on the stored
    /// binary64 inputs, is at most the stored [`crate::CAYLEY_BOUND_SQUARED`].
    /// An oversized step returns an actionable [`CayleyBound`] without
    /// clamping or automatically subdividing. A zero step returns `self`
    /// unchanged after validating all velocity components.
    fn cay_step(self, velocity: Self::Algebra, h: f64) -> Result<Self, LieError>;

    /// Inverse Cayley retraction, refusing near the principal rotation chart cut.
    fn cay_inv(self) -> Result<Self::Algebra, LieError>;

    /// Left-trivialized Cayley differential: `cay(x)^{-1} D cay(x)[dx]`.
    /// It maps a change of algebra coordinates to a body-frame perturbation.
    fn dcay(x: Self::Algebra) -> Result<<Self::Algebra as LieAlgebra>::Operator, LieError>;

    /// Inverse of [`Self::dcay`] at the algebra coordinate `x`.
    /// Refuses when `cay(x)` is within the inverse-differential chart margin of π.
    /// This is a chart-conditioning policy; the algebraic inverse is polynomial.
    fn dcay_inv(x: Self::Algebra) -> Result<<Self::Algebra as LieAlgebra>::Operator, LieError>;

    /// Adjoint representation `Ad_g: g -> g`.
    #[must_use]
    fn adjoint(self) -> <Self::Algebra as LieAlgebra>::Operator;
}

/// A Lie algebra `g` together with its dual `g*`, adjoint operator, infinitesimal
/// coadjoint `ad* = ad^T` (ADR-MARROW-05), and SI power pairing `<mu, x>`.
pub trait LieAlgebra: Copy + Sized {
    /// Dual space `g*` (torques / angular momenta on `so(3)*`, wrenches / body momenta on `se(3)*`).
    type Dual: Copy;

    /// Linear operator representation on `g` (`Mat3` for `so(3)`, `Mat6` for `se(3)`).
    type Operator;

    /// Lie bracket `[self, rhs] = ad_self(rhs)`.
    #[must_use]
    fn bracket(self, rhs: Self) -> Self;

    /// Infinitesimal adjoint matrix `ad_self` satisfying `ad_self(rhs) = [self, rhs]`.
    #[must_use]
    fn ad(self) -> Self::Operator;

    /// Infinitesimal coadjoint `ad*_self(mu) = (ad_self)^T mu` (NO minus sign; ADR-MARROW-05).
    ///
    /// Uniquely characterized by `<ad*_x mu, y> = <mu, [x, y]>` for all `y in g`.
    #[must_use]
    fn coad(self, mu: Self::Dual) -> Self::Dual;

    /// Natural dual-algebra pairing `<mu, self>` returning mechanical power in watts.
    #[must_use]
    fn pair(self, mu: Self::Dual) -> Power;
}

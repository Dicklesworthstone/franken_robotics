//! Deterministic Marrow law cases, comparisons and receipts (N13-08).
//!
//! Case addressing does not depend on a shard number. The operations table
//! belongs to the specification, so a negative control cannot leak into
//! another test on the same worker. This module is opt-in.

use crate::{
    Frame, Isometry, LieAlgebra, LieError, LieGroup, Se3, Se3Ops, Transform, Twist, Vec3, Wrench,
    WrenchIn,
};

mod generate;
mod metrics;
mod runner;

pub use generate::{Boundary, Case, boundaries};
pub use metrics::{Residual, UlpScalar, ulp_dist};
pub use runner::{Failure, LawReport, RefusalKind, RunError, run_law};

pub const FULL_CASES: u32 = 1_000_000;

/// Stable integer identifiers also select the Philox law stream.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LawId {
    GroupAxioms = 1,
    Retraction,
    RoundTrip,
    Adjoint,
    CoadjointPair,
    Pairing,
    FreeBody,
    Jacobians,
    Subgroups,
    Reflections,
    Representations,
    NestedGroups,
    Blocks,
    Orbits,
    Predicates,
    CurvatureSign,
    Cones,
}

impl LawId {
    pub const ALL: [Self; 17] = [
        Self::GroupAxioms,
        Self::Retraction,
        Self::RoundTrip,
        Self::Adjoint,
        Self::CoadjointPair,
        Self::Pairing,
        Self::FreeBody,
        Self::Jacobians,
        Self::Subgroups,
        Self::Reflections,
        Self::Representations,
        Self::NestedGroups,
        Self::Blocks,
        Self::Orbits,
        Self::Predicates,
        Self::CurvatureSign,
        Self::Cones,
    ];
    pub const fn known_answer(self) -> u16 {
        238 + self as u16
    }
    /// Owner and tolerance family follow the registered KA-239..255 rows.
    pub const fn owner(self) -> &'static str {
        match self {
            Self::GroupAxioms => "BD-010,BD-012,BD-045",
            Self::Retraction | Self::RoundTrip | Self::Jacobians => "BD-011,BD-045",
            Self::Adjoint | Self::FreeBody => "BD-011",
            Self::CoadjointPair => "BD-011,BD-047",
            Self::Pairing => "BD-047",
            Self::Subgroups => "BD-046",
            Self::Reflections => "N13-02",
            Self::Representations => "BD-048",
            Self::NestedGroups => "N13-16",
            Self::Blocks => "BD-325,N13-14",
            Self::Orbits => "N13-17",
            Self::Predicates => "N13-10,N13-11,BD-182",
            Self::CurvatureSign => "N13-05",
            Self::Cones => "N13-19,BD-050,BD-154",
        }
    }
    pub const fn exact(self) -> bool {
        matches!(
            self,
            Self::Representations
                | Self::NestedGroups
                | Self::Blocks
                | Self::Orbits
                | Self::Predicates
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    So2,
    So3,
    Se2,
    Se3,
    Extended(u16),
    Product,
    DynProduct,
    Isometry,
    Discrete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scalar {
    F32,
    F64,
    Exact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutationId {
    ReverseComposition,
    ReversedCoadjoint,
    SwappedBracket,
    Se2AdSign,
    CurvatureSign,
    InverseCoadjoint,
    PullbackAtUseSite,
    PolarAxis,
    LinearFirst,
}

enum World {}
enum Body {}
impl Frame for World {}
impl Frame for Body {}

fn move_load(g: Se3, w: Wrench) -> Result<Wrench, LieError> {
    Ok(Transform::<World, Body>::new(g)
        .wrench_pushforward()
        .apply(WrenchIn::new(w))
        .raw())
}

// M3 deliberately gives the *use site* a load in the wrong frame.
// M2 instead changes the group coadjoint, leaving this typed path intact.
fn pull_load(g: Se3, w: Wrench) -> Result<Wrench, LieError> {
    Ok(Transform::<World, Body>::new(g)
        .wrench_pullback()
        .apply(WrenchIn::new(w))?
        .raw())
}

/// Every function pointer is immutable during a run. Mutations replace
/// a single entry and retain the identifier in the report.
#[derive(Clone, Copy, Debug)]
pub struct Ops {
    pub compose: fn(Se3, Se3) -> Result<Se3, LieError>,
    pub coad: fn(Twist, Wrench) -> Wrench,
    pub bracket: fn(Twist, Twist) -> Twist,
    pub se2_column: fn([f64; 2]) -> [f64; 2],
    pub curvature_bracket: fn(i8) -> i8,
    pub coadjoint: fn(Se3, Wrench) -> Wrench,
    pub move_load: fn(Se3, Wrench) -> Result<Wrench, LieError>,
    pub axis: fn(Isometry, Vec3) -> Vec3,
    pub twist: fn(Vec3, Vec3) -> Twist,
    mutation: Option<MutationId>,
}
impl Default for Ops {
    fn default() -> Self {
        Self {
            compose: <Se3 as LieGroup>::compose,
            coad: <Twist as LieAlgebra>::coad,
            bracket: <Twist as LieAlgebra>::bracket,
            se2_column: crate::se2::ad_column,
            curvature_bracket: std::convert::identity,
            coadjoint: Se3::coadjoint_wrench,
            move_load,
            axis: Isometry::axial,
            twist: crate::twist,
            mutation: None,
        }
    }
}
impl Ops {
    pub const fn mutation(self) -> Option<MutationId> {
        self.mutation
    }
}

pub fn with_mutation<R>(id: MutationId, apply: impl FnOnce(Ops) -> R) -> R {
    let mut ops = Ops {
        mutation: Some(id),
        ..Ops::default()
    };
    match id {
        MutationId::ReverseComposition => ops.compose = |a, b| <Se3 as LieGroup>::compose(b, a),
        MutationId::ReversedCoadjoint => {
            ops.coad = |v, f| {
                let result = v.coad(f);
                Wrench::new(result.torque.scale(-1.), result.force.scale(-1.))
            }
        }
        MutationId::SwappedBracket => ops.bracket = |a, b| <Twist as LieAlgebra>::bracket(b, a),
        MutationId::Se2AdSign => ops.se2_column = |[x, y]| [-y, x],
        MutationId::CurvatureSign => ops.curvature_bracket = |sign| -sign,
        MutationId::InverseCoadjoint => {
            ops.coadjoint = |g, w| g.adjoint().transpose().apply_wrench(w)
        }
        MutationId::PullbackAtUseSite => ops.move_load = pull_load,
        MutationId::PolarAxis => ops.axis = Isometry::polar,
        MutationId::LinearFirst => ops.twist = |omega, v| Twist::new(v, omega),
    }
    apply(ops)
}

#[derive(Clone, Copy, Debug)]
pub struct LawSpec {
    pub id: LawId,
    pub group: Group,
    pub cases: u32,
    pub tol_ulp: u32,
    pub scalar: Scalar,
    pub expected_refusals: &'static [(Boundary, RefusalKind)],
    pub seed: u64,
    pub threads: u8,
    pub ops: Ops,
}

impl LawSpec {
    pub fn new(id: LawId, group: Group, scalar: Scalar) -> Self {
        let tol_ulp = if id.exact() {
            0
        } else {
            match scalar {
                Scalar::F32 => 16,
                Scalar::F64 => 64,
                Scalar::Exact => 0,
            }
        };
        Self {
            id,
            group,
            cases: FULL_CASES,
            tol_ulp,
            scalar,
            expected_refusals: &[],
            seed: 0,
            threads: 1,
            ops: Ops::default(),
        }
    }
    /// Read the three campaign settings without modifying the process.
    /// The environment can lower the explicit budget but never raise it.
    pub fn configured(self) -> Result<Self, RunError> {
        self.configured_with(|name| std::env::var_os(name))
    }
    /// For an explicitly supplied environment, including E0 test controls
    /// that must not mutate environment variables in a parallel process.
    pub fn configured_with(
        mut self,
        env: impl Fn(&str) -> Option<std::ffi::OsString>,
    ) -> Result<Self, RunError> {
        if let Some(n) = setting::<u32>(&env, "MARROW_LAW_CASES")? {
            self.cases = self.cases.min(n);
        }
        if let Some(t) = setting(&env, "MARROW_LAW_THREADS")? {
            self.threads = t;
        }
        if let Some(seed) = setting(&env, "FROB_TEST_SEED")? {
            self.seed = seed;
        }
        Ok(self)
    }
}

fn setting<T: std::str::FromStr>(
    env: &impl Fn(&str) -> Option<std::ffi::OsString>,
    name: &'static str,
) -> Result<Option<T>, RunError> {
    env(name)
        .map(|v| {
            v.to_str()
                .and_then(|s| s.parse().ok())
                .ok_or(RunError::Environment(name))
        })
        .transpose()
}

//! Exact joint classification (BD-046, T-11) and generated kinematics.
//!
//! A joint's coordinate map uses the declared generator order. Its algebra
//! is computed over the rationals, including any brackets needed to obtain
//! the generated subgroup. Additional generators never become input axes.
//! Conversion to binary64 takes place only when preparing host kinematics.

mod classification;
mod closure;
mod maps;

use crate::exact::{Budget, Error as Arithmetic, Exceeded, HOST_BITS, Rational as Q};
use frob_core::id::Blake3;
pub use maps::{Coordinate, JointMap, MapError};

pub type Screw = [Q; 6];
pub type Direction = [Q; 3];
pub type Constants = Vec<Vec<Vec<Q>>>;

/// Ordered angular-first screws in a single right-handed frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScrewBasis {
    screws: Vec<Screw>,
}

impl ScrewBasis {
    #[must_use]
    pub fn new(screws: Vec<Screw>) -> Self {
        Self { screws }
    }

    #[must_use]
    pub fn screws(&self) -> &[Screw] {
        &self.screws
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HerveClass {
    Identity,
    LineTranslation,
    Rotation,
    Helical { pitch: Q },
    PlanarTranslation,
    Cylindrical,
    SpatialTranslation,
    PlanarGliding,
    Spherical,
    TranslatingScrew { pitch: Q },
    Schoenflies,
    Se3,
}

impl HerveClass {
    /// T-11 spelling. Signed pitch is a separate exact parameter.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Identity => "identity",
            Self::LineTranslation => "line-translation",
            Self::Rotation => "rotation",
            Self::Helical { .. } => "helical",
            Self::PlanarTranslation => "planar-translation",
            Self::Cylindrical => "cylindrical",
            Self::SpatialTranslation => "spatial-translation",
            Self::PlanarGliding => "planar-gliding",
            Self::Spherical => "spherical",
            Self::TranslatingScrew { .. } => "translating-screw",
            Self::Schoenflies => "schoenflies",
            Self::Se3 => "se3",
        }
    }

    #[must_use]
    pub fn pitch(&self) -> Option<Q> {
        match self {
            Self::Helical { pitch } | Self::TranslatingScrew { pitch } => Some(pitch.clone()),
            Self::Rotation | Self::PlanarGliding => Some(Q::from(0)),
            _ => None,
        }
    }
}

/// Directions have first nonzero coordinate one. Axis points are the
/// unique closest point to the origin. All are in the input frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalForm {
    None,
    Direction(Direction),
    Axis {
        direction: Direction,
        point: Direction,
    },
    Plane {
        normal: Direction,
    },
    Centre(Direction),
}

impl NormalForm {
    /// The two vector fields in the T-11 profile, including canonical zeros
    /// for parameters absent in a given class.
    #[must_use]
    pub fn parameters(&self) -> (Direction, Direction) {
        let zero = || [0; 3].map(Q::from);
        match self {
            Self::None => (zero(), zero()),
            Self::Direction(d) | Self::Plane { normal: d } => (d.clone(), zero()),
            Self::Axis { direction, point } => (direction.clone(), point.clone()),
            Self::Centre(c) => (zero(), c.clone()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClosureWitness {
    /// Full table, including diagonal zeros and antisymmetric partners.
    Closed { structure_constants: Constants },
    /// The lexicographically first failure. The covector is the exact
    /// Euclidean residual, so its value on the bracket is its squared norm.
    NotClosed {
        covector: Box<Screw>,
        pair: (usize, usize),
        value: Q,
    },
}

/// A closed basis, either supplied directly or obtained by extension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JointSubgroup {
    pub class: HerveClass,
    pub screws: ScrewBasis,
    pub normal_form: NormalForm,
    pub angular_rows: Vec<u8>,
    pub witness: ClosureWitness,
    pub reduced: ScrewBasis,
    pub digest: Blake3,
    pub frame_digest: Blake3,
}

impl JointSubgroup {
    /// Constants in the canonical reduced basis, independent of generator
    /// scale and order. The witness itself uses the original basis.
    pub fn reduced_constants(&self) -> Result<Constants, ClassifyError> {
        closure::reduced_constants(self.reduced.screws(), &mut host_budget())
    }
}

// `JointVerdict::Product` is matched directly by value on `witness` in conformance callers.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JointVerdict {
    Subgroup(Box<JointSubgroup>),
    Product {
        screws: ScrewBasis,
        factors: Vec<HerveClass>,
        generated: HerveClass,
        witness: ClosureWitness,
        /// Each pair appends the bracket of two preceding basis elements.
        extension: Vec<[u8; 2]>,
        closure: Box<JointSubgroup>,
    },
}

impl JointVerdict {
    #[must_use]
    pub fn declared(&self) -> &ScrewBasis {
        match self {
            Self::Subgroup(g) => &g.screws,
            Self::Product { screws, .. } => screws,
        }
    }

    #[must_use]
    pub fn generated_subgroup(&self) -> &JointSubgroup {
        match self {
            Self::Subgroup(g) | Self::Product { closure: g, .. } => g,
        }
    }

    #[must_use]
    pub const fn closed_under_bracket(&self) -> bool {
        matches!(self, Self::Subgroup(_))
    }

    /// Compile the ordered generator list once for repeated evaluation.
    pub fn joint_map(&self) -> Result<JointMap, MapError> {
        JointMap::prepare(self.declared())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClassifyError {
    Degenerate {
        rank: usize,
        dependent: Vec<usize>,
    },
    Budget(Exceeded),
    Arithmetic(Arithmetic),
    Inconsistent {
        dimension: usize,
        angular_rank: usize,
    },
}

impl From<Arithmetic> for ClassifyError {
    fn from(error: Arithmetic) -> Self {
        match error {
            Arithmetic::Budget(over) => Self::Budget(over),
            other => Self::Arithmetic(other),
        }
    }
}

fn host_budget() -> Budget {
    Budget::new(
        "joint bracket closure and Herve classification",
        "angular-first rational screws in one joint frame",
        HOST_BITS,
    )
}

/// Exact D0 decision. No tolerance or floating conversion is involved.
pub fn classify(basis: &ScrewBasis) -> Result<JointVerdict, ClassifyError> {
    closure::classify(basis, &mut host_budget())
}

/// Angular-first Lie bracket of two screw axes under the host exact cap.
pub fn bracket(left: &Screw, right: &Screw) -> Result<Screw, ClassifyError> {
    Ok(closure::bracket(left, right, &mut host_budget())?)
}

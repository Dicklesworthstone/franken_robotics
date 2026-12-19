//! Mechanical symmetry of a labelled kinematic tree (N13-15).
//!
//! All poses map local points into the reference configuration. The
//! candidate search works on points, independent of author numbering.
//! Joint coordinates in the answer always use the caller's direction.

mod candidates;
mod closure;
mod descent;
mod geometry;
mod grid;
mod tree;

pub use geometry::{Geometry, transform_inertia, transform_screw, transform_wrench};

use crate::{SignedPermOp, field::ExactIsometry, irreps};
use frob_core::{
    exact::{Error as ArithmeticError, Rational},
    id::Blake3,
};
use std::collections::BTreeSet;

pub type Vector<T> = [T; 3];
/// In block order [second moment, first moment; first momentᵀ, mass].
pub type PseudoInertia<T> = [[T; 4]; 4];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Base {
    Fixed,
    Free,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cards {
    pub region: Blake3,
    pub fill: Blake3,
    pub material: Blake3,
    pub contact: Blake3,
    pub interface: Blake3,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyRec<T> {
    pub parent: Option<usize>,
    pub cards: Cards,
    pub inertia: PseudoInertia<T>,
    /// Ordered, oriented features of the region in its own local frame.
    pub directions: Vec<Vector<T>>,
    /// A surface-of-revolution descriptor supplied by the region compiler.
    /// This alone cannot establish an axial stabilizer.
    pub axial: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screw<T> {
    pub angular: Vector<T>,
    pub linear: Vector<T>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive<T> {
    pub kind: Blake3,
    pub actuator: Blake3,
    pub ratio: T,
    /// Orientation of the motor's coordinate relative to the joint.
    pub orientation: i8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coordinate<T> {
    pub screw: Screw<T>,
    pub limits: [T; 2],
    pub drive: Option<Drive<T>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JointRec<T> {
    /// The other endpoint is bodies[child].parent. Record order, then basis
    /// order, determines the global coordinate indices.
    pub child: usize,
    pub class: Blake3,
    pub pitch: T,
    pub mount: Vector<T>,
    /// Both mount and screw coordinates are in the parent frame.
    pub basis: Vec<Coordinate<T>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredGenerator<T> {
    pub transform: ExactIsometry<T>,
    pub images: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Exact,
    /// Stored floats must first be lifted to their exact binary rationals.
    /// The tolerance applies to geometry, never to tags or bus connectivity.
    Imported {
        tolerance: Rational,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymmetryInput<T> {
    pub bodies: Vec<BodyRec<T>>,
    pub joints: Vec<JointRec<T>>,
    /// Undirected power-bus edges (a,b) with a < b.
    pub bus: BTreeSet<(usize, usize)>,
    /// Loop closures are additional labelled undirected edges on the tree.
    pub constraints: BTreeSet<(usize, usize, Blake3)>,
    pub reference: Vec<ExactIsometry<T>>,
    /// A common principal frame for the centre, used when mounts are
    /// collinear. Translation is immaterial, the pivot is geometric.
    pub principal_frame: ExactIsometry<T>,
    pub constructors: Vec<DeclaredGenerator<T>>,
    pub base: Base,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Route {
    Construction,
    ExactField,
    Tolerance(Rational),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element<T> {
    pub transform: ExactIsometry<T>,
    pub bodies: Vec<u16>,
    pub joints: Vec<u16>,
    pub coordinates: SignedPermOp,
    /// Same indexing as coordinates, including passive slots. A passive
    /// coordinate cannot map to an actuated one.
    pub motors: SignedPermOp,
    pub route: Route,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    pub path: String,
    pub observed: String,
    pub required: String,
    /// Absolute error in the field power basis. None denotes a tag,
    /// topology or cardinality mismatch.
    pub size: Option<Vec<Rational>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected<T> {
    pub transform: ExactIsometry<T>,
    pub first: Mismatch,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    Invalid(&'static str),
    Arithmetic(ArithmeticError),
    Representation(irreps::Error),
    Assertion(Mismatch),
    Unsupported {
        order: usize,
        generators: Vec<Vec<u16>>,
        subgroup: &'static str,
        repairs: [&'static str; 4],
    },
}

impl From<ArithmeticError> for Error {
    fn from(e: ArithmeticError) -> Self {
        Self::Arithmetic(e)
    }
}

impl From<irreps::Error> for Error {
    fn from(e: irreps::Error) -> Self {
        Self::Representation(e)
    }
}

impl Error {
    pub fn refusal(&self) -> Option<&'static str> {
        match self {
            Self::Unsupported { .. } | Self::Representation(irreps::Error::Unsupported { .. }) => {
                Some("FROB-REF-214")
            }
            Self::Arithmetic(ArithmeticError::Budget(_))
            | Self::Representation(irreps::Error::Budget { .. }) => Some("FROB-REF-215"),
            _ => None,
        }
    }
}

type Result<T> = std::result::Result<T, Error>;

/// No observation action is implied by this type. Consumers requiring
/// sensed symmetry must restrict it with the actual calibration and task.
#[derive(Debug, Clone)]
pub struct MechGroup<T> {
    pub group: irreps::Group,
    pub characters: Vec<irreps::Character>,
    pub elements: Vec<Element<T>>,
    pub rejected: Vec<Rejected<T>>,
    pub route: Route,
    pub continuous_axis: Option<Vector<T>>,
    pub candidates: usize,
    pub peak_bits: usize,
    pub canonical: Blake3,
    pub subtree_codes: Vec<Blake3>,
}

impl<T: Clone + PartialEq> SymmetryInput<T> {
    pub fn discover<F: Geometry<Element = T>>(&self, field: &mut F) -> Result<MechGroup<T>> {
        let tree = tree::Prepared::new(self, field)?;
        let options = candidates::enumerate(field, &tree)?;
        closure::collect(field, &tree, options)
    }
}

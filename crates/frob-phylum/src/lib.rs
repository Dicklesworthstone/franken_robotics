//! Robot morphology phylum taxonomy & canonical Mondrian stratum identifiers (`RCB-08`, §17).

#![forbid(unsafe_code)]

use frob_core::m1_contracts::SymmetryGroupTag;
use frob_model::{JointKind, RobotModel};

/// Canonical FrankenRobotics morphology phylum (`§17`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RobotPhylum {
    WheeledCart,
    Quadruped,
    BipedHumanoid,
    FixedManipulator,
    Custom,
}

impl RobotPhylum {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WheeledCart => "wheeled-cart",
            Self::Quadruped => "quadruped",
            Self::BipedHumanoid => "biped-humanoid",
            Self::FixedManipulator => "fixed-manipulator",
            Self::Custom => "custom",
        }
    }
}

/// Complete phylum classification record consumed by Mondrian CRC and batched simulation planners.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhylumRecord {
    pub phylum: RobotPhylum,
    pub canonical_tag: &'static str,
    pub nominal_contact_points: usize,
    pub actuated_joints: usize,
    pub symmetry: SymmetryGroupTag,
}

/// Deterministically classify a validated `RobotModel` into its canonical phylum (`D0`).
#[must_use]
pub fn classify_robot_phylum(model: &RobotModel) -> PhylumRecord {
    let actuated_joints = model
        .joints
        .iter()
        .filter(|j| !matches!(j.kind, JointKind::Fixed | JointKind::Floating))
        .count();
    let fam = model.family.to_ascii_lowercase();
    let tokens: Vec<&str> = fam
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let has_token = |candidates: &[&str]| tokens.iter().any(|t| candidates.contains(t));

    let (phylum, contacts) = if has_token(&["quadruped"]) {
        (RobotPhylum::Quadruped, 4)
    } else if has_token(&["g1", "humanoid", "biped"]) {
        (RobotPhylum::BipedHumanoid, 2)
    } else if has_token(&["cart", "wheeled"]) {
        (RobotPhylum::WheeledCart, 4)
    } else if has_token(&["arm", "manipulator"]) {
        (RobotPhylum::FixedManipulator, 0)
    } else if model
        .links
        .iter()
        .any(|l| l.name.to_ascii_lowercase().contains("wheel"))
    {
        (RobotPhylum::WheeledCart, 4)
    } else if model.symmetry == SymmetryGroupTag::D2 {
        (RobotPhylum::Quadruped, 4)
    } else {
        (RobotPhylum::Custom, 1)
    };

    PhylumRecord {
        phylum,
        canonical_tag: phylum.as_str(),
        nominal_contact_points: contacts,
        actuated_joints,
        symmetry: model.symmetry,
    }
}

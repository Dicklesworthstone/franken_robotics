//! Kinematic tree assembly, compile-time symmetry detection, and content-addressed `ModelId` (`RCB-07A`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use frob_core::m1_contracts::{ModelId, SymmetryGroupTag};
use frob_core::qty::{Length, Mass};

use crate::inertia::{InertiaError, PrincipalInertia};

/// Supported articulated joint types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JointKind {
    Fixed,
    Revolute,
    Continuous,
    Prismatic,
    Floating,
}

impl JointKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fixed => "fixed",
            Self::Revolute => "revolute",
            Self::Continuous => "continuous",
            Self::Prismatic => "prismatic",
            Self::Floating => "floating",
        }
    }
}

/// Rigid link specification validated against the `C-03` inertia cone.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkSpec {
    pub name: String,
    pub mass: Mass,
    pub inertia: PrincipalInertia,
    pub com_xyz_m: [f64; 3],
}

/// Directed kinematic tree joint connecting `parent` to `child`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JointSpec {
    pub name: String,
    pub parent: String,
    pub child: String,
    pub kind: JointKind,
}

/// Deterministic model assembly errors.
#[derive(Debug, Clone, PartialEq)]
pub enum ModelError {
    EmptyLinks,
    DuplicateLink(String),
    UnknownLink(String),
    CycleDetected(String),
    Inertia { link: String, err: InertiaError },
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyLinks => f.write_str("robot model must contain at least one link"),
            Self::DuplicateLink(l) => write!(f, "duplicate link `{l}`"),
            Self::UnknownLink(l) => write!(f, "joint references unknown link `{l}`"),
            Self::CycleDetected(l) => write!(f, "kinematic cycle detected involving `{l}`"),
            Self::Inertia { link, err } => write!(f, "link `{link}`: {err}"),
        }
    }
}

impl std::error::Error for ModelError {}

/// Validated articulated robot model with content-addressed `ModelId` and detected symmetry tag.
#[derive(Debug, Clone, PartialEq)]
pub struct RobotModel {
    pub name: String,
    pub family: String,
    pub links: Vec<LinkSpec>,
    pub joints: Vec<JointSpec>,
    pub symmetry: SymmetryGroupTag,
    pub model_id: ModelId,
}

impl RobotModel {
    /// Validate links (`C-03`), acyclic joint topology, detect symmetry group, and compute `ModelId`.
    pub fn build(
        name: impl Into<String>,
        family: impl Into<String>,
        links: Vec<LinkSpec>,
        joints: Vec<JointSpec>,
    ) -> Result<Self, ModelError> {
        if links.is_empty() {
            return Err(ModelError::EmptyLinks);
        }
        let name = name.into();
        let family = family.into();

        let mut link_map: BTreeMap<String, &LinkSpec> = BTreeMap::new();
        for link in &links {
            link.inertia
                .validate(link.mass)
                .map_err(|err| ModelError::Inertia {
                    link: link.name.clone(),
                    err,
                })?;
            for (axis, coord) in [
                ("com_x_m", link.com_xyz_m[0]),
                ("com_y_m", link.com_xyz_m[1]),
                ("com_z_m", link.com_xyz_m[2]),
            ] {
                if !coord.is_finite() {
                    return Err(ModelError::Inertia {
                        link: link.name.clone(),
                        err: InertiaError::NonPositiveMoment { axis, value: coord },
                    });
                }
            }
            if link_map.insert(link.name.clone(), link).is_some() {
                return Err(ModelError::DuplicateLink(link.name.clone()));
            }
        }

        // Validate parent/child references and reject cycles.
        let mut parent_of: BTreeMap<&str, &str> = BTreeMap::new();
        for joint in &joints {
            if !link_map.contains_key(&joint.parent) {
                return Err(ModelError::UnknownLink(joint.parent.clone()));
            }
            if !link_map.contains_key(&joint.child) {
                return Err(ModelError::UnknownLink(joint.child.clone()));
            }
            if parent_of
                .insert(joint.child.as_str(), joint.parent.as_str())
                .is_some()
            {
                return Err(ModelError::CycleDetected(joint.child.clone()));
            }
        }
        for &child in parent_of.keys() {
            let mut cur = child;
            let mut seen = BTreeSet::new();
            while let Some(&p) = parent_of.get(cur) {
                if !seen.insert(cur) {
                    return Err(ModelError::CycleDetected(child.to_owned()));
                }
                cur = p;
            }
        }

        let symmetry = detect_symmetry_group(&family, &links);

        // Deterministic content-addressed ModelId (length-prefixed strings + canonical floats incl. CoM)
        let push_str = |buf: &mut Vec<u8>, s: &str| {
            buf.extend_from_slice(&(s.len() as u64).to_le_bytes());
            buf.extend_from_slice(s.as_bytes());
        };
        let push_f64 = |buf: &mut Vec<u8>, v: f64| {
            let canon = if v == 0.0 { 0.0 } else { v };
            buf.extend_from_slice(&canon.to_bits().to_le_bytes());
        };
        let mut buf = Vec::new();
        buf.extend_from_slice(b"frob.model/1\n");
        push_str(&mut buf, &name);
        push_str(&mut buf, &family);
        buf.extend_from_slice(&(links.len() as u64).to_le_bytes());
        for link in &links {
            push_str(&mut buf, &link.name);
            push_f64(&mut buf, link.mass.value());
            push_f64(&mut buf, link.inertia.ixx);
            push_f64(&mut buf, link.inertia.iyy);
            push_f64(&mut buf, link.inertia.izz);
            push_f64(&mut buf, link.com_xyz_m[0]);
            push_f64(&mut buf, link.com_xyz_m[1]);
            push_f64(&mut buf, link.com_xyz_m[2]);
        }
        buf.extend_from_slice(&(joints.len() as u64).to_le_bytes());
        for joint in &joints {
            push_str(&mut buf, &joint.name);
            push_str(&mut buf, &joint.parent);
            push_str(&mut buf, &joint.child);
            push_str(&mut buf, joint.kind.as_str());
        }
        let model_id = ModelId::from_canonical_bytes(&buf);

        Ok(Self {
            name,
            family,
            links,
            joints,
            symmetry,
            model_id,
        })
    }

    /// Total robot mass across all rigid links.
    #[must_use]
    pub fn total_mass(&self) -> Mass {
        let sum: f64 = self.links.iter().map(|l| l.mass.value()).sum();
        Mass::new(sum)
    }
}

/// Compile-time symmetry group detector tagging `cart-2wd` (`C2`), `quadruped-12dof` (`D2`),
/// `g1-29dof` (`C2`), and verifying mass/inertia symmetry across named mirror pairs.
#[must_use]
pub fn detect_symmetry_group(family: &str, links: &[LinkSpec]) -> SymmetryGroupTag {
    let by_name: BTreeMap<&str, &LinkSpec> = links.iter().map(|l| (l.name.as_str(), l)).collect();

    // Check 4-quadrant (FL, FR, RL, RR) D_2 symmetry first
    let quad_prefixes = ["fl_", "fr_", "rl_", "rr_"];
    let has_quad_prefixes = links
        .iter()
        .any(|l| quad_prefixes.iter().any(|p| l.name.starts_with(p)));
    if has_quad_prefixes {
        let mut all_d2_match = true;
        for link in links {
            let Some(suffix) = quad_prefixes.iter().find_map(|p| link.name.strip_prefix(p)) else {
                continue;
            };
            for pref in quad_prefixes {
                let twin_name = format!("{pref}{suffix}");
                match by_name.get(twin_name.as_str()) {
                    Some(twin)
                        if (twin.mass.value() - link.mass.value()).abs() <= 1e-11
                            && (twin.inertia.ixx - link.inertia.ixx).abs() <= 1e-11
                            && (twin.inertia.iyy - link.inertia.iyy).abs() <= 1e-11
                            && (twin.inertia.izz - link.inertia.izz).abs() <= 1e-11 => {}
                    _ => {
                        all_d2_match = false;
                        break;
                    }
                }
            }
            if !all_d2_match {
                break;
            }
        }
        if all_d2_match {
            return SymmetryGroupTag::D2;
        }
        return SymmetryGroupTag::None;
    }

    // Check bilateral left_/right_ C_2 symmetry (in both directions so one-sided links fail closed)
    let has_lr_prefixes = links
        .iter()
        .any(|l| l.name.starts_with("left_") || l.name.starts_with("right_"));
    if has_lr_prefixes {
        let mut all_c2_match = true;
        for link in links {
            let twin_name = if let Some(suffix) = link.name.strip_prefix("left_") {
                format!("right_{suffix}")
            } else if let Some(suffix) = link.name.strip_prefix("right_") {
                format!("left_{suffix}")
            } else {
                continue;
            };
            match by_name.get(twin_name.as_str()) {
                Some(twin)
                    if (twin.mass.value() - link.mass.value()).abs() <= 1e-11
                        && (twin.inertia.ixx - link.inertia.ixx).abs() <= 1e-11
                        && (twin.inertia.iyy - link.inertia.iyy).abs() <= 1e-11
                        && (twin.inertia.izz - link.inertia.izz).abs() <= 1e-11 => {}
                _ => {
                    all_c2_match = false;
                    break;
                }
            }
        }
        if all_c2_match {
            return SymmetryGroupTag::C2;
        }
        return SymmetryGroupTag::None;
    }

    // Family fallback only when no explicit asymmetric mirror pairs were provided
    if family == "cart-2wd" || family == "g1-29dof" {
        SymmetryGroupTag::C2
    } else if family == "quadruped-12dof" {
        SymmetryGroupTag::D2
    } else {
        SymmetryGroupTag::None
    }
}

/// Construct the canonical Astra §4.4 Threshold Cart model (`cart-2wd`, bilateral `C2`).
pub fn threshold_cart_model(
    name: impl Into<String>,
    wheel_radius: Length,
    chassis_mass: Mass,
) -> Result<RobotModel, ModelError> {
    let r = wheel_radius.value();
    if !r.is_finite() || r <= 0.0 {
        return Err(ModelError::Inertia {
            link: "left_front_wheel".to_owned(),
            err: InertiaError::NonPositiveMoment {
                axis: "wheel_radius",
                value: r,
            },
        });
    }
    let wheel_mass = Mass::new(0.45);
    let wheel_i_axial = 0.5 * wheel_mass.value() * r * r;
    let wheel_i_rad = 0.25 * wheel_mass.value() * r * r + 0.0002;
    let wheel_inertia = PrincipalInertia {
        ixx: wheel_i_rad,
        iyy: wheel_i_axial.max(0.0003),
        izz: wheel_i_rad,
    };
    let chassis_inertia = PrincipalInertia {
        ixx: 0.08 * chassis_mass.value(),
        iyy: 0.10 * chassis_mass.value(),
        izz: 0.12 * chassis_mass.value(),
    };
    let links = vec![
        LinkSpec {
            name: "chassis".to_owned(),
            mass: chassis_mass,
            inertia: chassis_inertia,
            com_xyz_m: [0.0, 0.0, r + 0.04],
        },
        LinkSpec {
            name: "left_front_wheel".to_owned(),
            mass: wheel_mass,
            inertia: wheel_inertia,
            com_xyz_m: [0.15, 0.16, r],
        },
        LinkSpec {
            name: "right_front_wheel".to_owned(),
            mass: wheel_mass,
            inertia: wheel_inertia,
            com_xyz_m: [0.15, -0.16, r],
        },
    ];
    let joints = vec![
        JointSpec {
            name: "left_front_axle".to_owned(),
            parent: "chassis".to_owned(),
            child: "left_front_wheel".to_owned(),
            kind: JointKind::Continuous,
        },
        JointSpec {
            name: "right_front_axle".to_owned(),
            parent: "chassis".to_owned(),
            child: "right_front_wheel".to_owned(),
            kind: JointKind::Continuous,
        },
    ];
    RobotModel::build(name, "cart-2wd", links, joints)
}

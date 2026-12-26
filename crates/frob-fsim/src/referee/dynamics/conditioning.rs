//! Conformance-only inputs for the contact-conditioning surveys (N38a-11).
//! M and J come from one generalized kinematics evaluation. No contacts
//! are solved here. The independent analysis chooses D and forms H.

use fs_ga::{Se3, Twist, Vec3};
use fs_mbd::articulated::generalized::free_floating_terms;
use fs_mbd::articulated::{ArticulatedModel, FreeFloatingBaseState, JointKind, JointModel, Link};
use fs_mbd_material::robot_import::{import_mjcf_str, import_urdf_str};

use super::super::{CatalogRobot, RefereeDynamics, RefereeRefusal, RefereeRefusalKind, digest};
use super::InProcRefereeDynamics;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Robot {
    G1,
    Quadruped,
    Cart,
}

impl Robot {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::G1 => "g1-reduced-30",
            Self::Quadruped => "quadruped-12",
            Self::Cart => "threshold-cart-75",
        }
    }
}

pub struct SurveyModel {
    robot: Robot,
    model: ArticulatedModel,
    sites: Vec<(usize, Contact)>,
    pub model_digest: String,
    pub mass_kg: f64,
}

#[derive(Clone, Copy)]
enum Contact {
    /// Sole centre fixed in the ankle-roll frame.
    Sole,
    /// Bottom of a sphere or cylinder at this instant.
    Round { centre_z: f64, radius: f64 },
}

pub struct Matrices {
    pub joint_position: Vec<f64>,
    pub mass: Vec<Vec<f64>>,
    pub jacobian: Vec<Vec<f64>>,
    pub stance_points_m: Vec<[f64; 3]>,
}

fn upstream(e: impl std::fmt::Display) -> RefereeRefusal {
    RefereeRefusal::new(RefereeRefusalKind::Upstream, e.to_string())
}

fn invalid(message: &str) -> RefereeRefusal {
    RefereeRefusal::new(
        RefereeRefusalKind::InvalidParameter { field: "survey" },
        message,
    )
}

impl InProcRefereeDynamics {
    pub fn survey_model(&self, robot: Robot) -> Result<SurveyModel, RefereeRefusal> {
        let model = match robot {
            Robot::G1 => self
                .catalog_model(CatalogRobot::G1)?
                .inner()
                .model()
                .clone(),
            Robot::Quadruped => {
                // The routine supplies six floating coordinates itself.
                let text = include_str!("../../../assets/quadruped12.urdf");
                import_urdf_str(text, &Default::default(), &Default::default())
                    .map_err(upstream)?
                    .model
            }
            Robot::Cart => {
                let text = include_str!("../../../../../fixtures/flagship/cart-75.xml");
                let imported = import_mjcf_str(text, &Default::default(), &Default::default())
                    .map_err(upstream)?;
                let mut links = imported.model.links().to_vec();
                let root = links
                    .first_mut()
                    .ok_or_else(|| invalid("missing cart chassis"))?;
                if root.name() != "chassis" || root.joint().kind() != JointKind::Free {
                    return Err(invalid("expected a floating chassis"));
                }
                // Move the single free joint outside the model into
                // FreeFloatingBaseState. Retain the chassis pitch and inertia.
                *root = Link::new(
                    "chassis",
                    None,
                    root.parent_from_child_zero(),
                    JointModel::FIXED,
                    root.inertia(),
                );
                ArticulatedModel::new(links).map_err(upstream)?
            }
        };
        let expected = match robot {
            Robot::G1 => 29,
            Robot::Quadruped => 12,
            Robot::Cart => 4,
        };
        if model.dof_count() != expected || model.link_count() != expected + 1 {
            return Err(invalid("unexpected survey model dimensions"));
        }
        let mut sites = Vec::new();
        let mut mass_kg = 0.;
        // Cover the ordered tree, reference transforms, spatial inertias and
        // motion subspaces used by the matrix calculation, independent of pose.
        let mut bytes = b"frob.conditioning-model/1\0".to_vec();
        for (i, link) in model.links().iter().enumerate() {
            mass_kg += link.inertia().mass();
            bytes.extend_from_slice(link.name().as_bytes());
            bytes.push(0);
            bytes.extend_from_slice(&(link.parent().map_or(0, |p| p + 1) as u64).to_le_bytes());
            let pose = link.parent_from_child_zero();
            let t = pose.translation();
            let q = *pose.rotation().as_quat();
            for x in [t.x, t.y, t.z, q.w, q.x, q.y, q.z]
                .into_iter()
                .chain(link.inertia().matrix().map_err(upstream)?.m)
                .chain(link.joint().motion_subspace().to_array())
            {
                bytes.extend_from_slice(&x.to_le_bytes());
            }
            let site = match (robot, link.name()) {
                (Robot::G1, "left_ankle_roll_link" | "right_ankle_roll_link") => Contact::Sole,
                (
                    Robot::Quadruped,
                    "FL_calf_link" | "FR_calf_link" | "RL_calf_link" | "RR_calf_link",
                ) => Contact::Round {
                    centre_z: -0.2,
                    radius: 0.02,
                },
                (Robot::Cart, "front_left" | "front_right") => Contact::Round {
                    centre_z: 0.,
                    radius: 0.075,
                },
                (Robot::Cart, "rear_left" | "rear_right") => Contact::Round {
                    centre_z: 0.,
                    radius: 0.060,
                },
                _ => continue,
            };
            sites.push((i, site));
        }
        let want = if robot == Robot::G1 { 2 } else { 4 };
        if sites.len() != want {
            return Err(invalid("missing stance links"));
        }
        let model_digest = digest::to_hex(fs_blake3::hash_bytes(&bytes).as_bytes());
        Ok(SurveyModel {
            model,
            robot,
            sites,
            model_digest,
            mass_kg,
        })
    }
}

impl SurveyModel {
    #[must_use]
    pub fn joints(&self) -> usize {
        self.model.dof_count()
    }

    /// Symmetric leg flexion preserves stance. The quadruped flex angle
    /// keeps the calf strictly inside [-2.6,-0.5] rad. The G1 upper body
    /// varies independently. Circular wheels are free to spin.
    pub fn pose(&self, draws: &[f64]) -> Result<Vec<f64>, RefereeRefusal> {
        if draws.len() != self.joints() || !draws.iter().all(|v| (-1. ..=1.).contains(v)) {
            return Err(invalid("need one draw in [-1,1] per joint"));
        }
        let mut q = vec![0.; draws.len()];
        let flex = 0.28 + 0.18 * draws[0];
        let thigh = 0.65 + 0.25 * draws[0];
        for (i, link) in self.model.links().iter().enumerate() {
            let Some(j) = self.model.dof_index(i) else {
                continue;
            };
            let name = link.name();
            let v = match self.robot {
                Robot::G1 if name.ends_with("_knee_link") => 2. * flex,
                Robot::G1
                    if name.ends_with("_ankle_pitch_link") || name.ends_with("_hip_pitch_link") =>
                {
                    -flex
                }
                Robot::G1 if name.contains("_hip_") || name.contains("_ankle_") => 0.,
                Robot::G1 => 0.12 * draws[j],
                Robot::Quadruped if name.ends_with("_thigh_link") => thigh,
                Robot::Quadruped if name.ends_with("_calf_link") => -2. * thigh,
                Robot::Quadruped => 0.,
                Robot::Cart => std::f64::consts::PI * draws[j],
            };
            if let Some(limits) = link.joint().limits()
                && !(limits.lower()..=limits.upper()).contains(&v)
            {
                return Err(invalid("pose outside joint limits"));
            }
            q[j] = v;
        }
        Ok(q)
    }

    pub fn matrices(&self, q: &[f64]) -> Result<Matrices, RefereeRefusal> {
        if q.len() != self.joints() || !q.iter().all(|x| x.is_finite()) {
            return Err(invalid("invalid survey position"));
        }
        let base = FreeFloatingBaseState::new(Se3::identity(), Twist::zero());
        let terms = free_floating_terms(&self.model, base, q, &vec![0.; q.len()], || false)
            .map_err(upstream)?;
        let kin = terms.kinematics;
        let mut jacobian = Vec::new();
        let mut stance_points_m = Vec::new();
        for &(link, contact) in &self.sites {
            let pose = kin.world_from_link(link);
            let local = match contact {
                // Midpoint of the bottom face of the ankle collision box.
                Contact::Sole => Vec3::new(0.038222, 0., -0.005959 - 0.058891 / 2.),
                Contact::Round { centre_z, radius } => {
                    let down = pose
                        .rotation()
                        .inverse()
                        .rotate(Vec3::new(0., 0., -radius))
                        .map_err(upstream)?;
                    Vec3::new(0., 0., centre_z) + down
                }
            };
            let point = pose.transform_point(local).map_err(upstream)?;
            stance_points_m.push([point.x, point.y, point.z]);
            let mut rows = vec![Vec::new(); 3];
            for twist in kin.body_jacobian(link) {
                // The Jacobian is for the contacting material point. For a
                // wheel this includes the tangential velocity from spin.
                let world = pose
                    .transform_vector(twist.linear + twist.angular.cross(local))
                    .map_err(upstream)?;
                for (row, x) in rows.iter_mut().zip([world.x, world.y, world.z]) {
                    row.push(x);
                }
            }
            jacobian.extend(rows);
        }
        Ok(Matrices {
            joint_position: q.to_vec(),
            mass: terms.mass,
            jacobian,
            stance_points_m,
        })
    }
}

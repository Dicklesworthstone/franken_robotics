#![forbid(unsafe_code)]

//! A robot in contact with its surroundings, on FrankenSim's robotics engine (RC2-01, ADR-WS-12).
//!
//! [`RefereeScene`] loads an MJCF or URDF text, steps it in `f64`, and reports contacts, energy and
//! a state digest. FrankenSim types stay inside the scene and batch adapters.
//!
//! Three rules hold here and are tested in `tests/scene_contact.rs`:
//!
//! - **The contact settings are always stated.** The engine gives a file that names no cone the
//!   pyramidal one, whose friction depends on the direction of sliding, and its other defaults let
//!   sticking contacts creep. [`SceneOptions::profile`] decides every contact setting instead (see
//!   [`super::profile`]), and each setting that differs from the file's is reported in
//!   [`RefereeScene::import_notes`].
//! - **No contact is lost silently.** The engine skips a pair of shapes it cannot collide and only
//!   raises a counter. [`RefereeScene::step`] turns that into a refusal, and the scene then refuses
//!   to go on until [`RefereeScene::restore`]. Contacts that the engine merges because a pair has
//!   more than [`SceneCapacity::contacts_per_pair`] are counted in [`SceneStep::contacts_merged`].
//! - **Floating bodies report world poses.** In this engine the position coordinates of a floating
//!   body are displacements from its starting pose, so use [`RefereeScene::link_motion`]. Keyframes
//!   are converted on loading.

use fs_contact::broad_phase::MAX_SWEEP_ITEMS;
use fs_contact::impedance::combine_contact_materials_with_policy;
use fs_contact::primal_proximal::ContactDim;
use fs_ga::{Quat, Se3, So3, Vec3};
use fs_io::mjcf::{MjcfDocument, MjcfKeyframe, MjcfOption, MjcfSolRef, parse_mjcf_str};
use fs_io::urdf::{UrdfDocument, UrdfJointType, parse_urdf_str};
use fs_mbd::articulated::JointKind;
use fs_mbd_material::robot_import::{RobotImportOptions, lower_urdf};
use fs_query::primitives::ColliderShape;
use fs_runtime::robotics_import::{
    LoadedRoboticsScene, RoboticsImportOptions, RoboticsSceneCheckpoint,
};
use fs_runtime::robotics_world::{
    ContactMaterial, ContactOutcome, ContactPairOverride, ContactRegime, SolverImp, SolverRef,
    WorldCommand, WorldGeom, WorldShape, WorldStepReport,
};
use std::collections::BTreeMap;

use super::profile::ContactProfile;
pub use super::profile::FrictionCone;
use super::{Rational, RefereeRefusal, RefereeRefusalKind, RefereeState, digest};

pub mod document;
pub mod replay;
// Each batch worker loads and steps its own scene through the solo API.
#[path = "batch.rs"]
pub mod batch;

/// Error, in rad or m, at which a servo from [`RefereeScene::add_effort_servos`] gives full effort.
pub const SERVO_FULL_EFFORT_AT: f64 = 0.3;
/// Ratio of damping to stiffness of such a servo.
pub const SERVO_DAMPING_TIME_S: f64 = 0.03;
/// The importer stands in a huge number for an effort limit the file does not state.
const UNSTATED_EFFORT: f64 = 1.0e6;
/// An added floor wins over an ordinary shape (priority zero). Explicit robot priorities still count.
pub const FLOOR_PRIORITY: i32 = 1;

/// The robots that come with the product.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneRobot {
    /// Unitree G1, 29 joints, 33.3 kg, one box per link. Inertias as in FrankenSim's catalog.
    ///
    /// It stands with every joint at 0. Holding a crouch with [`RefereeScene::add_effort_servos`]
    /// is not enough: without a balance controller it tips over backwards.
    G1,
    /// Quadruped with twelve joints and round feet, 14 kg, with its own floor and servos.
    Quadruped12,
}

impl SceneRobot {
    pub const ALL: [Self; 2] = [Self::G1, Self::Quadruped12];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::G1 => "g1",
            Self::Quadruped12 => "quadruped-12",
        }
    }

    /// The robot's file and whether it is MJCF (`true`) or URDF.
    #[must_use]
    pub const fn file(self) -> (&'static str, bool) {
        match self {
            Self::G1 => (include_str!("../../assets/g1.urdf"), false),
            Self::Quadruped12 => (include_str!("../../assets/quadruped12.xml"), true),
        }
    }
}

/// Choices the caller makes when loading a scene.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneOptions {
    /// Contact settings to solve with, whatever the file says. The registry's default unless a run
    /// names another profile.
    pub profile: ContactProfile,
    /// URDF only: attach the root link to the world by a free joint. MJCF states this itself.
    pub floating_base: bool,
}

impl Default for SceneOptions {
    fn default() -> Self {
        Self {
            profile: ContactProfile::default_profile(),
            floating_base: true,
        }
    }
}

/// One thing the import changed, inferred or left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportNote {
    /// Stable category, for example `cone-override` or `sharp-edge`.
    pub kind: &'static str,
    /// Link, geom or attribute concerned.
    pub item: String,
    /// What happened, with numbers.
    pub detail: String,
}

/// What a loaded scene consists of.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneFacts {
    pub links: u32,
    pub nq: u32,
    pub nv: u32,
    pub geoms: u32,
    /// Names of the control inputs, in the order [`RefereeScene::step`] takes them.
    pub controls: Vec<String>,
    pub link_names: Vec<String>,
    /// Mass of everything that moves.
    pub mass_kg: f64,
    pub gravity_m_s2: [f64; 3],
    /// Step length the file asks for.
    pub file_step_s: f64,
    /// Step length of the contact profile, which a run uses.
    pub step_s: f64,
    pub cone: FrictionCone,
}

/// Limits read from the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SceneCapacity {
    /// Bodies the broad phase accepts before it refuses.
    pub bodies: usize,
    /// Support points kept for one pair of bodies; the rest are merged and counted.
    pub contacts_per_pair: usize,
}

/// Whose material decided the sliding friction. A tie mixes both materials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrictionSource {
    Floor,
    Robot,
    Both,
}

/// Extremes of the sliding coefficients actually used at contacts with the added floor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundFriction {
    pub least: f64,
    pub most: f64,
    pub decided_by: FrictionSource,
}

impl GroundFriction {
    /// Combine contacts within a step or across steps, including changes in who decides.
    #[must_use]
    pub fn combine(self, other: Self) -> Self {
        Self {
            least: self.least.min(other.least),
            most: self.most.max(other.most),
            decided_by: if self.decided_by == other.decided_by {
                self.decided_by
            } else {
                FrictionSource::Both
            },
        }
    }
}

/// One solved contact point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SceneContact {
    /// First link, or `None` for the fixed world.
    pub link_a: Option<u32>,
    /// Second link, or `None` for the fixed world.
    pub link_b: Option<u32>,
    pub position_m: [f64; 3],
    /// Unit normal from `a` to `b`.
    pub normal: [f64; 3],
    /// Force on `b`, in world axes. The force on `a` is its negative.
    pub force_on_b_n: [f64; 3],
    pub normal_force_n: f64,
    /// Signed distance; negative is penetration.
    pub distance_m: f64,
    pub slip_speed_m_s: f64,
    pub sliding: bool,
}

/// Energy terms of one step, in joules.
///
/// `stored_change = external_work - dissipated - numerical_loss + residual`. The external work includes
/// that of gravity and of the constraints. `constraint_work` states the latter once more.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StepEnergy {
    pub kinetic: f64,
    pub stored_change: f64,
    pub external_work: f64,
    pub constraint_work: f64,
    pub dissipated: f64,
    pub numerical_loss: f64,
    pub residual: f64,
}

/// Outcome of one step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SceneStep {
    pub time_s: f64,
    /// Contact points the solver worked on.
    pub contacts: usize,
    /// Contact points merged into those, see [`SceneCapacity::contacts_per_pair`].
    pub contacts_merged: usize,
    pub energy: StepEnergy,
}

/// World pose and velocity of one link.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinkMotion {
    pub position_m: [f64; 3],
    pub quat_wxyz: [f64; 4],
    pub linear_m_s: [f64; 3],
    pub angular_rad_s: [f64; 3],
}

/// Position servo on one joint, for files that carry no actuators (URDF).
#[derive(Debug, Clone, Copy)]
struct Servo {
    qpos: usize,
    dof: usize,
    kp: f64,
    kd: f64,
}

/// Complete state of a scene, for an exact restart. The second part is the refusal it carried.
#[derive(Debug, Clone)]
pub struct SceneCheckpoint(RoboticsSceneCheckpoint, Option<RefereeRefusal>);

/// A loaded, steppable scene.
pub struct RefereeScene {
    scene: LoadedRoboticsScene,
    // URDF effort and position limits are independent. The engine has no
    // position-limit record for a continuous wheel, even when it has a drive.
    urdf_effort: Option<BTreeMap<usize, f64>>,
    ground_geoms: Vec<usize>,
    facts: SceneFacts,
    notes: Vec<ImportNote>,
    servos: Vec<Servo>,
    fault: Option<RefereeRefusal>,
    profile: ContactProfile,
}

impl RefereeScene {
    /// Load a plain body model, exactly as its MJCF export loads.
    pub fn from_model(model: &crate::model::Robot, options: &SceneOptions) -> Result<Self, String> {
        Self::from_mjcf(&model.mjcf()?, options).map_err(|e| e.to_string())
    }

    /// Load an MJCF text.
    pub fn from_mjcf(xml: &str, options: &SceneOptions) -> Result<Self, RefereeRefusal> {
        Self::from_scaled_mjcf(xml, options, 1.0)
    }

    fn from_scaled_mjcf(
        xml: &str,
        options: &SceneOptions,
        friction_scale: f64,
    ) -> Result<Self, RefereeRefusal> {
        let doc = parse_mjcf_str(xml).map_err(|e| import_refusal("mjcf", &e))?;
        Self::from_scaled_doc(doc, options, friction_scale)
    }

    /// Every MJCF file comes through here. The vertices of its mesh files must be in `doc`.
    fn from_scaled_doc(
        mut doc: MjcfDocument,
        options: &SceneOptions,
        friction_scale: f64,
    ) -> Result<Self, RefereeRefusal> {
        let file_step_s = doc.option.timestep_s;
        let mut notes = Vec::new();
        apply_profile(&mut doc.option, &options.profile, &mut notes)?;
        let overridden = scale_pair_friction(&mut doc, friction_scale);
        let mut scene = LoadedRoboticsScene::from_mjcf_doc(
            &doc,
            &RobotImportOptions::default(),
            &RoboticsImportOptions::default(),
        )
        .map_err(|e| import_refusal("mjcf", &e))?;
        convert_keyframes(&mut scene, &doc.keyframes)?;
        if !overridden {
            scale_friction(&mut scene, friction_scale)?;
        }
        Self::finish(scene, &options.profile, file_step_s, notes)
    }

    /// Load a URDF text. A URDF has no ground and no actuators: see [`Self::add_ground`] and
    /// [`Self::add_servo`].
    pub fn from_urdf(xml: &str, options: &SceneOptions) -> Result<Self, RefereeRefusal> {
        let doc = parse_urdf_str(xml).map_err(|e| import_refusal("urdf", &e))?;
        Self::from_urdf_doc(
            &doc,
            options,
            RobotImportOptions::default(),
            &RoboticsImportOptions::default(),
        )
    }

    fn from_urdf_doc(
        doc: &UrdfDocument,
        options: &SceneOptions,
        mut import: RobotImportOptions,
        colliders: &RoboticsImportOptions,
    ) -> Result<Self, RefereeRefusal> {
        import.floating_root = options.floating_base;
        let mut imported = lower_urdf(doc, &import).map_err(|e| import_refusal("urdf", &e))?;
        // A URDF states no contact settings; the engine would fall back to MJCF's defaults, the
        // pyramidal cone among them. Nothing of the file is overridden, so nothing is noted.
        let file_step_s = imported.option.timestep_s;
        apply_profile(&mut imported.option, &options.profile, &mut Vec::new())?;
        let scene = LoadedRoboticsScene::from_imported(&imported, colliders)
            .map_err(|e| import_refusal("urdf", &e))?;
        let efforts = doc
            .joints
            .iter()
            .filter(|j| j.joint_type != UrdfJointType::Fixed)
            .filter_map(|j| {
                let effort = j.limit?.effort.filter(|e| *e > 0.)?;
                let link = *scene.joint_link_by_name.get(&j.name)?;
                Some((link, effort))
            })
            .collect();
        let mut loaded = Self::finish(scene, &options.profile, file_step_s, Vec::new())?;
        loaded.urdf_effort = Some(efforts);
        Ok(loaded)
    }

    fn finish(
        scene: LoadedRoboticsScene,
        profile: &ContactProfile,
        file_step_s: f64,
        mut notes: Vec<ImportNote>,
    ) -> Result<Self, RefereeRefusal> {
        let model = scene.world.model();
        let bodies = model.link_count() + scene.world.mocap_count() + 1;
        check_capacity("bodies", bodies, MAX_SWEEP_ITEMS)?;
        collect_notes(&scene, &mut notes);
        let gravity = scene.world.config().gravity_world;
        let facts = SceneFacts {
            links: small("links", model.link_count())?,
            nq: small("nq", model.qpos_count())?,
            nv: small("nv", model.dof_count())?,
            geoms: small("geoms", scene.world.geom_count())?,
            controls: scene
                .actuators
                .iter()
                .enumerate()
                .map(|(i, a)| a.name.clone().unwrap_or_else(|| format!("actuator[{i}]")))
                .collect(),
            link_names: model.links().iter().map(|l| l.name().to_owned()).collect(),
            mass_kg: model.links().iter().map(|l| l.inertia().mass()).sum(),
            gravity_m_s2: gravity,
            file_step_s,
            step_s: scene.default_dt_s,
            cone: profile.cone,
        };
        Ok(Self {
            scene,
            urdf_effort: None,
            ground_geoms: Vec::new(),
            facts,
            notes,
            servos: Vec::new(),
            fault: None,
            profile: profile.clone(),
        })
    }

    #[must_use]
    pub fn facts(&self) -> &SceneFacts {
        &self.facts
    }

    /// The contact settings this scene solves with.
    #[must_use]
    pub fn profile(&self) -> &ContactProfile {
        &self.profile
    }

    /// Everything the import changed, inferred or left out. Belongs in the verb's envelope.
    #[must_use]
    pub fn import_notes(&self) -> &[ImportNote] {
        &self.notes
    }

    #[must_use]
    pub fn capacity(&self) -> SceneCapacity {
        SceneCapacity {
            bodies: MAX_SWEEP_ITEMS,
            contacts_per_pair: self.scene.world.config().max_contacts_per_pair,
        }
    }

    /// Add a horizontal ground plane at height `z_m`. Its material is fixed when added.
    /// For a different friction, start a fresh scene: mixed soles may require explicit
    /// contact pairs whose coefficients a later edit to just the plane would not change.
    pub fn add_ground(&mut self, z_m: f64, friction: f64) -> Result<(), RefereeRefusal> {
        self.add_ground_with_priority(z_m, friction, FLOOR_PRIORITY)
    }

    /// Add a plane with a stated material priority. Equal priorities use the engine's mix rule.
    /// Like [`Self::add_ground`], changing friction requires a fresh scene.
    pub fn add_ground_with_priority(
        &mut self,
        z_m: f64,
        friction: f64,
        priority: i32,
    ) -> Result<(), RefereeRefusal> {
        finite("ground.z_m", &[z_m])?;
        finite("ground.friction", &[friction])?;
        if friction < 0.0 {
            return Err(RefereeRefusal::new(
                RefereeRefusalKind::InvalidParameter {
                    field: "ground.friction",
                },
                format!("ground friction must be non-negative, got {friction}"),
            ));
        }
        let pose = Se3::from_parts(So3::identity(), Vec3::new(0.0, 0.0, z_m)).map_err(upstream)?;
        let plane = WorldGeom::new(
            None,
            pose,
            WorldShape::Primitive(ColliderShape::Plane),
            friction,
        );
        // A priority selects the whole material. Keep the profile's normal solve and retain
        // spin and roll from the old equal-priority mix for each foot independently.
        let slide = ContactMaterial::from_sliding_mu(friction)
            .with_priority(priority)
            .with_condim(ContactDim::Slide3)
            .with_solref(SolverRef::Standard {
                timeconst_s: self.profile.contact_timeconst_s,
                dampratio: 1.0,
            })
            .with_solimp(SolverImp::default());
        let world = &mut self.scene.world;
        let policy = world.config().contact_mix_policy();
        let mut material = slide;
        let mut pairs = Vec::new();
        let mut losses = std::collections::BTreeMap::new();
        for id in 0..world.geom_count() {
            let Some(g) = world.geom(id) else { continue };
            // Explicit pairs bypass collision masks, so never create one for a filtered shape.
            if !g.enabled
                || g.link.is_none()
                || (g.contype & plane.conaffinity == 0 && plane.contype & g.conaffinity == 0)
            {
                continue;
            }
            let foot = g.material.unwrap_or_else(|| {
                ContactMaterial::from_sliding_mu(g.friction_mu)
                    .with_condim(g.condim)
                    .with_margin_m(g.margin_m)
            });
            let mut pair = combine_contact_materials_with_policy(&foot, &slide, None, policy)
                .map_err(upstream)?;
            if foot.priority < priority {
                let old = combine_contact_materials_with_policy(
                    &foot,
                    &slide.with_priority(0),
                    None,
                    policy,
                )
                .map_err(upstream)?;
                pair.condim = old.condim;
                if matches!(old.condim, ContactDim::Spin4 | ContactDim::Roll6) {
                    pair.friction[2..].copy_from_slice(&old.friction[2..]);
                }
                pair.adhesion_n = old.adhesion_n;
                if foot.solimp != slide.solimp {
                    losses.insert(id, foot.solimp);
                }
            }
            if pair.condim as usize > material.condim as usize {
                material.condim = pair.condim;
                material.friction[2..].copy_from_slice(&pair.friction[2..]);
            }
            pairs.push((id, foot, pair));
        }
        let id = world
            .add_geom(plane.with_material(material))
            .map_err(upstream)?;
        for (other, foot, pair) in pairs {
            // Homogeneous feet use the plane directly. Don't transfer a six-dimensional
            // foot's drag to a three-dimensional foot or a different six-dimensional foot.
            let common = combine_contact_materials_with_policy(&foot, &material, None, policy)
                .map_err(upstream)?;
            if common != pair {
                let exact = ContactPairOverride {
                    condim: pair.condim,
                    friction: pair.friction,
                    solref: pair.solref,
                    solref_friction: pair.solref_friction,
                    solimp: pair.solimp,
                    margin_m: pair.margin_m,
                    gap_m: pair.gap_m,
                    adhesion_n: pair.adhesion_n,
                };
                world
                    .add_pair_override(id, other, exact)
                    .map_err(upstream)?;
            }
        }
        if !losses.is_empty() {
            let names: std::collections::BTreeMap<_, _> = self
                .scene
                .geom_id_by_name
                .iter()
                .map(|(name, id)| (*id, name))
                .collect();
            let values = |imp: SolverImp| {
                format!(
                    "{} {} {} {} {}",
                    imp.dmin, imp.dmax, imp.width_m, imp.midpoint, imp.power
                )
            };
            for (shape, imp) in losses {
                let item = names
                    .get(&shape)
                    .map_or_else(|| format!("geom[{shape}]"), |s| s.to_string());
                self.notes.push(ImportNote {
                    kind: "floor-solimp",
                    item,
                    detail: format!(
                        "floor priority {priority} replaces geom[{shape}] solimp [{}] with [{}] at floor contacts",
                        values(imp),
                        values(slide.solimp)
                    ),
                });
            }
        }
        self.ground_geoms.push(id);
        self.facts.geoms += 1;
        Ok(())
    }

    /// Read the solver's last contact records. Robot self-contacts and static shapes imported
    /// from a file are not evidence of a contact with an added plane.
    #[must_use]
    pub fn ground_friction(&self) -> Option<GroundFriction> {
        if self.ground_geoms.is_empty() {
            return None;
        }
        let world = &self.scene.world;
        let priority = |id| world.geom(id).map(|g| g.material.map_or(0, |m| m.priority));
        world
            .last_contacts()
            .iter()
            .filter_map(|c| {
                let (a, b) = (c.geom_a?, c.geom_b?);
                let (floor, robot) = match (
                    self.ground_geoms.contains(&a),
                    self.ground_geoms.contains(&b),
                ) {
                    (true, false) => (a, b),
                    (false, true) => (b, a),
                    _ => return None,
                };
                let decided_by = match priority(floor)?.cmp(&priority(robot)?) {
                    std::cmp::Ordering::Greater => FrictionSource::Floor,
                    std::cmp::Ordering::Less => FrictionSource::Robot,
                    std::cmp::Ordering::Equal => FrictionSource::Both,
                };
                let (x, y) = if c.condim == ContactDim::Normal1 {
                    (0.0, 0.0)
                } else {
                    (c.friction[0], c.friction[1])
                };
                Some(GroundFriction {
                    least: x.min(y),
                    most: x.max(y),
                    decided_by,
                })
            })
            .reduce(GroundFriction::combine)
    }

    /// Add a position servo to a hinge or slide joint: `effort = kp (target - q) - kd v`, solved
    /// implicitly and cut off at `max_effort`. Its target becomes the next control input.
    pub fn add_servo(
        &mut self,
        joint: &str,
        kp: f64,
        kd: f64,
        max_effort: f64,
    ) -> Result<(), RefereeRefusal> {
        finite("servo.gains", &[kp, kd, max_effort])?;
        if kp < 0.0 || kd < 0.0 || max_effort <= 0.0 {
            return Err(RefereeRefusal::new(
                RefereeRefusalKind::InvalidParameter { field: "servo" },
                format!(
                    "servo on `{joint}` needs kp >= 0, kd >= 0 and max_effort > 0, \
                     got {kp}, {kd}, {max_effort}"
                ),
            ));
        }
        let (link, qpos, dof) = self.scalar_joint(joint)?;
        self.scene
            .world
            .set_joint_actuator_frc_range(link, Some([-max_effort, max_effort]))
            .map_err(upstream)?;
        self.facts.controls.push(joint.to_owned());
        self.servos.push(Servo { qpos, dof, kp, kd });
        Ok(())
    }

    /// Give every hinge and slide joint a servo sized from the effort limit its file states: full
    /// effort at [`SERVO_FULL_EFFORT_AT`], damping [`SERVO_DAMPING_TIME_S`] times the stiffness.
    ///
    /// Returns the targets that hold the present position. A joint without a stated limit is
    /// refused, because its servo would be a guess.
    pub fn add_effort_servos(&mut self) -> Result<Vec<f64>, RefereeRefusal> {
        let names = self.scene.joint_link_by_name.clone();
        let mut joints: Vec<_> = names.iter().map(|(name, &link)| (link, name)).collect();
        joints.sort_unstable();
        let mut targets = Vec::new();
        for (link, name) in joints {
            let model = self.scene.world.model();
            let joint = model.links()[link].joint();
            if !joint.is_scalar() {
                continue;
            }
            let effort = match &self.urdf_effort {
                Some(stated) => stated.get(&link).copied(),
                None => joint
                    .limits()
                    .map(|l| l.effort())
                    .filter(|e| *e < UNSTATED_EFFORT),
            };
            let (Some(effort), Some(adr)) = (effort, model.qpos_adr(link)) else {
                return Err(RefereeRefusal::new(
                    RefereeRefusalKind::InvalidParameter { field: "servo" },
                    format!(
                        "joint `{name}` states no effort limit, so no servo can be sized for it"
                    ),
                ));
            };
            let kp = effort / SERVO_FULL_EFFORT_AT;
            targets.push(self.scene.world.qpos()[adr]);
            self.add_servo(name, kp, kp * SERVO_DAMPING_TIME_S, effort)?;
        }
        Ok(targets)
    }

    /// Names of the file's keyframes.
    pub fn keyframes(&self) -> impl Iterator<Item = &str> {
        self.scene
            .keyframes
            .iter()
            .filter_map(|k| k.name.as_deref())
    }

    /// Control values a keyframe of the file states.
    #[must_use]
    pub fn keyframe_control(&self, name: &str) -> Option<&[f64]> {
        let key = self
            .scene
            .keyframes
            .iter()
            .find(|k| k.name.as_deref() == Some(name))?;
        Some(&key.ctrl)
    }

    /// Whether anything fixed to the world can be touched.
    #[must_use]
    pub fn has_fixed_shapes(&self) -> bool {
        (0..self.scene.world.geom_count())
            .filter_map(|id| self.scene.world.geom(id))
            .any(|g| g.link.is_none())
    }

    /// Height of the lowest point of everything that moves, in its present pose. `None` if nothing
    /// that moves has a shape.
    pub fn lowest_point_m(&mut self) -> Result<Option<f64>, RefereeRefusal> {
        let mut lowest: Option<f64> = None;
        for id in 0..self.scene.world.geom_count() {
            let Some(geom) = self.scene.world.geom(id).filter(|g| g.link.is_some()) else {
                continue;
            };
            let shape = geom.shape.clone();
            let pose = self.scene.world.geom_pose(id).map_err(upstream)?;
            let down = pose
                .inverse()
                .and_then(|p| p.transform_vector(Vec3::new(0.0, 0.0, -1.0)))
                .map_err(upstream)?;
            let down = [down.x, down.y, down.z];
            let point = match &shape {
                WorldShape::Primitive(s) => s.support_local(down),
                WorldShape::Hull(h) => Some(h.brute_force_support(down).1),
                _ => None,
            };
            let Some([x, y, z]) = point else {
                return Err(RefereeRefusal::new(
                    RefereeRefusalKind::InvalidParameter { field: "scene" },
                    format!(
                        "shape {id} is neither a solid primitive nor a convex hull, so its lowest point is unknown"
                    ),
                ));
            };
            let z = pose
                .transform_point(Vec3::new(x, y, z))
                .map_err(upstream)?
                .z;
            lowest = Some(lowest.map_or(z, |l| l.min(z)));
        }
        Ok(lowest)
    }

    /// Advance by `h` seconds with one value per entry of [`SceneFacts::controls`].
    ///
    /// On a refusal before the step the state is unchanged. If the engine could not collide some
    /// pair of shapes, the step is refused and so is every later one until [`Self::restore`].
    pub fn step(&mut self, control: &[f64], h: Rational) -> Result<SceneStep, RefereeRefusal> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        if control.len() != self.facts.controls.len() {
            return Err(RefereeRefusal::length_mismatch(
                "control",
                self.facts.controls.len(),
                control.len(),
            ));
        }
        finite("control", control)?;
        let h = h.to_f64().ok_or_else(|| {
            RefereeRefusal::new(
                RefereeRefusalKind::InvalidStep,
                format!("step {}/{} s is not a positive duration", h.num(), h.den()),
            )
        })?;
        let before = self.scene.world.narrowphase_error_count();
        let report = self.advance(control, h);
        let report = self.unless_missed(before, report)?;
        Ok(convert_step(&report))
    }

    /// `report`, unless the engine missed a pair since it had missed `before`. Asked before the
    /// report is looked at: an error of the engine must not hide the pair.
    fn unless_missed(
        &mut self,
        before: u64,
        report: Result<WorldStepReport, RefereeRefusal>,
    ) -> Result<WorldStepReport, RefereeRefusal> {
        if let Some(fault) = missed_pairs(&self.scene, before) {
            self.fault = Some(fault.clone());
            return Err(fault);
        }
        report
    }

    fn advance(&mut self, control: &[f64], h: f64) -> Result<WorldStepReport, RefereeRefusal> {
        let (file, servo) = control.split_at(control.len() - self.servos.len());
        if self.servos.is_empty() {
            return self.scene.step_ctrl(h, file).map_err(upstream);
        }
        // Only a file without actuators gets servos here, because the engine evaluates a file's
        // actuators inside `step_ctrl`, which takes no servo terms.
        if !file.is_empty() {
            return Err(RefereeRefusal::new(
                RefereeRefusalKind::InvalidParameter { field: "servo" },
                "this file has its own actuators; add servos only to a file without any",
            ));
        }
        let mut cmd = WorldCommand::zero(self.facts.nv as usize);
        let q = self.scene.world.qpos();
        for (s, target) in self.servos.iter().zip(servo) {
            cmd.act_stiffness[s.dof] = s.kp;
            cmd.act_displacement[s.dof] = q[s.qpos] - target;
            cmd.act_damping[s.dof] = s.kd;
        }
        self.scene.step(h, &cmd).map_err(upstream)
    }

    /// Generalized position and velocity in the engine's own coordinates.
    #[must_use]
    pub fn state(&self) -> RefereeState {
        RefereeState {
            q: self.scene.world.qpos().to_vec(),
            v: self.scene.world.qvel().to_vec(),
        }
    }

    /// Contacts solved in the last step.
    #[must_use]
    pub fn contacts(&self) -> Vec<SceneContact> {
        self.scene
            .world
            .last_contacts()
            .iter()
            .map(convert_contact)
            .collect()
    }

    /// Sum of the forces the fixed world exerts on everything that moves.
    #[must_use]
    pub fn support_force_n(&self) -> [f64; 3] {
        let mut sum = [0.0; 3];
        for c in self.contacts() {
            let sign = match (c.link_a, c.link_b) {
                (None, Some(_)) => 1.0,
                (Some(_), None) => -1.0,
                _ => continue,
            };
            for (s, f) in sum.iter_mut().zip(c.force_on_b_n) {
                *s += sign * f;
            }
        }
        sum
    }

    /// World pose and velocity of a link.
    pub fn link_motion(&mut self, link: &str) -> Result<LinkMotion, RefereeRefusal> {
        let index = *self.scene.link_index_by_name.get(link).ok_or_else(|| {
            RefereeRefusal::new(
                RefereeRefusalKind::UnknownName { what: "link" },
                format!("the robot has no link `{link}`"),
            )
        })?;
        let (pose, linear, angular) = self
            .scene
            .world
            .body_pose_and_twist(index)
            .map_err(upstream)?;
        let t = pose.translation();
        let q = *pose.rotation().as_quat();
        Ok(LinkMotion {
            position_m: [t.x, t.y, t.z],
            quat_wxyz: [q.w, q.x, q.y, q.z],
            linear_m_s: [linear.x, linear.y, linear.z],
            angular_rad_s: [angular.x, angular.y, angular.z],
        })
    }

    /// Start at time 0, at rest, with the named hinge and slide joints at the given positions. Every
    /// other joint goes to 0, or to the end of its range nearest 0.
    ///
    /// A joint that starts outside its range is thrown back with a violent jerk, so such a position
    /// is refused.
    pub fn start_at(&mut self, joints: &[(&str, f64)]) -> Result<(), RefereeRefusal> {
        let model = self.scene.world.model();
        let mut q = model.neutral_qpos();
        for (index, link) in model.links().iter().enumerate() {
            if link.joint().is_scalar()
                && let (Some(adr), Some(range)) = (model.qpos_adr(index), link.joint().limits())
            {
                q[adr] = q[adr].clamp(range.lower(), range.upper());
            }
        }
        for &(joint, value) in joints {
            let (link, adr, _) = self.scalar_joint(joint)?;
            let (lower, upper) = self.scene.world.model().links()[link]
                .joint()
                .limits()
                .map_or((f64::NEG_INFINITY, f64::INFINITY), |r| {
                    (r.lower(), r.upper())
                });
            if !value.is_finite() || value < lower || value > upper {
                return Err(RefereeRefusal::new(
                    RefereeRefusalKind::InvalidParameter { field: "start_at" },
                    format!(
                        "joint `{joint}` cannot start at {value}; its range is {lower} to {upper}"
                    ),
                ));
            }
            q[adr] = value;
        }
        let v = vec![0.0; self.facts.nv as usize];
        self.scene.reset_to_neutral().map_err(upstream)?;
        self.scene
            .world
            .reset_state(0.0, &q, &v)
            .map_err(upstream)?;
        self.fault = None;
        Ok(())
    }

    /// Start at time 0 from a state in the coordinates of [`Self::state`]. Joint ranges are not
    /// checked: a running robot can be a little outside them.
    pub fn start_from(&mut self, state: &RefereeState) -> Result<(), RefereeRefusal> {
        for (field, values, count) in [
            ("q", &state.q, self.facts.nq as usize),
            ("v", &state.v, self.facts.nv as usize),
        ] {
            if values.len() != count {
                return Err(RefereeRefusal::length_mismatch(field, count, values.len()));
            }
            finite(field, values)?;
        }
        self.scene.reset_to_neutral().map_err(upstream)?;
        self.scene
            .world
            .reset_state(0.0, &state.q, &state.v)
            .map_err(upstream)?;
        self.fault = None;
        Ok(())
    }

    /// Link, position index and velocity index of a hinge or slide joint.
    fn scalar_joint(&self, joint: &str) -> Result<(usize, usize, usize), RefereeRefusal> {
        let link = *self.scene.joint_link_by_name.get(joint).ok_or_else(|| {
            RefereeRefusal::new(
                RefereeRefusalKind::UnknownName { what: "joint" },
                format!("the robot has no joint `{joint}`"),
            )
        })?;
        let model = self.scene.world.model();
        let kind = model.links()[link].joint().kind();
        if !matches!(kind, JointKind::Revolute | JointKind::Prismatic) {
            return Err(RefereeRefusal::new(
                RefereeRefusalKind::InvalidParameter { field: "joint" },
                format!("joint `{joint}` is {kind:?}, not a hinge or a slide"),
            ));
        }
        match (model.qpos_adr(link), model.dof_adr(link)) {
            (Some(qpos), Some(dof)) => Ok((link, qpos, dof)),
            _ => Err(upstream(format!("joint `{joint}` has no coordinate"))),
        }
    }

    /// Start from a keyframe of the file.
    pub fn apply_keyframe(&mut self, name: &str) -> Result<(), RefereeRefusal> {
        self.scene.reset_to_keyframe(name).map_err(upstream)?;
        self.fault = None;
        Ok(())
    }

    #[must_use]
    pub fn checkpoint(&self) -> SceneCheckpoint {
        SceneCheckpoint(self.scene.checkpoint_full(), self.fault.clone())
    }

    /// Return to a checkpoint of this scene. Clears a refusal that happened after it; one from
    /// before it comes back, because that state already misses a contact.
    pub fn restore(&mut self, checkpoint: &SceneCheckpoint) -> Result<(), RefereeRefusal> {
        self.scene.restore_full(&checkpoint.0).map_err(upstream)?;
        self.fault.clone_from(&checkpoint.1);
        Ok(())
    }

    /// BLAKE3 of time, positions, velocities and actuator activations, as 64 hex digits.
    #[must_use]
    pub fn state_digest(&self) -> String {
        scene_state_digest(&self.scene)
    }
}

/// Matches pinned `fs_runtime::robotics_import`'s `override_contacts` gate.
fn contact_override_enabled(option: &MjcfOption) -> bool {
    option
        .flags
        .get("override")
        .is_some_and(|v| v.eq_ignore_ascii_case("enable"))
}

// Explicit pairs and a global contact override are lowered separately from
// the individual geoms in both the direct and virtual-asset import paths.
fn scale_pair_friction(doc: &mut fs_io::mjcf::MjcfDocument, factor: f64) -> bool {
    if factor == 1.0 {
        return false;
    }
    for pair in &mut doc.contact_pairs {
        for mu in &mut pair.friction {
            *mu *= factor;
        }
    }
    if contact_override_enabled(&doc.option)
        && let Some(frictions) = &mut doc.option.o_friction
    {
        for mu in frictions {
            *mu *= factor;
        }
        return true;
    }
    false
}

fn scale_friction(scene: &mut LoadedRoboticsScene, scale: f64) -> Result<(), RefereeRefusal> {
    if scale != 1.0 {
        let world = &mut scene.world;
        // Include unnamed shapes and any floor that came with the file.
        for id in 0..world.geom_count() {
            let friction = world
                .geom_friction(id)
                .ok_or_else(|| upstream("missing geom material"))?;
            world
                .set_geom_friction_tuple(id, friction.map(|mu| mu * scale))
                .map_err(upstream)?;
        }
    }
    Ok(())
}

fn missed_pairs(scene: &LoadedRoboticsScene, before: u64) -> Option<RefereeRefusal> {
    let refused = scene.world.narrowphase_error_count().saturating_sub(before);
    (refused > 0).then(|| {
        let reason = scene
            .world
            .last_narrowphase_error()
            .unwrap_or("no reason given");
        RefereeRefusal::new(
            RefereeRefusalKind::ContactPair { refused },
            format!(
                "the engine could not collide {refused} pair(s) of shapes, so this step \
                     misses their contacts: {reason}"
            ),
        )
    })
}

fn scene_state_digest(scene: &LoadedRoboticsScene) -> String {
    let checkpoint = scene.checkpoint_full();
    let mut bytes = b"frob.scene-state/1\0".to_vec();
    bytes.extend_from_slice(&checkpoint.time_s().to_bits().to_le_bytes());
    for part in [
        scene.world.qpos(),
        scene.world.qvel(),
        &checkpoint.activations(),
    ] {
        bytes.extend_from_slice(&(part.len() as u64).to_le_bytes());
        for x in part {
            bytes.extend_from_slice(&x.to_bits().to_le_bytes());
        }
    }
    digest::blake3_hex(&bytes)
}

/// A keyframe states a floating body's world pose and its linear velocity in world axes. The engine
/// takes both relative to the body's starting pose but copies the file's numbers unchanged, which
/// would drop a robot from twice its height. Angular velocity is in body axes on both sides.
fn convert_keyframes(
    scene: &mut LoadedRoboticsScene,
    file: &[MjcfKeyframe],
) -> Result<(), RefereeRefusal> {
    let model = scene.world.model();
    let mut floating = Vec::new();
    for (index, link) in model.links().iter().enumerate() {
        if link.joint().kind() == JointKind::Free
            && let (Some(q), Some(v)) = (model.qpos_adr(index), model.dof_adr(index))
        {
            let from_start = link.parent_from_child_zero().inverse().map_err(upstream)?;
            floating.push((q, v, from_start));
        }
    }
    for (key, stated) in scene.keyframes.iter_mut().zip(file) {
        for &(q, v, from_start) in &floating {
            // A keyframe without `qpos` already means the starting pose.
            if !stated.qpos.is_empty() {
                let p = &mut key.qpos[q..q + 7];
                let turn = Quat {
                    w: p[3],
                    x: p[4],
                    y: p[5],
                    z: p[6],
                };
                let turn = So3::try_from_quat(turn).map_err(upstream)?;
                let world = Se3::from_parts(turn, Vec3::new(p[0], p[1], p[2])).map_err(upstream)?;
                let moved = from_start.compose(world).map_err(upstream)?;
                let (t, r) = (moved.translation(), *moved.rotation().as_quat());
                p.copy_from_slice(&[t.x, t.y, t.z, r.w, r.x, r.y, r.z]);
            }
            let u = &mut key.qvel[v..v + 3];
            let turned = from_start
                .transform_vector(Vec3::new(u[0], u[1], u[2]))
                .map_err(upstream)?;
            u.copy_from_slice(&[turned.x, turned.y, turned.z]);
        }
    }
    Ok(())
}

/// Put the profile's settings over the file's, and note each one that differs from the file's.
fn apply_profile(
    option: &mut MjcfOption,
    profile: &ContactProfile,
    notes: &mut Vec<ImportNote>,
) -> Result<(), RefereeRefusal> {
    profile.check().map_err(|reason| {
        RefereeRefusal::new(
            RefereeRefusalKind::InvalidParameter { field: "profile" },
            reason,
        )
    })?;
    let mut note = |kind: &'static str, item: &str, file: String, used: String| {
        notes.push(ImportNote {
            kind,
            item: item.to_owned(),
            detail: format!(
                "the file gives or defaults to {file}; solved with {used} (profile {})",
                profile.name
            ),
        });
    };
    if !option.cone.eq_ignore_ascii_case(profile.cone.as_str()) {
        note(
            "cone-override",
            "option.cone",
            option.cone.clone(),
            profile.cone.as_str().to_owned(),
        );
    }
    if !option.solver.eq_ignore_ascii_case(profile.solver.as_mjcf()) {
        let used = profile.solver.as_mjcf().to_owned();
        note(
            "profile-override",
            "option.solver",
            option.solver.clone(),
            used,
        );
    }
    let numbers = [
        (
            "option.iterations",
            option.iterations as f64,
            f64::from(profile.iterations),
        ),
        ("option.tolerance", option.tolerance, profile.tolerance),
        ("option.impratio", option.impratio, profile.impratio),
        (
            "option.noslip_iterations",
            option.noslip_iterations as f64,
            f64::from(profile.noslip_iterations),
        ),
        ("option.timestep", option.timestep_s, profile.step_s()),
    ];
    for (item, file, used) in numbers {
        if file.to_bits() != used.to_bits() {
            note("profile-override", item, file.to_string(), used.to_string());
        }
    }
    let solref = MjcfSolRef::TimeConstDampRatio {
        timeconst_s: profile.contact_timeconst_s,
        dampratio: 1.0,
    };
    if !contact_override_enabled(option) {
        // The parser retains optional `o_*` values even when `<flag override="enable"/>` is
        // absent or disabled. Drop dormant overrides before enabling `override` for the profile's
        // `o_solref` so non-profile fields preserve the file's original activation semantics.
        option.o_margin = None;
        option.o_solimp = None;
        option.o_friction = None;
        option.o_solref = None;
    }
    if let Some(file) = option.o_solref.filter(|s| *s != solref) {
        note(
            "profile-override",
            "option.o_solref",
            format!("{file:?}"),
            format!("{solref:?}"),
        );
    }
    option.cone = profile.cone.as_str().to_owned();
    option.solver = profile.solver.as_mjcf().to_owned();
    option.iterations = profile.iterations as usize;
    option.tolerance = profile.tolerance;
    option.impratio = profile.impratio;
    option.noslip_iterations = profile.noslip_iterations as usize;
    option.timestep_s = profile.step_s();
    // With the override flag the engine replaces the `solref` of every contact. Non-profile
    // `o_margin`, `o_solimp` and `o_friction` fields remain only when the file already enabled
    // `override`; absent fields stay `None` and preserve per-geom and per-pair values.
    option
        .flags
        .insert("override".to_owned(), "enable".to_owned());
    option.o_solref = Some(solref);
    Ok(())
}

fn collect_notes(scene: &LoadedRoboticsScene, notes: &mut Vec<ImportNote>) {
    let mut note = |kind, item: &str, detail: String| {
        notes.push(ImportNote {
            kind,
            item: item.to_owned(),
            detail,
        });
    };
    let receipt = &scene.import_receipt;
    for u in &receipt.unsupported_elements {
        let item = u
            .attribute
            .as_ref()
            .map_or_else(|| u.element.clone(), |a| format!("{}.{a}", u.element));
        note(
            "unsupported",
            &item,
            format!("line {}: {}", u.line, u.reason),
        );
    }
    for r in &receipt.inferred_inertias {
        note(
            "inertia-from-shape",
            &r.link_name,
            format!("{} kg computed from {} shape(s)", r.mass_kg, r.geom_count),
        );
    }
    for r in &receipt.repaired_inertias {
        note(
            "inertia-repaired",
            &r.link_name,
            format!("policy {}", r.policy),
        );
    }
    for r in &receipt.welded_links {
        note(
            "link-fused",
            &r.link_name,
            format!("{} kg moved into {}", r.mass_kg, r.parent_name),
        );
    }
    let load = &scene.load_receipt;
    if load.skipped_visual_geoms > 0 {
        note(
            "visual-shapes-skipped",
            "geom",
            format!("{} shape(s) that never collide", load.skipped_visual_geoms),
        );
    }
    for id in 0..scene.world.geom_count() {
        let Some(geom) = scene.world.geom(id) else {
            continue;
        };
        if geom.link.is_none()
            && matches!(geom.shape, WorldShape::Primitive(ColliderShape::Box { .. }))
        {
            let name = scene
                .geom_id_by_name
                .iter()
                .find(|(_, g)| **g == id)
                .map_or_else(|| format!("geom[{id}]"), |(n, _)| n.clone());
            note(
                "sharp-edge",
                &name,
                "a wheel can climb a sharp fixed edge at any friction; round it".to_owned(),
            );
        }
    }
}

fn convert_contact(c: &ContactOutcome) -> SceneContact {
    let link = |l: Option<usize>| l.and_then(|i| u32::try_from(i).ok());
    let mut force = [0.0; 3];
    for (i, f) in force.iter_mut().enumerate() {
        *f = c.normal[i] * c.normal_force_n
            + c.tangent1[i] * c.friction_force[0]
            + c.tangent2[i] * c.friction_force[1];
    }
    SceneContact {
        link_a: link(c.link_a),
        link_b: link(c.link_b),
        position_m: c.position,
        normal: c.normal,
        force_on_b_n: force,
        normal_force_n: c.normal_force_n,
        distance_m: c.distance_m,
        slip_speed_m_s: c.slip_speed_m_s,
        sliding: c.regime == ContactRegime::Slipping,
    }
}

fn convert_step(r: &WorldStepReport) -> SceneStep {
    let e = &r.metric_receipt.energy;
    SceneStep {
        time_s: r.time_s,
        contacts: r.contact_count,
        contacts_merged: r.contacts_culled,
        energy: StepEnergy {
            kinetic: e.kinetic_after_j,
            stored_change: e.stored_change_j,
            external_work: e.external_work_j,
            constraint_work: e.constraint_work_j,
            dissipated: e.physical_dissipation_j,
            numerical_loss: e.numerical_loss_j,
            residual: e.energy_residual_j,
        },
    }
}

fn check_capacity(what: &'static str, required: usize, limit: usize) -> Result<(), RefereeRefusal> {
    if required <= limit {
        return Ok(());
    }
    Err(RefereeRefusal::new(
        RefereeRefusalKind::Capacity {
            what,
            observed: limit,
            required,
        },
        format!("this scene needs {required} {what}; the engine takes {limit}"),
    ))
}

fn small(what: &'static str, n: usize) -> Result<u32, RefereeRefusal> {
    check_capacity(what, n, u32::MAX as usize)?;
    Ok(n as u32)
}

fn finite(field: &'static str, values: &[f64]) -> Result<(), RefereeRefusal> {
    match values.iter().position(|v| !v.is_finite()) {
        Some(index) => Err(RefereeRefusal::non_finite(field, index)),
        None => Ok(()),
    }
}

fn import_refusal(format: &'static str, error: &dyn std::fmt::Display) -> RefereeRefusal {
    RefereeRefusal::new(RefereeRefusalKind::Import { format }, error.to_string())
}

fn upstream(error: impl std::fmt::Display) -> RefereeRefusal {
    RefereeRefusal::new(RefereeRefusalKind::Upstream, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    // URDF has no initial velocity. Give its free joint the same launch as the MJCF box.
    const BOX_URDF: &str = r#"<robot name="slider"><link name="box">
        <inertial><mass value="2"/>
          <inertia ixx="0.008333333333333333" iyy="0.008333333333333333" izz="0.013333333333333334"
                   ixy="0" ixz="0" iyz="0"/>
        </inertial>
        <collision><geometry><box size="0.2 0.2 0.1"/></geometry></collision>
      </link></robot>"#;
    const BOX_MJCF: &str = r#"<mujoco><worldbody><body name="box"><freejoint/>
        <geom type="box" size="0.1 0.1 0.05" mass="2"/>
      </body></worldbody></mujoco>"#;

    fn sliding_box_on_added_floor(mu: f64) {
        const SPEED: f64 = 2.0;
        let options = SceneOptions::default();
        for (format, mut scene) in [
            ("URDF", RefereeScene::from_urdf(BOX_URDF, &options).unwrap()),
            ("MJCF", RefereeScene::from_mjcf(BOX_MJCF, &options).unwrap()),
        ] {
            scene.add_ground(-0.05, mu).unwrap();
            let world = &mut scene.scene.world;
            let q = world.qpos().to_vec();
            world
                .reset_state(0.0, &q, &[SPEED, 0.0, 0.0, 0.0, 0.0, 0.0])
                .unwrap();
            let start = scene.link_motion("box").unwrap();
            assert!((start.linear_m_s[0] - SPEED).abs() < 1e-12);
            for _ in 0..750 {
                scene.step(&[], Rational::from_raw(1, 500)).unwrap();
            }
            let end = scene.link_motion("box").unwrap();
            let distance = end.position_m[0] - start.position_m[0];
            let expected = SPEED * SPEED / (2.0 * mu * 9.81);
            assert!(
                (distance / expected - 1.0).abs() < 0.02,
                "{format} floor {mu}: slid {distance} m, expected {expected} m"
            );
            assert!(end.linear_m_s[0].abs() < 1e-3, "{format}: {end:?}");
            assert_eq!(
                scene.ground_friction(),
                Some(GroundFriction {
                    least: mu,
                    most: mu,
                    decided_by: FrictionSource::Floor,
                }),
                "{format}: floor {mu}"
            );
        }
    }

    #[test]
    fn sliding_box_stops_on_added_floor_at_point_four() {
        sliding_box_on_added_floor(0.4);
    }

    #[test]
    fn sliding_box_stops_on_added_floor_at_point_two() {
        sliding_box_on_added_floor(0.2);
    }

    #[test]
    fn sliding_box_stops_on_added_floor_at_point_eight() {
        sliding_box_on_added_floor(0.8);
    }

    #[test]
    fn added_floor_respects_priorities_and_reports_the_solved_coefficients() {
        use FrictionSource::{Both, Floor, Robot};

        for (robot, floor, mu, expected, source) in [
            (0, 0, 0.4, 0.5, Both),
            (0, 1, 0.4, 0.4, Floor),
            (1, 1, 0.4, 0.5, Both),
            (1, 1, 0.8, 0.8, Both),
            (2, 1, 0.8, 0.5, Robot),
        ] {
            let xml = BOX_MJCF.replace(
                "<geom ",
                &format!(r#"<geom priority="{robot}" friction="0.5 0 0" "#),
            );
            let mut scene = RefereeScene::from_mjcf(&xml, &SceneOptions::default()).unwrap();
            scene.add_ground_with_priority(-0.05, mu, floor).unwrap();
            assert_eq!(scene.ground_friction(), None);
            for _ in 0..10 {
                scene.step(&[], Rational::from_raw(1, 500)).unwrap();
            }
            assert_eq!(
                scene.ground_friction(),
                Some(GroundFriction {
                    least: expected,
                    most: expected,
                    decided_by: source,
                }),
                "robot priority {robot}, floor priority {floor}, floor friction {mu}"
            );
            for contact in scene.scene.world.last_contacts() {
                assert_eq!(contact.condim, ContactDim::Slide3);
            }
        }
    }

    #[test]
    fn a_six_dimensional_foot_keeps_its_spin_down_time() {
        let xml = r#"<mujoco><worldbody><body name="foot" pos="0 0 0.05"><freejoint/>
            <geom type="sphere" size="0.05" mass="2" condim="6" friction="0.4 0.01 0.002"/>
          </body></worldbody></mujoco>"#;
        let spin_down = |original: bool| {
            let mut scene = RefereeScene::from_mjcf(xml, &SceneOptions::default()).unwrap();
            if original {
                // The previous floor had no explicit material. Don't use the new mixer as
                // its own oracle. Equal sliding coefficients isolate the rotational modes.
                let plane = WorldGeom::new(
                    None,
                    Se3::from_parts(So3::identity(), Vec3::new(0.0, 0.0, 0.0)).unwrap(),
                    WorldShape::Primitive(ColliderShape::Plane),
                    0.4,
                );
                scene.scene.world.add_geom(plane).unwrap();
            } else {
                scene.add_ground(0.0, 0.4).unwrap();
                let floor = scene.scene.world.geom(1).unwrap();
                assert_eq!(floor.condim, ContactDim::Roll6);
            }
            let world = &mut scene.scene.world;
            let q = world.qpos().to_vec();
            world
                .reset_state(0.0, &q, &[0.0, 0.0, 0.0, 0.0, 0.0, 12.0])
                .unwrap();
            for step in 1..=500 {
                scene.step(&[], Rational::from_raw(1, 500)).unwrap();
                if scene.link_motion("foot").unwrap().angular_rad_s[2].abs() < 3.0 {
                    let contact = &scene.scene.world.last_contacts()[0];
                    assert_eq!(contact.condim, ContactDim::Roll6);
                    assert_eq!(&contact.friction[2..], &[0.01, 0.002, 0.002]);
                    return step;
                }
            }
            panic!("the foot did not spin down from 12 to 3 rad/s in one second")
        };
        let before = spin_down(true);
        assert!(before > 1);
        assert_eq!(spin_down(false), before);
    }

    #[test]
    fn a_mixed_sole_keeps_each_shapes_rotation_and_collision_mask() {
        let xml = r#"<mujoco><worldbody><body name="shoe"><freejoint/>
            <geom name="heel" pos="-0.2 0 0" type="sphere" size="0.05" mass="1"
                  condim="6" friction="1 0.01 0.002"/>
            <geom name="toe" pos="0.2 0 0" type="sphere" size="0.05" mass="1"
                  condim="6" friction="1 0.02 0.003"/>
            <geom name="sole" type="sphere" size="0.05" mass="1" condim="3"/>
            <geom name="masked" pos="0 0.2 0" type="sphere" size="0.05" mass="1"
                  contype="2" conaffinity="2" condim="4" solimp="0.2 0.8 0.01"/>
          </body></worldbody></mujoco>"#;
        let mut scene = RefereeScene::from_mjcf(xml, &SceneOptions::default()).unwrap();
        scene.add_ground(-0.05, 0.2).unwrap();
        assert!(
            !scene
                .import_notes()
                .iter()
                .any(|n| n.kind == "floor-solimp")
        );
        for _ in 0..5 {
            scene.step(&[], Rational::from_raw(1, 500)).unwrap();
        }
        let contacts = scene.scene.world.last_contacts();
        assert_eq!(contacts.len(), 3);
        let by_name = |name: &str| {
            let id = scene.scene.geom_id_by_name[name];
            contacts
                .iter()
                .find(|c| c.geom_a == Some(id) || c.geom_b == Some(id))
        };
        assert!(by_name("masked").is_none());
        assert_eq!(by_name("sole").unwrap().condim, ContactDim::Slide3);
        for (name, spin, roll) in [("heel", 0.01, 0.002), ("toe", 0.02, 0.003)] {
            let c = by_name(name).unwrap();
            assert_eq!(c.condim, ContactDim::Roll6);
            assert_eq!(c.friction, [0.2, 0.2, spin, roll, roll]);
        }
    }

    #[test]
    fn added_floor_uses_the_profile_and_refuses_invalid_friction_before_insertion() {
        let options = SceneOptions {
            profile: ContactProfile::named("round-pgs-noslip-stiff").unwrap(),
            ..SceneOptions::default()
        };
        let mut scene = RefereeScene::from_urdf(BOX_URDF, &options).unwrap();
        let before = scene.facts().geoms;
        for mu in [-0.01, f64::NAN, f64::INFINITY] {
            assert!(scene.add_ground(-0.05, mu).is_err());
        }
        assert_eq!(scene.facts().geoms, before);
        scene.add_ground(-0.05, 0.0).unwrap();
        let floor = scene.scene.world.geom(before as usize).unwrap();
        let material = floor.material.unwrap();
        assert_eq!(material.priority, 1);
        assert_eq!(material.condim, ContactDim::Slide3);
        assert_eq!(material.solimp, SolverImp::default());
        assert_eq!(
            material.solref,
            SolverRef::Standard {
                timeconst_s: options.profile.contact_timeconst_s,
                dampratio: 1.0,
            }
        );
    }

    #[test]
    fn capacity_refusal_names_both_numbers() {
        assert!(check_capacity("bodies", MAX_SWEEP_ITEMS, MAX_SWEEP_ITEMS).is_ok());
        let refusal = check_capacity("bodies", MAX_SWEEP_ITEMS + 1, MAX_SWEEP_ITEMS).unwrap_err();
        assert_eq!(
            refusal.kind,
            RefereeRefusalKind::Capacity {
                what: "bodies",
                observed: MAX_SWEEP_ITEMS,
                required: MAX_SWEEP_ITEMS + 1,
            }
        );
    }

    fn override_test_mjcf(option_block: &str) -> String {
        format!(
            r#"<mujoco>{option_block}
              <worldbody>
                <geom name="floor" type="plane" size="0 0 1"
                      margin="0.02" friction="0.7 0.005 0.0001"
                      solref="0.1 1" solimp="0.3 0.6 0.002 0.4 3"/>
                <body name="box" pos="0 0 0.05"><freejoint/>
                  <geom name="box_geom" type="box" size="0.1 0.1 0.05" mass="2"
                        margin="0.02" friction="0.7 0.005 0.0001"
                        solref="0.1 1" solimp="0.3 0.6 0.002 0.4 3"/>
                </body>
              </worldbody>
            </mujoco>"#
        )
    }

    #[test]
    fn apply_profile_matches_upstream_override_activation_across_present_dormant_and_absent_fields()
    {
        let options = SceneOptions {
            profile: ContactProfile::named("round-pgs-noslip-stiff").unwrap(),
            ..SceneOptions::default()
        };
        let profile_solref = SolverRef::Standard {
            timeconst_s: options.profile.contact_timeconst_s,
            dampratio: 1.0,
        };
        let geom_solimp = SolverImp::from_mj_array([0.3, 0.6, 0.002, 0.4, 3.0]).unwrap();
        let override_solimp = SolverImp::from_mj_array([0.2, 0.25, 0.001, 0.5, 2.0]).unwrap();
        let geom_friction = [0.7, 0.7, 0.005, 0.0001, 0.0001];
        let override_friction = [0.4, 0.4, 0.005, 0.0001, 0.0001];

        let cases = [
            (
                "plain",
                r#"<option timestep="0.002"/>"#,
                None,
                geom_solimp,
                geom_friction,
                false,
            ),
            (
                "absent-dormant",
                r#"<option timestep="0.002" o_margin="0" o_solimp="0.2 0.25 0.001 0.5 2" o_friction="0 0 0 0 0" o_solref="0.1 1"/>"#,
                None,
                geom_solimp,
                geom_friction,
                false,
            ),
            (
                "disabled-dormant",
                r#"<option timestep="0.002" o_margin="0" o_solimp="0.2 0.25 0.001 0.5 2" o_friction="0 0 0 0 0" o_solref="0.1 1"><flag override="disable"/></option>"#,
                None,
                geom_solimp,
                geom_friction,
                false,
            ),
            (
                "multi-option-disabled",
                r#"<option timestep="0.002" o_margin="0.03" o_friction="0 0 0 0 0"><flag override="enable"/></option><option><flag override="disable"/></option>"#,
                None,
                geom_solimp,
                geom_friction,
                false,
            ),
            (
                "enabled-all-absent",
                r#"<option timestep="0.002"><flag override="enable"/></option>"#,
                None,
                geom_solimp,
                geom_friction,
                false,
            ),
            (
                "enabled-zero-margin-only",
                r#"<option timestep="0.002" o_margin="0"><flag override="enable"/></option>"#,
                Some(0.0),
                geom_solimp,
                geom_friction,
                false,
            ),
            (
                "enabled-friction-and-solref-only",
                r#"<option timestep="0.002" o_friction="0.4 0.4 0.005 0.0001 0.0001" o_solref="0.1 1"><flag override="enable"/></option>"#,
                None,
                geom_solimp,
                override_friction,
                true,
            ),
            (
                "enabled-all-present",
                r#"<option timestep="0.002" o_margin="0.03" o_solimp="0.2 0.25 0.001 0.5 2" o_friction="0.4 0.4 0.005 0.0001 0.0001" o_solref="0.1 1"><flag override="enable"/></option>"#,
                Some(0.03),
                override_solimp,
                override_friction,
                true,
            ),
        ];

        for (
            label,
            option_block,
            expected_margin,
            expected_solimp,
            expected_friction,
            solref_note,
        ) in cases
        {
            let xml = override_test_mjcf(option_block);
            let parsed = parse_mjcf_str(&xml).unwrap();
            let raw_upstream = LoadedRoboticsScene::from_mjcf_doc(
                &parsed,
                &RobotImportOptions::default(),
                &RoboticsImportOptions::default(),
            )
            .unwrap();
            let scene = RefereeScene::from_mjcf(&xml, &options).unwrap();

            assert_eq!(
                scene.scene.world.config().contact_margin_override_m,
                raw_upstream.world.config().contact_margin_override_m,
                "{label}: contact_margin_override_m must match upstream parser/loader"
            );
            assert_eq!(
                scene.scene.world.config().contact_margin_override_m,
                expected_margin,
                "{label}: unexpected contact_margin_override_m"
            );
            assert_eq!(
                scene.scene.world.geom_count(),
                raw_upstream.world.geom_count(),
                "{label}: geom_count"
            );
            for id in 0..scene.scene.world.geom_count() {
                let mat = scene.scene.world.geom(id).unwrap().material.unwrap();
                let up_mat = raw_upstream.world.geom(id).unwrap().material.unwrap();
                assert_eq!(mat.margin_m, up_mat.margin_m, "{label} geom[{id}] margin");
                assert_eq!(mat.solimp, up_mat.solimp, "{label} geom[{id}] solimp");
                assert_eq!(mat.solimp, expected_solimp, "{label} geom[{id}] solimp");
                assert_eq!(mat.friction, up_mat.friction, "{label} geom[{id}] friction");
                assert_eq!(
                    mat.friction, expected_friction,
                    "{label} geom[{id}] friction"
                );
                assert_eq!(
                    mat.solref, profile_solref,
                    "{label} geom[{id}] profile solref"
                );
            }
            let has_solref_note = scene
                .import_notes()
                .iter()
                .any(|n| n.kind == "profile-override" && n.item == "option.o_solref");
            assert_eq!(
                has_solref_note, solref_note,
                "{label}: option.o_solref import note"
            );
        }

        // Dormant invalid o_margin stays inert (matching pinned upstream); active refuses.
        for dormant in [
            r#"<option timestep="0.002" o_margin="-0.05"/>"#,
            r#"<option timestep="0.002" o_margin="-0.05"><flag override="disable"/></option>"#,
        ] {
            let xml = override_test_mjcf(dormant);
            let parsed = parse_mjcf_str(&xml).unwrap();
            assert!(
                LoadedRoboticsScene::from_mjcf_doc(
                    &parsed,
                    &RobotImportOptions::default(),
                    &RoboticsImportOptions::default(),
                )
                .is_ok()
            );
            let scene = RefereeScene::from_mjcf(&xml, &options).unwrap();
            assert_eq!(scene.scene.world.config().contact_margin_override_m, None);
        }
        let active_invalid = override_test_mjcf(
            r#"<option timestep="0.002" o_margin="-0.05"><flag override="enable"/></option>"#,
        );
        assert!(RefereeScene::from_mjcf(&active_invalid, &options).is_err());
    }

    #[test]
    fn an_engine_error_does_not_hide_a_missed_pair() {
        let xml = r#"<mujoco><asset>
            <hfield name="a" nrow="3" ncol="3" size="1 1 0.1 0.1" elevation="0 0 0 0 1 0 0 0 0"/>
          </asset><worldbody>
            <geom type="hfield" hfield="a"/>
            <body pos="0 0 0.3"><freejoint/>
              <inertial pos="0 0 0" mass="1" diaginertia="0.1 0.1 0.1"/>
              <geom type="hfield" hfield="a"/>
            </body>
          </worldbody></mujoco>"#;
        let mut s = RefereeScene::from_mjcf(xml, &SceneOptions::default()).unwrap();
        let missed = (0..1000).any(|_| {
            s.advance(&[], 0.002).unwrap();
            s.scene.world.narrowphase_error_count() > 0
        });
        assert!(missed);
        // The engine's error is made up here; the missed pair is real.
        let count = s.scene.world.narrowphase_error_count();
        let error = upstream("the solver gave up");
        assert_eq!(
            s.unless_missed(count, Err(error.clone())).unwrap_err(),
            error
        );
        assert_eq!(s.fault, None);
        let refusal = s.unless_missed(0, Err(error)).unwrap_err();
        assert!(matches!(
            refusal.kind,
            RefereeRefusalKind::ContactPair { .. }
        ));
        assert_eq!(s.fault, Some(refusal));
    }

    /// The same robot with its mesh in the text and in a file of its own.
    #[test]
    fn a_mesh_file_changes_neither_settings_nor_friction_nor_motion() {
        let options = SceneOptions {
            profile: ContactProfile::named("round-pgs-noslip-stiff").unwrap(),
            ..SceneOptions::default()
        };
        let robot = override_test_mjcf(
            r#"<option timestep="0.002" ls_tolerance="0.02" noslip_tolerance="1e-7" o_friction="0.4 0.4 0.005 0.0001 0.0001"><flag override="enable"/></option>"#,
        )
        .replace(
            "</body>",
            r#"<geom type="mesh" mesh="toe" pos="0.2 0 -0.05" mass="1"/></body>"#,
        );
        let with = |toe: &str| {
            let asset = format!(r#"<asset><mesh name="toe" scale="1 1 2" {toe}/></asset>"#);
            robot.replace("<worldbody>", &(asset + "<worldbody>"))
        };
        let plain =
            with(r#"vertex="0 0 0  0.1 0 0  0 0.2 0  0 0 0.3" face="0 2 1  0 1 3  0 3 2  1 2 3""#);
        let meshed = with(r#"file="toe.obj""#);
        let obj = b"v 0 0 0\nv .1 0 0\nv 0 .2 0\nv 0 0 .3\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n";
        let assets = BTreeMap::from([("toe.obj".to_owned(), obj.to_vec())]);
        let source = |xml: &str| document::Source::resolve(xml, |_| Err("none".into())).unwrap();
        let (plain, meshed) = (source(&plain), source(&meshed));
        assert!(plain.meshes.is_empty() && meshed.meshes.contains("toe.obj"));
        let draw = batch::Randomization {
            friction_scale: [0.5; 2],
            ..batch::Randomization::NOMINAL
        }
        .draw(frob_core::addr::WorldAddr::recorded(77, 0, 0))
        .unwrap();
        for (draw, friction) in [(None, 0.4), (Some(draw), 0.2)] {
            let load = |source: &document::Source| match draw {
                Some(draw) => source.load_draw(false, &assets, &options, draw).unwrap(),
                None => source.load(false, &assets, &options).unwrap(),
            };
            let (mut a, mut b) = (load(&plain), load(&meshed));
            let config = format!("{:?}", a.scene.world.config());
            assert!(config.contains("noslip_iterations: 20"), "{config}");
            assert_eq!(config, format!("{:?}", b.scene.world.config()));
            for scene in [&a, &b] {
                for id in 0..scene.scene.world.geom_count() {
                    let used = scene.scene.world.geom(id).unwrap().material.unwrap();
                    assert_eq!(used.friction[0], friction, "geom[{id}]");
                }
            }
            for _ in 0..100 {
                a.step(&[], Rational::from_raw(1, 500)).unwrap();
                b.step(&[], Rational::from_raw(1, 500)).unwrap();
            }
            assert_eq!(a.state_digest(), b.state_digest());
        }
    }

    #[test]
    fn draw_load_scales_effective_friction_once_for_dormant_absent_and_active_overrides() {
        let options = SceneOptions {
            profile: ContactProfile::named("round-pgs-noslip-stiff").unwrap(),
            ..SceneOptions::default()
        };
        let profile_solref = SolverRef::Standard {
            timeconst_s: options.profile.contact_timeconst_s,
            dampratio: 1.0,
        };
        let draw = batch::Randomization {
            friction_scale: [0.5; 2],
            ..batch::Randomization::NOMINAL
        }
        .draw(frob_core::addr::WorldAddr::recorded(77, 0, 0))
        .unwrap();
        let scaled_geom_friction = [0.7, 0.7, 0.005, 0.0001, 0.0001].map(|mu| mu * 0.5);
        let scaled_override_friction = [0.4, 0.4, 0.005, 0.0001, 0.0001].map(|mu| mu * 0.5);

        for (label, option_block, expected_margin, expected_friction) in [
            (
                "plain",
                r#"<option timestep="0.002"/>"#,
                None,
                scaled_geom_friction,
            ),
            (
                "absent-dormant",
                r#"<option timestep="0.002" o_margin="0.03" o_friction="0.4 0.4 0.005 0.0001 0.0001"/>"#,
                None,
                scaled_geom_friction,
            ),
            (
                "disabled-dormant",
                r#"<option timestep="0.002" o_margin="0.03" o_friction="0.4 0.4 0.005 0.0001 0.0001"><flag override="disable"/></option>"#,
                None,
                scaled_geom_friction,
            ),
            (
                "enabled-all-absent",
                r#"<option timestep="0.002"><flag override="enable"/></option>"#,
                None,
                scaled_geom_friction,
            ),
            (
                "enabled-margin-only",
                r#"<option timestep="0.002" o_margin="0.03"><flag override="enable"/></option>"#,
                Some(0.03),
                scaled_geom_friction,
            ),
            (
                "enabled-friction",
                r#"<option timestep="0.002" o_friction="0.4 0.4 0.005 0.0001 0.0001" o_solref="0.1 1"><flag override="enable"/></option>"#,
                None,
                scaled_override_friction,
            ),
        ] {
            let xml = override_test_mjcf(option_block);
            let scene = draw.load(&xml, true, &options).unwrap();
            assert_eq!(
                scene.scene.world.config().contact_margin_override_m,
                expected_margin,
                "{label}: contact_margin_override_m"
            );
            for id in 0..scene.scene.world.geom_count() {
                let mat = scene.scene.world.geom(id).unwrap().material.unwrap();
                assert_eq!(mat.friction, expected_friction, "{label} geom[{id}]");
                assert_eq!(mat.solref, profile_solref, "{label} geom[{id}]");
            }
        }
    }
}

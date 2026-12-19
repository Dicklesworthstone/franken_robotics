//! The browser's handle on the FrankenSim world.

use std::collections::BTreeMap;

use fs_contact::multiccd::ColliderShape;
use wasm_bindgen::prelude::*;

use crate::control::{Controller, HandTarget, step_controlled};
use crate::world::{FloorZone, Shape, World, WorldError, pose};
use crate::{box_inertia, cylinder_inertia};

fn js(e: WorldError) -> JsError {
    JsError::new(&e.0)
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn console_error(message: &str);
}

/// Release builds abort on panic, which reaches JS as a bare `unreachable` trap: print the panic first.
fn install_panic_message() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::panic::set_hook(Box::new(|info| console_error(&format!("frob_kitchen_world panicked: {info}")))));
}

/// Values per contact in [`KitchenWorld::contacts`].
pub const CONTACT_FIELDS: usize = 18;

/// Values in [`KitchenWorld::controller_state`] before the per-foot block.
pub const CONTROLLER_FIELDS: usize = 16;

/// Values in [`KitchenWorld::take_bumper`].
pub const BUMPER_FIELDS: usize = 15;

/// Values per joint in [`KitchenWorld::take_torques`], after its three-value head.
pub const TORQUE_FIELDS: usize = 7;

/// Values per zone in [`KitchenWorld::set_floor_zones`].
pub const ZONE_FIELDS: usize = 8;

/// Values per stance in [`KitchenWorld::take_stances`], after its two-value head.
pub const STANCE_FIELDS: usize = 12;

/// The kitchen's FrankenSim world.
#[wasm_bindgen]
pub struct KitchenWorld {
    world: World,
    controllers: Vec<Controller>,
}

impl KitchenWorld {
    fn controller(&mut self, robot: &str) -> Result<&mut Controller, JsError> {
        self.controllers
            .iter_mut()
            .find(|c| c.id == robot)
            .ok_or_else(|| JsError::new(&format!("{robot} has no controller")))
    }
}

#[wasm_bindgen]
impl KitchenWorld {
    /// An empty world: substep [s] and gravity (world frame, z up).
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new(substep: f64, gx: f64, gy: f64, gz: f64) -> Self {
        install_panic_message();
        Self { world: World::new(substep, [gx, gy, gz]), controllers: Vec::new() }
    }

    /// Give a robot (already added and resting on its feet) a whole-body controller: from now on its base moves
    /// only by what its feet push. Humanoids walk (DCM), quadrupeds trot.
    pub fn add_controller(&mut self, robot: &str) -> Result<(), JsError> {
        self.controllers.retain(|c| c.id != robot);
        let c = Controller::new(&mut self.world, robot).map_err(js)?;
        self.controllers.push(c);
        Ok(())
    }

    /// Keep a humanoid's feet in the twist box while it walks forward (`true`, the default for every controller), or
    /// let them twist with their whole friction (`false`): `Controller::set_twist_box`.
    pub fn set_twist_box(&mut self, robot: &str, on: bool) -> Result<(), JsError> {
        self.controller(robot)?.set_twist_box(on);
        Ok(())
    }

    /// Base twist command: forward and lateral speed [m/s] in the robot's heading frame, yaw rate [rad/s].
    pub fn set_base_command(&mut self, robot: &str, vx: f64, vy: f64, wz: f64) -> Result<(), JsError> {
        self.controller(robot)?.set_base_command(vx, vy, wz);
        Ok(())
    }

    /// A hand target (side 0 = left or the only arm): position and quaternion `[w, x, y, z]`, in the world or (when
    /// `base_frame`) in the robot's heading frame at floor level.
    #[allow(clippy::too_many_arguments)]
    pub fn set_hand_target(&mut self, robot: &str, side: usize, px: f64, py: f64, pz: f64, qw: f64, qx: f64, qy: f64,
        qz: f64, base_frame: bool) -> Result<(), JsError> {
        let p = pose([px, py, pz], [qw, qx, qy, qz]).map_err(js)?;
        let r = p.rotation().matrix().m;
        self.controller(robot)?.set_hand_target(side, Some(HandTarget { p: [px, py, pz], r, base_frame })).map_err(js)
    }

    pub fn clear_hand_target(&mut self, robot: &str, side: usize) -> Result<(), JsError> {
        self.controller(robot)?.set_hand_target(side, None).map_err(js)
    }

    /// Close or open a hand's fingers (or the jaw).
    pub fn set_gripper(&mut self, robot: &str, side: usize, closed: bool) -> Result<(), JsError> {
        self.controller(robot)?.set_gripper(side, closed);
        Ok(())
    }

    /// Command named joints (newline-separated names) to angles [rad]; `NaN` hands a joint back to the nominal posture.
    /// The robot's own torques track them (see `Controller::set_joint_posture`); leg joints are refused.
    pub fn set_joint_posture(&mut self, robot: &str, names: &str, q: Vec<f64>) -> Result<(), JsError> {
        let names: Vec<&str> = names.split('\n').filter(|n| !n.is_empty()).collect();
        self.controller(robot)?.set_joint_posture(&names, &q).map_err(js)
    }

    /// A load of `mass` [kg] carried at `(px, py, pz)` in a link's frame, which is not a body of the world (a pot the
    /// kitchen's task layer has in a robot's hands): its weight acts there. Zero removes it. Pair it with
    /// [`Self::set_payload`] so the robot's controller balances it.
    pub fn set_link_load(&mut self, id: &str, link: &str, px: f64, py: f64, pz: f64, mass: f64) -> Result<(), JsError> {
        self.world.set_link_load(id, link, [px, py, pz], mass).map_err(js)
    }

    /// A place to stand (`on`): the middle of the feet at (x, y), heading `yaw`. A quadruped steps its feet onto
    /// footholds about it and stands (see `Controller::set_stance_target`); `on = false` clears it.
    pub fn set_stance_target(&mut self, robot: &str, x: f64, y: f64, yaw: f64, on: bool) -> Result<(), JsError> {
        self.controller(robot)?.set_stance_target(on.then_some([x, y, yaw]));
        Ok(())
    }

    /// Remove a robot's controller (its servos keep their last targets).
    pub fn remove_controller(&mut self, robot: &str) {
        self.controllers.retain(|c| c.id != robot);
    }

    /// A load held in a hand [kg], for the controller's dynamics (pair it with [`Self::grasp`]).
    pub fn set_payload(&mut self, robot: &str, side: usize, mass: f64) -> Result<(), JsError> {
        self.controller(robot)?.set_payload(side, mass);
        Ok(())
    }

    /// Name of a robot's hand link (side 0 = left or the only arm), for [`Self::grasp`].
    pub fn hand_link(&mut self, robot: &str, side: usize) -> Result<String, JsError> {
        self.controller(robot)?.hand_link_name(side).ok_or_else(|| JsError::new("no such hand"))
    }

    /// Advance `dt` seconds with every controller acting each control period (4 ms).
    pub fn step_controlled(&mut self, dt: f64) -> Result<(), JsError> {
        step_controlled(&mut self.world, &mut self.controllers, dt).map_err(js)
    }

    /// The controller's last period: `[com x, y, z, com vx, vy, vz, dcm x, y, dcm ref x, y, vrp x, y, standing (1/0),
    /// steps taken, QP failures, feet n]`, then per foot `[in stance (1/0), vertical force N, planned x, y, yaw, at x, y]`
    /// (planned `NaN` when that foot has no planned foothold; `at` is where the foot is now).
    pub fn controller_state(&mut self, robot: &str) -> Result<Vec<f64>, JsError> {
        let c = self.controller(robot)?;
        let t = &c.telemetry;
        let mut out = Vec::with_capacity(CONTROLLER_FIELDS + 7 * c.feet.len());
        out.extend_from_slice(&t.com);
        out.extend_from_slice(&t.com_vel);
        out.extend_from_slice(&t.dcm);
        out.extend_from_slice(&t.dcm_ref);
        out.extend_from_slice(&t.vrp);
        out.push(if c.is_standing() { 1.0 } else { 0.0 });
        out.push(t.steps_taken as f64);
        out.push(t.qp_failures as f64);
        out.push(c.feet.len() as f64);
        let mut plans = t.plan.iter();
        for i in 0..c.feet.len() {
            let stance = t.stance.get(i).copied().unwrap_or(true);
            out.push(if stance { 1.0 } else { 0.0 });
            out.push(t.foot_fz.get(i).copied().unwrap_or(0.0));
            // `plan` holds the swinging feet's footholds only, in foot order: a planted foot takes none of them (taking
            // one, it left the swinging foot after it without its own).
            match if stance { None } else { plans.next() } {
                Some(p) => out.extend_from_slice(p),
                None => out.extend_from_slice(&[f64::NAN; 3]),
            }
            let at = t.feet_pos.get(i).copied().unwrap_or([f64::NAN; 3]);
            out.extend_from_slice(&at[..2]);
        }
        // After the feet: the docking telemetry (`Telemetry::dock_why`), then where the robot stands.
        out.extend_from_slice(&t.dock_why);
        out.extend_from_slice(&t.station);
        Ok(out)
    }

    pub fn add_floor(&mut self, height: f64, mu: f64) {
        self.world.add_floor(height, mu);
    }

    /// World-aligned bounds of a grease spill on the existing floor.
    pub fn set_floor_spill(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, mu: f64) -> Result<(), JsError> {
        self.world.set_floor_spill([x0, y0, x1, y1], mu).map_err(js)
    }

    /// Accepted rack and door motion as flat rows of 15 values (see `World::set_moving_boxes`).
    pub fn set_moving_boxes(&mut self, rows: Vec<f64>, duration: f64, mu: f64) -> Result<(), JsError> {
        self.world.set_moving_boxes(&rows, duration, mu).map_err(js)
    }

    /// A fixed box; pose as position and quaternion `[w, x, y, z]`.
    #[allow(clippy::too_many_arguments)]
    pub fn add_static_box(&mut self, hx: f64, hy: f64, hz: f64, px: f64, py: f64, pz: f64, qw: f64, qx: f64, qy: f64,
        qz: f64, mu: f64) -> Result<usize, JsError> {
        self.world.add_static_box([hx, hy, hz], [px, py, pz], [qw, qx, qy, qz], mu).map_err(js)
    }

    /// Fixed axis-aligned boxes, flat `[min x, y, z, max x, y, z, …]`, each with the number of the fixture it belongs to
    /// (a link's contacts with one fixture are culled together). Returns how many were added.
    pub fn add_static_boxes(&mut self, boxes: Vec<f64>, groups: Vec<u32>, mu: f64) -> Result<usize, JsError> {
        if boxes.len() % 6 != 0 {
            return Err(JsError::new(&format!("{} box values: not whole sextets", boxes.len())));
        }
        let b: Vec<[f64; 6]> = boxes.chunks_exact(6).map(|c| [c[0], c[1], c[2], c[3], c[4], c[5]]).collect();
        self.world.add_static_boxes(&b, &groups, mu).map_err(js)
    }

    /// A fixed convex hull of world points, flat `[x, y, z, …]`.
    pub fn add_static_hull(&mut self, points: Vec<f64>, mu: f64) -> Result<usize, JsError> {
        let pts: Vec<[f64; 3]> = points.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect();
        self.world.add_static_hull(&pts, mu).map_err(js)
    }

    /// A robot from URDF. Its `<mesh filename=…>` collisions are convex hulls: `hull_names` (newline-separated),
    /// `hull_counts` points each, `hull_points` flat in their link frames.
    #[allow(clippy::too_many_arguments)]
    pub fn add_robot_urdf(&mut self, id: &str, xml: &str, hull_names: &str, hull_counts: Vec<u32>, hull_points: Vec<f64>,
        px: f64, py: f64, pz: f64, qw: f64, qx: f64, qy: f64, qz: f64, mu: f64) -> Result<usize, JsError> {
        let mut hulls = BTreeMap::new();
        let mut at = 0usize;
        for (name, &n) in hull_names.split('\n').filter(|s| !s.is_empty()).zip(&hull_counts) {
            let n = n as usize;
            let pts = hull_points
                .get(3 * at..3 * (at + n))
                .ok_or_else(|| JsError::new("hull points shorter than their counts"))?
                .chunks_exact(3)
                .map(|p| [p[0], p[1], p[2]])
                .collect();
            hulls.insert(name.to_owned(), pts);
            at += n;
        }
        self.world.add_robot_urdf(id, xml, &hulls, [px, py, pz], [qw, qx, qy, qz], mu).map_err(js)
    }

    /// A free solid box prop of `mass` and half extents.
    #[allow(clippy::too_many_arguments)]
    pub fn add_prop_box(&mut self, id: &str, mass: f64, hx: f64, hy: f64, hz: f64, px: f64, py: f64, pz: f64, qw: f64,
        qx: f64, qy: f64, qz: f64, mu: f64) -> Result<usize, JsError> {
        let h = [hx, hy, hz];
        self.world
            .add_prop(id, mass, [0.0; 3], box_inertia(mass, h), Shape::Prim(ColliderShape::Box { half_extents: h }),
                [px, py, pz], [qw, qx, qy, qz], mu)
            .map_err(js)
    }

    /// A free solid cylinder prop (axis z) of `mass`.
    #[allow(clippy::too_many_arguments)]
    pub fn add_prop_cylinder(&mut self, id: &str, mass: f64, radius: f64, half_length: f64, px: f64, py: f64, pz: f64,
        qw: f64, qx: f64, qy: f64, qz: f64, mu: f64) -> Result<usize, JsError> {
        self.world
            .add_prop(id, mass, [0.0; 3], cylinder_inertia(mass, radius, half_length),
                Shape::Prim(ColliderShape::Cylinder { radius, half_length }), [px, py, pz], [qw, qx, qy, qz], mu)
            .map_err(js)
    }

    /// A free convex-hull prop of `mass`: `points` flat `[x, y, z, …]` in its body frame, centre of mass at the
    /// frame origin, inertia that of its bounding box (an estimate).
    #[allow(clippy::too_many_arguments)]
    pub fn add_prop_hull(&mut self, id: &str, mass: f64, points: Vec<f64>, px: f64, py: f64, pz: f64, qw: f64, qx: f64,
        qy: f64, qz: f64, mu: f64) -> Result<usize, JsError> {
        let pts: Vec<[f64; 3]> = points.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect();
        let mut half = [0.0f64; 3];
        for p in &pts {
            for k in 0..3 {
                half[k] = half[k].max(p[k].abs());
            }
        }
        let shape = self.world.hull_shape(&pts).map_err(js)?;
        self.world
            .add_prop(id, mass, [0.0; 3], box_inertia(mass, half), shape, [px, py, pz], [qw, qx, qy, qz], mu)
            .map_err(js)
    }

    /// A hinged door: hinge pose, leaf half extents and offset in the hinge frame, mass, limits [rad], closer
    /// stiffness and damping, closed angle.
    #[allow(clippy::too_many_arguments)]
    pub fn add_door(&mut self, id: &str, hinge: Vec<f64>, half: Vec<f64>, offset: Vec<f64>, mass: f64, lower: f64,
        upper: f64, stiffness: f64, damping: f64, closed: f64, mu: f64) -> Result<usize, JsError> {
        if hinge.len() != 7 || half.len() != 3 || offset.len() != 3 {
            return Err(JsError::new("door hinge is 7 values, half and offset 3"));
        }
        self.world
            .add_door(id, [hinge[0], hinge[1], hinge[2]], [hinge[3], hinge[4], hinge[5], hinge[6]],
                [half[0], half[1], half[2]], [offset[0], offset[1], offset[2]], mass, [lower, upper],
                [stiffness, damping, closed], mu)
            .map_err(js)
    }

    /// Servo targets and gains, in the body's local qpos and dof order.
    pub fn set_joint_targets(&mut self, id: &str, q_des: Vec<f64>, kp: Vec<f64>, kd: Vec<f64>) -> Result<(), JsError> {
        self.world.set_joint_targets(id, &q_des, &kp, &kd).map_err(js)
    }

    /// Feedforward generalized forces, local dof order.
    pub fn set_feedforward(&mut self, id: &str, tau: Vec<f64>) -> Result<(), JsError> {
        self.world.set_feedforward(id, &tau).map_err(js)
    }

    pub fn grasp(&mut self, robot: &str, link: &str, prop: &str, on: bool) -> Result<(), JsError> {
        self.world.grasp(robot, link, prop, on).map_err(js)
    }

    /// Lift or lower a body so its lowest collider rests `clearance` above `z`.
    pub fn place_on(&mut self, id: &str, z: f64, clearance: f64) -> Result<(), JsError> {
        self.world.place_on(id, z, clearance).map_err(js)
    }

    pub fn step(&mut self, dt: f64) -> Result<(), JsError> {
        self.world.step(dt).map_err(js)
    }

    #[must_use]
    pub fn time(&self) -> f64 {
        self.world.time()
    }

    /// `[x, y, z, qw, qx, qy, qz]` per link, world order.
    pub fn link_poses(&mut self) -> Result<Vec<f64>, JsError> {
        self.world.link_poses().map_err(js)
    }

    pub fn link_names(&mut self) -> Result<Vec<String>, JsError> {
        self.world.link_names().map_err(js)
    }

    /// `[start, end)` of a body's links in world order.
    pub fn link_range(&mut self, id: &str) -> Result<Vec<u32>, JsError> {
        let r = self.world.owner_links(id).map_err(js)?;
        Ok(vec![r.start as u32, r.end as u32])
    }

    /// A body's local configuration (root free joint first: position, quaternion `[w, x, y, z]`).
    pub fn body_q(&mut self, id: &str) -> Result<Vec<f64>, JsError> {
        Ok(self.world.owner_state(id).map_err(js)?.0)
    }

    pub fn body_v(&mut self, id: &str) -> Result<Vec<f64>, JsError> {
        Ok(self.world.owner_state(id).map_err(js)?.1)
    }

    /// The effective mass [kg] a contact at world point `(px, py, pz)` of a body's link meets along `(ux, uy, uz)`:
    /// 1 / (J M⁻¹ Jᵀ) at the present state ([`World::point_effective_mass`]). Read-only.
    #[allow(clippy::too_many_arguments)]
    pub fn point_effective_mass(&mut self, id: &str, link: &str, px: f64, py: f64, pz: f64, ux: f64, uy: f64,
        uz: f64) -> Result<f64, JsError> {
        self.world.point_effective_mass(id, link, [px, py, pz], [ux, uy, uz]).map_err(js)
    }

    /// The joint behind each configuration coordinate after the root, in [`Self::body_q`] order.
    pub fn body_q_names(&mut self, id: &str) -> Result<Vec<String>, JsError> {
        self.world.owner_q_names(id).map_err(js)
    }

    /// Joint name per link of a body (empty for its root; fixed joints keep their names).
    pub fn joint_names(&self, id: &str) -> Result<Vec<String>, JsError> {
        Ok(self.world.joint_names(id).map_err(js)?.into_iter().map(Option::unwrap_or_default).collect())
    }

    /// Last step's contacts, [`CONTACT_FIELDS`] each: link a, link b (`-1` static), point, normal (a→b), distance,
    /// normal and two friction forces, tangent 1, tangent 2.
    #[must_use]
    pub fn contacts(&self) -> Vec<f64> {
        let mut out = Vec::with_capacity(self.world.contacts().len() * CONTACT_FIELDS);
        for c in self.world.contacts() {
            out.extend_from_slice(&[c.link_a as f64, c.link_b as f64]);
            out.extend_from_slice(&c.point);
            out.extend_from_slice(&c.normal);
            out.push(c.distance);
            out.extend_from_slice(&c.force);
            out.extend_from_slice(&c.tangent1);
            out.extend_from_slice(&c.tangent2);
        }
        out
    }

    /// Substeps redone as two halves because the contact solve did not converge at its tolerance, so far.
    #[must_use]
    pub fn split_substeps(&self) -> usize {
        self.world.split_substeps()
    }

    /// Sample points of a body's colliders (box corners, cylinder rims, hull vertices) in their links' frames, flat
    /// `[link index within the body, x, y, z]`, for checking the colliders against the shapes they were made from.
    pub fn geom_samples(&self, id: &str) -> Result<Vec<f64>, JsError> {
        let samples = self.world.owner_geom_samples(id).map_err(js)?;
        Ok(samples.into_iter().flat_map(|(l, p)| [l as f64, p[0], p[1], p[2]]).collect())
    }

    /// Set a body's local configuration (as [`Self::body_q`] gives it), e.g. a robot's joints to a posture before its
    /// controller is added (which takes the present posture as its nominal one).
    pub fn set_body_q(&mut self, id: &str, q: Vec<f64>) -> Result<(), JsError> {
        self.world.set_owner_configuration(id, &q).map_err(js)
    }

    /// Links of a body (newline-separated names) that never collide with one another, e.g. a hand's palm and fingers;
    /// each still collides with everything else. Returns the pairs added.
    pub fn exclude_self_contacts(&mut self, id: &str, names: &str) -> Result<usize, JsError> {
        let names: Vec<&str> = names.split('\n').filter(|s| !s.is_empty()).collect();
        self.world.exclude_self_contacts(id, &names).map_err(js)
    }

    /// Contacts dropped so far as more than eight between two things, or past the solver's row budget.
    #[must_use]
    pub fn contacts_culled(&self) -> usize {
        self.world.contacts_culled()
    }

    /// Contacts in the last substep.
    #[must_use]
    pub fn contact_count(&self) -> usize {
        self.world.contacts().len()
    }

    /// Narrowphase queries FrankenSim refused so far (those pairs had no contact that substep).
    #[must_use]
    pub fn narrowphase_error_count(&self) -> usize {
        self.world.narrowphase_errors().0
    }

    /// The last refused narrowphase query, empty when none.
    #[must_use]
    pub fn last_narrowphase_error(&self) -> String {
        self.world.narrowphase_errors().1.unwrap_or_default().to_owned()
    }

    /// A body's bumper over every substep since it was last taken, and a fresh one started (`world::Bumper`), as
    /// [`BUMPER_FIELDS`] values: the strongest total force between it and any one other body [N] (the floor and what it
    /// stands on excluded), its link and the other side (world link indices, `-1` for none or the static world), that
    /// pair's point x, y, z, the substep it was read in [s], the strongest such force in the last substep [N], the
    /// contact impulse Σ F·h [N·s], the strongest force between two of its own links [N] and those links, then the time
    /// [s] and substeps covered and the shortest substep [s].
    pub fn take_bumper(&mut self, id: &str) -> Result<Vec<f64>, JsError> {
        let b = self.world.take_bumper(id).map_err(js)?;
        let out = vec![
            b.peak_n, b.link as f64, b.other as f64, b.point[0], b.point[1], b.point[2], b.substep_s, b.last_n,
            b.impulse_ns, b.self_peak_n, b.self_link as f64, b.self_other as f64, b.span_s, b.substeps as f64,
            b.min_substep_s,
        ];
        debug_assert_eq!(out.len(), BUMPER_FIELDS);
        Ok(out)
    }

    /// Replace the floor's friction zones (`world::FloorZone`), [`ZONE_FIELDS`] values each: the rectangle's x0, y0, x1,
    /// y1 [m], its friction, how far outside it its edge begins and how wide the edge is [m], and 1 for a smoothstep
    /// edge (0 for a straight one). Empty removes them. The spill of [`Self::set_floor_spill`] is kept.
    pub fn set_floor_zones(&mut self, rows: &[f64]) -> Result<(), JsError> {
        if rows.len() % ZONE_FIELDS != 0 {
            return Err(JsError::new(&format!("{} floor zone values, not whole rows of {ZONE_FIELDS}", rows.len())));
        }
        let zones: Vec<FloorZone> = rows
            .chunks_exact(ZONE_FIELDS)
            .map(|z| FloorZone { bounds: [z[0], z[1], z[2], z[3]], mu: z[4], outer: z[5], width: z[6], smooth: z[7] != 0.0 })
            .collect();
        self.world.set_floor_zones(&zones).map_err(js)
    }

    /// Read back, from the next substep on, what the feet's contacts with the floor do (`world::FootFloor`); `false`
    /// stops it. It only reads.
    pub fn set_slip_readback(&mut self, on: bool) {
        self.world.set_slip_readback(on);
    }

    /// A controlled robot's stances: `[largest slip of any stance so far m, rows]`, then [`STANCE_FIELDS`] values for
    /// each stance that ended since this was last called, and for each foot's present one: foot, 1 if it has ended,
    /// first and last time planted [s], where its sole's centre was first planted (x, y) and the farthest the centre got
    /// from there [m], the largest friction utilisation |f_t|/(μ·f_n), the lowest friction met (NaN when its contacts
    /// were never read), the path its contact points slid [m], the time they did [s], and the time it was loaded [s].
    /// Without the readback only the head is there.
    pub fn take_stances(&mut self, robot: &str) -> Result<Vec<f64>, JsError> {
        let t = &mut self.controller(robot)?.telemetry;
        let ended = std::mem::take(&mut t.stances);
        let rows = ended.iter().map(|s| (s, 1.0)).chain(t.stance_now.iter().flatten().map(|s| (s, 0.0)));
        let mut out = vec![t.max_slip, 0.0];
        for (s, over) in rows {
            let mu = if s.floor.mu_min.is_finite() { s.floor.mu_min } else { f64::NAN };
            out.extend_from_slice(&[s.foot as f64, over, s.from, s.to, s.at[0], s.at[1], s.slip_m, s.floor.peak_use, mu,
                s.floor.slide_m, s.floor.slide_s, s.floor.loaded_s]);
        }
        out[1] = ((out.len() - 2) / STANCE_FIELDS) as f64;
        Ok(out)
    }

    /// Install before creating the controller. Temperatures are in motor_names order, or empty for ambient.
    pub fn install_drivetrains(
        &mut self,
        id: &str,
        archetype: &str,
        winding_c: &[f64],
    ) -> Result<(), JsError> {
        if self.controllers.iter().any(|c| c.id == id) {
            return Err(JsError::new("Install drives before the controller"));
        }
        self.world
            .install_drivetrains(id, archetype, winding_c)
            .map_err(js)
    }

    pub fn motor_names(&self, id: &str) -> Result<Vec<String>, JsError> {
        Ok(self
            .world
            .motor_duty(id)
            .map_err(js)?
            .iter()
            .map(|m| m.name.clone())
            .collect())
    }

    /// Per motor, including placement: elapsed s, current and peak °C, seconds derated,
    /// voltage/current limited and mechanically clipped. Reading leaves all counters intact.
    pub fn motor_duty(&self, id: &str) -> Result<Vec<f64>, JsError> {
        Ok(self
            .world
            .motor_duty(id)
            .map_err(js)?
            .iter()
            .flat_map(|m| {
                [
                    m.time_s,
                    m.winding_c,
                    m.peak_c,
                    m.derated_s,
                    m.voltage_limited_s,
                    m.clipped_s,
                ]
            })
            .collect())
    }

    /// Read back, from the next substep on, the torque every robot joint delivers (`world::TorqueReadback`); `false`
    /// stops it. It only reads.
    pub fn set_torque_readback(&mut self, on: bool) {
        self.world.set_torque_readback(on);
    }

    /// A robot's joint torques since they were last taken, and a fresh readback started: `[joints n, time s, substeps]`,
    /// then per joint (in [`Self::body_q_names`] order) [`TORQUE_FIELDS`] values: rated effort [N·m], the last
    /// substep's torque [N·m], the largest |torque| [N·m] and its ratio to the effort, time above the effort [s],
    /// mechanical energy [J] and the largest mechanical power [W]. Empty while the readback is off.
    pub fn take_torques(&mut self, id: &str) -> Result<Vec<f64>, JsError> {
        let Some(rb) = self.world.take_torques(id).map_err(js)? else { return Ok(Vec::new()) };
        let mut out = Vec::with_capacity(3 + TORQUE_FIELDS * rb.dof.len());
        out.extend_from_slice(&[rb.dof.len() as f64, rb.span_s, rb.substeps as f64]);
        for k in 0..rb.dof.len() {
            out.extend_from_slice(&[rb.effort[k], rb.tau[k], rb.peak_tau[k], rb.peak_ratio[k], rb.over_s[k], rb.energy_j[k],
                rb.peak_power_w[k]]);
        }
        Ok(out)
    }

    /// Total contact force [N] per link, flat `[fx, fy, fz, …]`.
    pub fn link_contact_forces(&mut self) -> Result<Vec<f64>, JsError> {
        Ok(self.world.link_contact_forces().map_err(js)?.into_iter().flatten().collect())
    }
}

#[cfg(test)]
#[test]
fn motor_readback_preserves_pair_order_and_heat() {
    // Bypass the JS console panic hook when exercising these exports on native.
    let mut w = KitchenWorld {
        world: World::new(0.004, [0.0; 3]),
        controllers: Vec::new(),
    };
    w.world
        .add_robot_urdf(
            "g",
            include_str!("../tests/fixtures/g1-boxes.urdf"),
            &BTreeMap::new(),
            [0.0; 3],
            [1.0, 0.0, 0.0, 0.0],
            0.9,
        )
        .unwrap();
    let temperatures: Vec<_> = (0..12).map(|i| 30.0 + f64::from(i)).collect();
    w.install_drivetrains("g", "g1", &temperatures).unwrap();
    let names = w.motor_names("g").unwrap();
    assert_eq!(names.len(), 12);
    assert_eq!(names[8], "left_ankle_pitch_joint+left_ankle_roll_joint/A");
    assert_eq!(names[9], "left_ankle_pitch_joint+left_ankle_roll_joint/B");
    let values = w.motor_duty("g").unwrap();
    assert_eq!(values.len(), 72);
    for (row, temp) in values.chunks_exact(6).zip(temperatures) {
        assert_eq!(row, [0.0, temp, temp, 0.0, 0.0, 0.0]);
    }
    w.step(0.004).unwrap();
    let after = w.motor_duty("g").unwrap();
    assert_eq!(after, w.motor_duty("g").unwrap());
    assert!(
        after
            .chunks_exact(6)
            .all(|row| row[0] == 0.004 && row[2] >= row[1])
    );
}

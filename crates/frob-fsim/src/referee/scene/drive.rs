//! What a controller needs to know of a scene: how each control input acts on its joint, and a start close to a given
//! state (RC2-14).
use super::{
    JointKind, RefereeRefusal, RefereeRefusalKind, RefereeScene, RefereeState, finite, upstream,
};
use crate::model::Point;
use fs_io::mjcf::{MjcfActuator, MjcfActuatorKind, MjcfActuatorTarget};

/// How a control input reaches its joint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InputKind {
    /// The input is a speed; the effort is `gain` times the error in speed.
    Speed { gain: f64 },
    /// The input is a position; the effort is `stiffness` times the error less `damping` times the speed.
    Position { stiffness: f64, damping: f64 },
    /// The effort is `gear` times the input.
    Effort { gear: f64 },
}

/// One control input, in the order of [`super::SceneFacts::controls`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SceneInput {
    /// Index into [`super::SceneFacts::link_names`] of the link that its joint moves.
    pub link: u32,
    pub kind: InputKind,
}

fn kind(a: &MjcfActuator) -> Result<InputKind, &'static str> {
    if a.dyn_type.as_deref().is_some_and(|d| d != "none")
        || a.timeconst.is_some_and(|t| t > 0.)
        || a.delay_s.is_some_and(|t| t > 0.)
    {
        return Err("has a state of its own");
    }
    let gear = a.gear[0];
    let unit = |kind| {
        if gear == 1. {
            Ok(kind)
        } else {
            Err("is a servo behind a gear")
        }
    };
    match a.kind {
        MjcfActuatorKind::Motor => Ok(InputKind::Effort { gear }),
        MjcfActuatorKind::Velocity => unit(InputKind::Speed {
            gain: a.kv.unwrap_or(1.),
        }),
        MjcfActuatorKind::Position if a.dampratio.is_none() => unit(InputKind::Position {
            stiffness: a.kp.unwrap_or(1.),
            damping: a.kv.unwrap_or(0.),
        }),
        MjcfActuatorKind::General if a.gain_type.as_deref().is_none_or(|g| g == "fixed") => {
            let gain = a.gain_prm.first().copied().unwrap_or(1.);
            let at = |i: usize| a.bias_prm.get(i).copied().unwrap_or(0.);
            match a.bias_type.as_deref() {
                None | Some("none") => Ok(InputKind::Effort { gear: gain * gear }),
                Some("affine") if at(0) == 0. && at(1) == 0. && at(2) == -gain => {
                    unit(InputKind::Speed { gain })
                }
                Some("affine") if at(0) == 0. && at(1) == -gain => unit(InputKind::Position {
                    stiffness: gain,
                    damping: -at(2),
                }),
                _ => Err("has a bias that is neither a position nor a speed servo"),
            }
        }
        _ => Err("is of a kind that no controller here can use"),
    }
}

impl RefereeScene {
    /// How each control input acts.
    ///
    /// # Errors
    /// Names the first input that is not a torque, a position servo or a speed servo on one hinge or slide joint.
    pub fn inputs(&self) -> Result<Vec<SceneInput>, String> {
        if let Some(motors) = &self.motors {
            return Ok(motors.inputs().to_vec());
        }
        let mut out = Vec::with_capacity(self.facts.controls.len());
        for (a, name) in self.scene.actuator_specs.iter().zip(&self.facts.controls) {
            let (MjcfActuatorTarget::Joint(joint) | MjcfActuatorTarget::JointInParent(joint)) =
                &a.target
            else {
                return Err(format!("the input `{name}` does not drive one joint"));
            };
            let (link, ..) = self.scalar_joint(joint).map_err(|e| e.reason)?;
            let kind = kind(a).map_err(|why| format!("the input `{name}` {why}"))?;
            out.push(SceneInput {
                link: link as u32,
                kind,
            });
        }
        for (s, joint) in self.servos.iter().zip(&self.facts.controls[out.len()..]) {
            let (link, ..) = self.scalar_joint(joint).map_err(|e| e.reason)?;
            out.push(SceneInput {
                link: link as u32,
                kind: InputKind::Position {
                    stiffness: s.kp,
                    damping: s.kd,
                },
            });
        }
        Ok(out)
    }

    /// Position and speed of the joint of each input, as [`Self::inputs`] lists them.
    #[must_use]
    pub fn input_readings(&self, inputs: &[SceneInput]) -> Vec<(f64, f64)> {
        let world = &self.scene.world;
        inputs
            .iter()
            .map(|i| {
                let link = i.link as usize;
                match (world.model().qpos_adr(link), world.model().dof_adr(link)) {
                    (Some(q), Some(v)) => (world.qpos()[q], world.qvel()[v]),
                    _ => (f64::NAN, f64::NAN), // `inputs` lists only joints with coordinates
                }
            })
            .collect()
    }

    /// Turns gravity so that a level floor acts like one that rises by `angle` along `uphill`, a unit vector in it. It stays
    /// so through every new start; an angle of 0 brings back the gravity of the file, which [`Self::facts`] always states.
    ///
    /// # Errors
    /// Refuses numbers that are not finite.
    pub fn slope(&mut self, uphill: Point, angle: f64) -> Result<(), RefereeRefusal> {
        finite("slope", &[uphill[0], uphill[1], uphill[2], angle])?;
        let down = self.facts.gravity_m_s2;
        let g = down.iter().map(|x| x * x).sum::<f64>().sqrt();
        let (s, c) = angle.sin_cos();
        let turned = std::array::from_fn(|i| c * down[i] - s * g * uphill[i]);
        self.scene.world.set_gravity(turned).map_err(upstream)
    }

    /// Start at time 0 from `state`, with the base link shifted by `base` and turned by `turn` (a rotation vector about
    /// its origin), the joints of `inputs` moved by `joints`, and all of this moving on with the given rates. World axes.
    ///
    /// # Errors
    /// Refuses a robot whose first link is not free, and whatever [`Self::start_from`] refuses.
    pub fn start_near(
        &mut self,
        state: &RefereeState,
        inputs: &[SceneInput],
        offset: (Point, Point, &[f64]),
        rate: (Point, Point, &[f64]),
    ) -> Result<(), RefereeRefusal> {
        let model = self.scene.world.model();
        let free = model.links().first().map(|l| l.joint().kind());
        let (Some(JointKind::Free), Some(q0), Some(v0)) =
            (free, model.qpos_adr(0), model.dof_adr(0))
        else {
            return Err(RefereeRefusal::new(
                RefereeRefusalKind::InvalidParameter {
                    field: "start_near",
                },
                "the first link of the robot does not move freely",
            ));
        };
        for (field, (base, turn, joints)) in [("offset", offset), ("rate", rate)] {
            finite(field, &base)?;
            finite(field, &turn)?;
            finite(field, joints)?;
        }
        // Place, turn and speed of a free joint count from the pose in which the file leaves its link, in the axes of that
        // pose.
        let zero = *model.links()[0]
            .parent_from_child_zero()
            .rotation()
            .as_quat();
        let from_world = |v: Point| turned([zero.w, -zero.x, -zero.y, -zero.z], v);
        let (base, turn) = (from_world(offset.0), from_world(offset.1));
        let (speed, spin) = (from_world(rate.0), from_world(rate.1));
        let mut next = state.clone();
        for i in 0..3 {
            next.q[q0 + i] += base[i];
            next.v[v0 + i] += speed[i];
        }
        // The turn is about axes that stay, so it goes in front of the present one. The spin counts in the body's own axes.
        let old: [f64; 4] = std::array::from_fn(|i| state.q[q0 + 3 + i]);
        let q = times(rotation(turn), old);
        let size = q.iter().map(|x| x * x).sum::<f64>().sqrt();
        for i in 0..4 {
            next.q[q0 + 3 + i] = q[i] / size;
        }
        let own = turned([q[0], -q[1], -q[2], -q[3]].map(|x| x / size), spin);
        for (i, x) in own.into_iter().enumerate() {
            next.v[v0 + 3 + i] += x;
        }
        for (k, input) in inputs.iter().enumerate() {
            let link = input.link as usize;
            if let (Some(q), Some(v)) = (model.qpos_adr(link), model.dof_adr(link)) {
                next.q[q] += offset.2.get(k).unwrap_or(&0.);
                next.v[v] += rate.2.get(k).unwrap_or(&0.);
            }
        }
        self.start_from(&next).map_err(|e| {
            if e.reason.is_empty() {
                upstream("start_near")
            } else {
                e
            }
        })
    }
}

fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Unit quaternion of a rotation vector.
fn rotation(v: Point) -> [f64; 4] {
    let angle = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    let half = if angle < 1e-9 {
        0.5
    } else {
        (angle / 2.).sin() / angle
    };
    [(angle / 2.).cos(), half * v[0], half * v[1], half * v[2]]
}

fn times(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let (u, v) = ([a[1], a[2], a[3]], [b[1], b[2], b[3]]);
    let c = cross(u, v);
    [
        a[0] * b[0] - (u[0] * v[0] + u[1] * v[1] + u[2] * v[2]),
        a[0] * v[0] + b[0] * u[0] + c[0],
        a[0] * v[1] + b[0] * u[1] + c[1],
        a[0] * v[2] + b[0] * u[2] + c[2],
    ]
}

fn turned(q: [f64; 4], v: Point) -> Point {
    let axis = [q[1], q[2], q[3]];
    let once = cross(axis, v).map(|x| 2. * x);
    let twice = cross(axis, once);
    std::array::from_fn(|i| v[i] + q[0] * once[i] + twice[i])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::referee::scene::SceneOptions;

    #[test]
    fn a_start_is_moved_about_world_axes_however_the_file_turns_the_robot() {
        let (base, turn) = ([0.1, -0.2, 0.3], [0.2, 0.1, -0.3]);
        let (speed, spin) = ([1., 2., 3.], [0.4, -0.5, 0.6]);
        // As it is, a quarter turn to the left, and a third of a turn about a diagonal.
        for quat in ["1 0 0 0", "1 0 0 1", "1 1 -1 1"] {
            let xml = format!(
                r#"<mujoco><worldbody><body name="box" pos="0.3 0.2 1" quat="{quat}"><freejoint/>
                <geom type="box" size="0.1 0.2 0.3" mass="2"/></body></worldbody></mujoco>"#
            );
            let mut scene = RefereeScene::from_mjcf(&xml, &SceneOptions::default()).unwrap();
            let before = scene.link_motion("box").unwrap();
            let state = scene.state();
            scene
                .start_near(&state, &[], (base, turn, &[]), (speed, spin, &[]))
                .unwrap();
            let after = scene.link_motion("box").unwrap();
            let same = |what: &str, a: Point, b: Point| {
                let off = a.iter().zip(b).map(|(a, b)| (a - b).abs());
                assert!(
                    off.fold(0., f64::max) < 1e-12,
                    "{what} of {quat}: {a:?} and not {b:?}"
                );
            };
            let place = std::array::from_fn(|i| before.position_m[i] + base[i]);
            same("place", after.position_m, place);
            let pose = times(rotation(turn), before.quat_wxyz);
            for axis in [[1., 0., 0.], [0., 1., 0.]] {
                same("turn", turned(after.quat_wxyz, axis), turned(pose, axis));
            }
            same("speed", after.linear_m_s, speed);
            same("spin", after.angular_rad_s, spin);
        }
    }
}

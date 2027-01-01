//! Optional kitchen drive mounts. Motor choices are the duty study's assumed classes.
//! The G1 ankle uses the two 5020s and the differential from fs-control.
use super::{Compiled, Link, R, World, WorldError, err};
use fs_control::drivetrain::{
    DifferentialDrivetrainCommand, DifferentialDrivetrainPair, DifferentialDrivetrainState,
    DrivetrainCommand, DrivetrainSpec, DrivetrainState, DrivetrainStepReceipt,
};

/// A physical motor's winding and limit history over accepted substeps since installation.
/// For an ankle both joint names are followed by /A or /B, in the pair's actuator order.
#[derive(Clone, Debug, PartialEq)]
pub struct MotorDuty {
    pub name: String,
    pub time_s: f64,
    pub winding_c: f64,
    pub peak_c: f64,
    pub derated_s: f64,
    pub voltage_limited_s: f64,
    pub clipped_s: f64,
}

struct Motor {
    owner: usize,
    link: usize,
    duty: MotorDuty,
    state: Option<DrivetrainState>,
}

#[derive(Clone, Copy)]
struct Sample {
    dof: usize,
    q: f64,
    v: f64,
    demand: f64,
    speed: f64,
}

impl Motor {
    // Owner-local links survive forest recompilation. Resolve both indices independently:
    // floating roots and fixed links mean a joint ordinal is neither one.
    fn sample(&self, c: &Compiled, disp: &[f64], h: f64, actual: bool) -> Sample {
        let link = c.owner_link0[self.owner] + self.link;
        let i = c.model.qpos_adr(link).expect("scalar q");
        let dof = c.model.dof_adr(link).expect("scalar v");
        let (q, v) = (c.q[i], c.v[dof]);
        Sample {
            dof,
            q,
            v,
            demand: c.tau[dof] - c.kp[dof] * disp[dof] - c.kd[dof] * v,
            speed: if actual { (c.qn[i] - q) / h } else { v },
        }
    }

    fn start(&self, mut state: DrivetrainState) -> DrivetrainState {
        state.winding_temp_k = self.duty.winding_c + 273.15;
        state
    }

    fn accept(&mut self, state: DrivetrainState, receipt: DrivetrainStepReceipt, h: f64) {
        self.state = Some(state);
        let duty = &mut self.duty;
        duty.time_s += h;
        duty.winding_c = state.winding_temp_k - 273.15;
        duty.peak_c = duty.peak_c.max(duty.winding_c);
        if receipt.thermal_derating_factor < 1.0 {
            duty.derated_s += h;
        }
        if receipt.voltage_limited {
            duty.voltage_limited_s += h;
        }
        if receipt.ratcheting_or_overload_clipped {
            duty.clipped_s += h;
        }
    }
}

/// RoboticsWorld's implicit Schur complement. A moving motor contributes its reflected
/// inertia in the rigid limit. At unchanged speed the tangent adds zero torque.
fn fold(spec: &DrivetrainSpec, q: f64, r: &DrivetrainStepReceipt, h: f64) -> f64 {
    let k = r.output_tangent_stiffness;
    let d = r.output_tangent_damping;
    let inertia = spec.reflected_inertia_at(q).unwrap_or(0.0);
    let s = h * d + h * h * k;
    let alpha = if r.is_sticking || inertia <= 0.0 || s <= 0.0 {
        1.0
    } else {
        inertia / (inertia + s)
    };
    alpha * d + h * (alpha * k)
}

#[derive(Default)]
pub(super) struct Bank {
    motors: Vec<Motor>,
    singles: Vec<(usize, DrivetrainSpec)>,
    // The two adjacent slots are pitch and roll for the solve, A and B for motor state.
    ankles: Vec<(usize, DifferentialDrivetrainPair)>,
    pending: Vec<(usize, DrivetrainState, DrivetrainStepReceipt)>,
    pub(super) tau: Vec<f64>,
    pub(super) kp: Vec<f64>,
    pub(super) kd: Vec<f64>,
}

impl Bank {
    pub(super) fn is_empty(&self) -> bool {
        self.motors.is_empty()
    }

    pub(super) fn has_owner(&self, owner: usize) -> bool {
        self.motors.iter().any(|m| m.owner == owner)
    }

    pub(super) fn predict(&mut self, c: &Compiled, disp: &[f64], h: f64) -> R<()> {
        self.tau.clone_from(&c.tau);
        self.kp.clone_from(&c.kp);
        self.kd.clone_from(&c.kd);
        self.evaluate(c, disp, h, false)
    }

    pub(super) fn reconcile(&mut self, c: &Compiled, disp: &[f64], h: f64) -> R<()> {
        self.pending.clear();
        self.evaluate(c, disp, h, true)?;
        // The entire forest must succeed before any motor advances.
        for (i, next, receipt) in self.pending.drain(..) {
            self.motors[i].accept(next, receipt, h);
        }
        Ok(())
    }

    fn evaluate(&mut self, c: &Compiled, disp: &[f64], h: f64, actual: bool) -> R<()> {
        let mut replace_servo = |s: Sample, torque: f64, damping: f64| {
            self.tau[s.dof] = torque + damping * s.v;
            self.kp[s.dof] = 0.0;
            self.kd[s.dof] = damping;
        };
        for &(i, ref spec) in &self.singles {
            let m = &self.motors[i];
            let s = m.sample(c, disp, h, actual);
            let state = match m.state {
                Some(state) => state,
                None => m.start(spec.initial_state(s.q, s.v).map_err(err(&m.duty.name))?),
            };
            let cmd = DrivetrainCommand::JointTorque(s.demand);
            let (next, r) = spec
                .step(&state, cmd, s.q, s.speed, h)
                .map_err(err(&m.duty.name))?;
            if actual {
                self.pending.push((i, next, r));
            } else {
                replace_servo(s, r.output_torque_nm, fold(spec, s.q, &r, h));
            }
        }
        for &(i, ref pair) in &self.ankles {
            let (a, b) = (&self.motors[i], &self.motors[i + 1]);
            let axes = [a, b].map(|m| m.sample(c, disp, h, actual));
            let q = axes.map(|s| s.q);
            let state = match (a.state, b.state) {
                (Some(actuator_a), Some(actuator_b)) => DifferentialDrivetrainState {
                    actuator_a,
                    actuator_b,
                },
                _ => {
                    let init = pair
                        .initial_state(q, axes.map(|s| s.v))
                        .map_err(err(&a.duty.name))?;
                    DifferentialDrivetrainState {
                        actuator_a: a.start(init.actuator_a),
                        actuator_b: b.start(init.actuator_b),
                    }
                }
            };
            let cmd = DifferentialDrivetrainCommand::JointTorques(axes.map(|s| s.demand));
            let (next, r) = pair
                .step(&state, cmd, q, axes.map(|s| s.speed), h)
                .map_err(err(&a.duty.name))?;
            if actual {
                self.pending.push((i, next.actuator_a, r.actuator_a));
                self.pending.push((i + 1, next.actuator_b, r.actuator_b));
            } else {
                let da = fold(&pair.actuator_a, 0.0, &r.actuator_a, h);
                let db = fold(&pair.actuator_b, 0.0, &r.actuator_b, h);
                for (j, s) in axes.into_iter().enumerate() {
                    let (x, y) = (r.jacobian[0][j], r.jacobian[1][j]);
                    replace_servo(s, r.output_torques_nm[j], x * x * da + y * y * db);
                }
            }
        }
        Ok(())
    }
}

impl World {
    /// Opt into the service study before constructing the controller. Rebuilding a roster
    /// re-seats the rotors at the new pose but can carry over winding temperatures in
    /// [`Self::motor_duty`] order. An empty slice starts all motors at ambient.
    pub fn install_drivetrains(&mut self, id: &str, archetype: &str, winding_c: &[f64]) -> R<()> {
        let oi = self.owner_index(id)?;
        if self.time != 0.0 || self.drives.motors.iter().any(|m| m.owner == oi) {
            return Err(WorldError(format!(
                "{id}: install drives once, before stepping"
            )));
        }
        let mut singles = Vec::new();
        let mut ankles = Vec::new();
        let mut motors = Vec::new();
        let owner = &self.owners[oi];
        let mut links = owner.links.clone();
        let mut mount = |joint: String, name: String, spec: &DrivetrainSpec| -> R<usize> {
            let mut matches = owner
                .joint_names
                .iter()
                .enumerate()
                .filter(|(_, n)| n.as_deref() == Some(joint.as_str()));
            let Some((link, _)) = matches.next() else {
                return Err(WorldError(format!("{id}: missing drive joint {joint}")));
            };
            let l = &links[link];
            if matches.next().is_some() || !l.joint().is_scalar() {
                return Err(WorldError(format!(
                    "{id}: expected one scalar joint {joint}"
                )));
            }
            // Remove the surrogate armature only where fs-control will integrate the rotor.
            let j = l
                .joint()
                .with_armature(0.0)
                .map_err(err("drive armature"))?;
            links[link] = Link::new(
                l.name(),
                l.parent(),
                l.parent_from_child_zero(),
                j,
                l.inertia(),
            );
            let i = motors.len();
            let temp = winding_c
                .get(i)
                .copied()
                .unwrap_or(spec.motor.t_amb_k - 273.15);
            if !temp.is_finite() || temp <= -273.15 {
                return Err(WorldError(format!("{id}: invalid temperature for {name}")));
            }
            motors.push(Motor {
                owner: oi,
                link,
                state: None,
                duty: MotorDuty {
                    name,
                    time_s: 0.0,
                    winding_c: temp,
                    peak_c: temp,
                    derated_s: 0.0,
                    voltage_limited_s: 0.0,
                    clipped_s: 0.0,
                },
            });
            Ok(self.drives.motors.len() + i)
        };
        let mut single = |name: String, spec: DrivetrainSpec| -> R<()> {
            singles.push((mount(name.clone(), name, &spec)?, spec));
            Ok(())
        };
        for side in ["left", "right"] {
            match archetype {
                "g1" => {
                    for axis in ["hip_pitch", "hip_yaw"] {
                        single(
                            format!("{side}_{axis}_joint"),
                            DrivetrainSpec::unitree_g1_7520_14_class(),
                        )?;
                    }
                    for axis in ["hip_roll", "knee"] {
                        single(
                            format!("{side}_{axis}_joint"),
                            DrivetrainSpec::unitree_g1_7520_22_class(),
                        )?;
                    }
                }
                "optimus" => {
                    single(
                        format!("{side}.hip.yaw"),
                        DrivetrainSpec::optimus_rotary_shoulder_class(),
                    )?;
                    for axis in ["hip.roll", "hip.pitch", "knee", "ankle.pitch", "ankle.roll"] {
                        single(
                            format!("{side}.{axis}"),
                            DrivetrainSpec::cycloidal_hip_class(),
                        )?;
                    }
                }
                "quad-arm" => {
                    for end in ["fore", "hind"] {
                        for axis in ["hip", "thigh", "shank"] {
                            single(
                                format!("{end}.{side}.{axis}"),
                                DrivetrainSpec::unitree_go2_qdd_hip_class(),
                            )?;
                        }
                    }
                }
                _ => {
                    return Err(WorldError(format!(
                        "{id}: unknown drivetrain class {archetype}"
                    )));
                }
            }
        }
        if archetype == "quad-arm" {
            for axis in ["pitch", "roll"] {
                single(
                    format!("arm.elbow.{axis}"),
                    DrivetrainSpec::unitree_go2_qdd_hip_class(),
                )?;
            }
        }
        if archetype == "g1" {
            for side in ["left", "right"] {
                let pair = DifferentialDrivetrainPair::unitree_g1_parallel_ankle_pair();
                let pitch = format!("{side}_ankle_pitch_joint");
                let roll = format!("{side}_ankle_roll_joint");
                let label = format!("{pitch}+{roll}");
                let i = mount(pitch, format!("{label}/A"), &pair.actuator_a)?;
                mount(roll, format!("{label}/B"), &pair.actuator_b)?;
                ankles.push((i, pair));
            }
        }
        if !winding_c.is_empty() && winding_c.len() != motors.len() {
            return Err(WorldError(format!("{id}: wrong winding count")));
        }
        self.invalidate();
        self.owners[oi].links = links;
        self.drives.motors.extend(motors);
        self.drives.singles.extend(singles);
        self.drives.ankles.extend(ankles);
        Ok(())
    }

    /// Per-motor totals, including initial placement, independent of torque readback.
    pub fn motor_duty(&self, id: &str) -> R<Vec<&MotorDuty>> {
        let oi = self.owner_index(id)?;
        Ok(self
            .drives
            .motors
            .iter()
            .filter(|m| m.owner == oi)
            .map(|m| &m.duty)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g1() -> World {
        let mut w = World::new(0.004, [0.0; 3]);
        w.add_robot_urdf(
            "r",
            include_str!("../../tests/fixtures/g1-boxes.urdf"),
            &Default::default(),
            [0.0; 3],
            [1.0, 0.0, 0.0, 0.0],
            0.9,
        )
        .unwrap();
        w.install_drivetrains("r", "g1", &[]).unwrap();
        w.compile().unwrap();
        w
    }

    #[test]
    fn stalled_servo_heats_and_clips_once_per_accepted_interval() {
        let mut w = g1();
        let b = &mut w.drives;
        let c = w.compiled.as_mut().unwrap();
        c.qn.clone_from(&c.q);
        let mut disp = vec![0.0; c.v.len()];
        let d = c.model.dof_adr(b.motors[0].link).unwrap();
        let q = c.q[c.model.qpos_adr(b.motors[0].link).unwrap()];
        // A stalled hip with 20 Nm feedforward plus 180 Nm proportional demand.
        c.tau[d] = 20.0;
        c.kp[d] = 900.0;
        c.kd[d] = 5.0;
        disp[d] = -0.2;
        let spec = DrivetrainSpec::unitree_g1_7520_14_class();
        let mut offline = spec.initial_state(q, 0.0).unwrap();
        let (mut clipped, mut limited) = (0.0, 0.0);
        let h = 0.002;
        // Refuse the last pair after all singles have staged a result. A shorter retry
        // must still begin with cold windings and the original commands.
        let bad = c.model.qpos_adr(b.motors.last().unwrap().link).unwrap();
        b.predict(c, &disp, 2.0 * h).unwrap();
        c.qn[bad] = f64::NAN;
        assert!(b.reconcile(c, &disp, 2.0 * h).is_err());
        assert!(
            b.motors
                .iter()
                .all(|m| m.state.is_none() && m.duty.time_s == 0.0)
        );
        c.qn[bad] = c.q[bad];
        for _ in 0..250 {
            b.predict(c, &disp, h).unwrap();
            let (next, r) = spec
                .step(&offline, DrivetrainCommand::JointTorque(200.0), q, 0.0, h)
                .unwrap();
            assert_eq!(b.kp[d], 0.0);
            assert_eq!(b.tau[d], r.output_torque_nm);
            assert_ne!(b.tau[d], 200.0);
            assert_eq!((c.tau[d], c.kp[d], c.kd[d]), (20.0, 900.0, 5.0));
            b.reconcile(c, &disp, h).unwrap();
            if r.ratcheting_or_overload_clipped {
                clipped += h;
            }
            if r.voltage_limited {
                limited += h;
            }
            assert_eq!(b.motors[0].state, Some(next));
            let duty = &b.motors[0].duty;
            assert_eq!((duty.clipped_s, duty.voltage_limited_s), (clipped, limited));
            offline = next;
        }
        assert!(clipped > 0.0 || limited > 0.0);
        assert!(offline.winding_temp_k > spec.motor.t_amb_k);
    }

    #[test]
    fn pure_diagonal_ankle_demand_loads_one_motor() {
        let mut w = g1();
        let c = w.compiled.as_mut().unwrap();
        let b = &mut w.drives;
        let disp = vec![0.0; c.v.len()];
        let (i, pair) = b.ankles[0];
        let axes = [i, i + 1].map(|a| c.model.dof_adr(b.motors[a].link).unwrap());
        for d in axes {
            c.tau[d] = 30.0;
        }
        let h = 0.004;
        let init = pair.initial_state([0.0; 2], [0.0; 2]).unwrap();
        let (next, r) = pair
            .step(
                &init,
                DifferentialDrivetrainCommand::JointTorques([30.0; 2]),
                [0.0; 2],
                [0.0; 2],
                h,
            )
            .unwrap();
        b.predict(c, &disp, h).unwrap();
        assert_eq!(axes.map(|d| b.tau[d]), r.output_torques_nm);
        assert_eq!(b.kd[axes[0]], b.kd[axes[1]]);
        c.qn.clone_from(&c.q);
        b.reconcile(c, &disp, h).unwrap();
        assert_eq!(b.motors[i].state, Some(next.actuator_a));
        assert_eq!(b.motors[i + 1].state, Some(next.actuator_b));
        assert!(next.actuator_a.winding_temp_k > next.actuator_b.winding_temp_k);
    }
}

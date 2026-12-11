//! The kitchen's arm servo law on a base-welded G1, replayed on Unitree's recorded teleoperation commands.
//!
//! The world holds a robot's arm joints with PD servos inside fs-mbd's discrete-metric step (`M + hD + h²K`): the
//! whole-body controller sets kp = 0.2·effort and kd = 0.02·effort on every joint in its QP (control.rs), with its
//! torques on top. Unitree's datasets record the commanded and measured arm joint positions of a real G1 at 30 fps.
//! This file replays the commands through the same step for one G1 with its pelvis fixed to the world (the import
//! without a floating root) and no contacts: the world's substep (2 ms), armature table and velocity clamp, the
//! controller's 4 ms period, its gravity-and-Coriolis feedforward (`h(q, v)`, its fallback when it has no task), and
//! the low-gain servos toward the commanded positions, linearly interpolated between frames.
//!
//! `replay_unitree_teleop_commands` is ignored by default: it needs `G1_REPLAY_COMMANDS` (from
//! tools/kitchen_demo/g1_teleop_data.py) and writes the simulated arm joint positions at each frame to
//! `G1_REPLAY_OUT`, to be hashed and frozen before the measured states are read.

use std::fmt::Write as _;

use fs_ga::lie::Se3;
use fs_ga::{Vec3, Wrench};
use fs_io::urdf::UrdfParseOptions;
use fs_mbd::articulated::discrete_metric::{
    ArticulatedIntegrator, DiscreteMetricInputs, DiscreteMetricWorkspace, step_discrete_metric_from_mass_into,
};
use fs_mbd::articulated::tree_sparse::crba_into;
use fs_mbd::articulated::{
    ArticulatedModel, ArticulatedWorkspace, BaseState, JointLimitPolicy, Link, differentiate_pos_into,
    inverse_dynamics_into,
};
use fs_mbd_material::robot_import::{RobotImportOptions, import_urdf_str};
use frob_kitchen_world::CONTROL_DT;
use frob_kitchen_world::world::armature;

const G: f64 = 9.80665;
/// The world's substep (tests/control.rs, and the browser's).
const H: f64 = 0.002;
const FPS: f64 = 30.0;
/// The controller's gains for a joint in its QP (control.rs): kp = 0.2·effort, kd = 0.02·effort.
const KP_PER_EFFORT: f64 = 0.2;
const KD_PER_EFFORT: f64 = 0.02;

/// Unitree's arm joint order in the dataset, by the kitchen URDF's names.
const ARM: [&str; 14] = [
    "left_shoulder_pitch_joint", "left_shoulder_roll_joint", "left_shoulder_yaw_joint", "left_elbow_joint",
    "left_wrist_roll_joint", "left_wrist_pitch_joint", "left_wrist_yaw_joint",
    "right_shoulder_pitch_joint", "right_shoulder_roll_joint", "right_shoulder_yaw_joint", "right_elbow_joint",
    "right_wrist_roll_joint", "right_wrist_pitch_joint", "right_wrist_yaw_joint",
];

type R<T> = Result<T, String>;

fn e<E: std::fmt::Debug>(what: &'static str) -> impl Fn(E) -> String {
    move |x| format!("{what}: {x:?}")
}

/// A base-welded G1: the kitchen's URDF imported without a floating root, with the world's armature and joint stops.
struct WeldedG1 {
    model: ArticulatedModel,
    art: ArticulatedWorkspace,
    dm: DiscreteMetricWorkspace,
    q: Vec<f64>,
    v: Vec<f64>,
    qn: Vec<f64>,
    vn: Vec<f64>,
    /// Per arm joint: (qpos address, dof address).
    arm: Vec<(usize, usize)>,
    vmax: Vec<f64>,
    kp: Vec<f64>,
    kd: Vec<f64>,
    q_des: Vec<f64>,
    tau: Vec<f64>,
    bias: Vec<f64>,
    disp: Vec<f64>,
    zeros: Vec<f64>,
    wrenches: Vec<Wrench>,
}

impl WeldedG1 {
    fn new() -> R<Self> {
        let xml = std::fs::read_to_string(format!("{}/tests/fixtures/g1.urdf", env!("CARGO_MANIFEST_DIR")))
            .map_err(e("urdf"))?;
        let options = RobotImportOptions { floating_root: false, ..RobotImportOptions::default() };
        let imported = import_urdf_str(&xml, &UrdfParseOptions::default(), &options).map_err(e("import"))?;
        let links: Vec<Link> = imported
            .model
            .links()
            .iter()
            .map(|l| {
                let j = l.joint();
                let joint = match (j.is_scalar(), j.limits().map(|lim| lim.effort())) {
                    (true, Some(effort)) => j
                        .with_armature(armature(l.name(), effort))
                        .map_err(e("armature"))?
                        .with_limit_policy(JointLimitPolicy::unilateral(0.0, 0.0, 0.0).map_err(e("policy"))?)
                        .map_err(e("stops"))?,
                    _ => j,
                };
                Ok(Link::new(l.name(), l.parent(), l.parent_from_child_zero(), joint, l.inertia()))
            })
            .collect::<R<_>>()?;
        let model = ArticulatedModel::new(links).map_err(e("model"))?;
        let nv = model.dof_count();
        let (mut effort, mut vmax) = (vec![0.0; nv], vec![f64::INFINITY; nv]);
        let mut by_name = Vec::new();
        for (li, l) in model.links().iter().enumerate() {
            if let (Some(qa), Some(d), true) = (model.qpos_adr(li), model.dof_adr(li), l.joint().is_scalar()) {
                if let Some(lim) = l.joint().limits() {
                    effort[d] = lim.effort();
                    vmax[d] = lim.velocity();
                }
                by_name.push((imported.joint_names_by_link[li].clone().unwrap_or_default(), qa, d));
            }
        }
        let arm = ARM
            .iter()
            .map(|n| by_name.iter().find(|(m, _, _)| m == n).map(|&(_, qa, d)| (qa, d)).ok_or(format!("no joint {n}")))
            .collect::<R<Vec<_>>>()?;
        // Every actuated joint of the G1 is in the controller's QP (effort >= 3 N·m), so all get its low gains.
        let kp = effort.iter().map(|x| KP_PER_EFFORT * x).collect();
        let kd = effort.iter().map(|x| KD_PER_EFFORT * x).collect();
        let q = model.neutral_qpos();
        Ok(Self {
            art: ArticulatedWorkspace::new(&model),
            dm: DiscreteMetricWorkspace::new(&model, 8).map_err(e("workspace"))?,
            qn: q.clone(),
            q_des: q.clone(),
            q,
            v: vec![0.0; nv],
            vn: vec![0.0; nv],
            arm,
            vmax,
            kp,
            kd,
            tau: vec![0.0; nv],
            bias: vec![0.0; nv],
            disp: vec![0.0; nv],
            zeros: vec![0.0; nv],
            wrenches: vec![Wrench::default(); model.link_count()],
            model,
        })
    }

    fn bias_into(&mut self, out_tau: bool) -> R<()> {
        let id = inverse_dynamics_into(&self.model, BaseState::stationary(Se3::identity()), &self.q, &self.v,
            &self.zeros, Vec3::new(0.0, 0.0, -G), &self.wrenches, &mut self.art).map_err(e("bias"))?;
        let target = if out_tau { &mut self.tau } else { &mut self.bias };
        target.copy_from_slice(id.generalized_force);
        Ok(())
    }

    /// Start at rest with the arm at `arm_q`; the rest of the body at its neutral pose.
    fn reset(&mut self, arm_q: &[f64]) {
        self.q = self.model.neutral_qpos();
        self.v.fill(0.0);
        for (k, &(qa, _)) in self.arm.iter().enumerate() {
            self.q[qa] = arm_q[k];
        }
        self.q_des.copy_from_slice(&self.q);
    }

    /// The controller's period: servo targets toward the commanded arm positions, and the feedforward h(q, v).
    fn control(&mut self, arm_cmd: &[f64]) -> R<()> {
        for (k, &(qa, _)) in self.arm.iter().enumerate() {
            self.q_des[qa] = arm_cmd[k];
        }
        self.bias_into(true)
    }

    /// One world substep for this robot alone (no contact rows): fs-mbd's discrete-metric step with the PD servos in
    /// its metric, then the world's velocity clamp.
    fn substep(&mut self) -> R<()> {
        self.bias_into(false)?;
        differentiate_pos_into(&self.model, &self.q_des, &self.q, 1.0, &mut self.disp).map_err(e("servo"))?;
        crba_into(&self.model, &self.q, &mut self.art, self.dm.raw_mass_mut()).map_err(e("CRBA"))?;
        let inputs = DiscreteMetricInputs {
            timestep: H,
            integrator: ArticulatedIntegrator::DiscreteMetric,
            qfrc_applied: &self.tau,
            qfrc_bias: &self.bias,
            qfrc_passive_other: &self.zeros,
            qfrc_act_other: &self.zeros,
            passive_stiffness: &self.zeros,
            passive_displacement: &self.zeros,
            passive_damping: &self.zeros,
            act_stiffness: &self.kp,
            act_displacement: &self.disp,
            act_damping: &self.kd,
            cross_couplings: &[],
            constraints: &[],
            tree_awake: None,
            refsafe_enabled: true,
            constraint_tolerance: 1e-9,
        };
        step_discrete_metric_from_mass_into(&self.model, &self.q, &self.v, &inputs, &mut self.dm, &mut self.qn,
            &mut self.vn).map_err(e("step"))?;
        std::mem::swap(&mut self.q, &mut self.qn);
        std::mem::swap(&mut self.v, &mut self.vn);
        for (v, m) in self.v.iter_mut().zip(&self.vmax) {
            *v = v.clamp(-m, *m);
        }
        Ok(())
    }

    fn arm_q(&self) -> Vec<f64> {
        self.arm.iter().map(|&(qa, _)| self.q[qa]).collect()
    }

    /// Replay one episode of 30 fps commands; return the simulated arm positions at every frame time.
    fn replay(&mut self, cmd: &[[f64; 14]]) -> R<Vec<[f64; 14]>> {
        let n = cmd.len();
        self.reset(&cmd[0]);
        let per_control = (CONTROL_DT / H).round() as usize;
        let end = (n - 1) as f64 / FPS;
        let mut out = vec![[0.0; 14]; n];
        out[0].copy_from_slice(&self.arm_q());
        let (mut t, mut step, mut frame) = (0.0_f64, 0_usize, 1_usize);
        let mut prev = self.arm_q();
        while frame < n {
            if step % per_control == 0 {
                let s = (t * FPS).min((n - 1) as f64);
                let k = (s.floor() as usize).min(n - 2);
                let a = s - k as f64;
                let c: Vec<f64> = (0..14).map(|j| cmd[k][j] + a * (cmd[k + 1][j] - cmd[k][j])).collect();
                self.control(&c)?;
            }
            self.substep()?;
            step += 1;
            let t1 = step as f64 * H;
            let now = self.arm_q();
            // Frames inside this substep, linearly interpolated between its two states.
            while frame < n && frame as f64 / FPS <= t1 + 1e-12 {
                let a = (frame as f64 / FPS - t) / H;
                for j in 0..14 {
                    out[frame][j] = prev[j] + a * (now[j] - prev[j]);
                }
                frame += 1;
            }
            prev = now;
            t = t1;
            if t > end + 1.0 {
                return Err("replay overran its episode".to_owned());
            }
        }
        Ok(out)
    }
}

fn parse_commands(text: &str) -> R<Vec<(u32, Vec<[f64; 14]>)>> {
    let mut out: Vec<(u32, Vec<[f64; 14]>)> = Vec::new();
    for line in text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
        if let Some(rest) = line.strip_prefix("episode ") {
            let mut it = rest.split_whitespace();
            let id = it.next().and_then(|s| s.parse().ok()).ok_or("bad episode id")?;
            out.push((id, Vec::new()));
            continue;
        }
        let v: Vec<f64> = line.split_whitespace().map(|s| s.parse().map_err(e("number"))).collect::<R<_>>()?;
        let row: [f64; 14] = v.try_into().map_err(|_| "a command row needs 14 numbers".to_owned())?;
        out.last_mut().ok_or("rows before an episode header")?.1.push(row);
    }
    Ok(out)
}

#[test]
fn the_welded_g1_holds_a_commanded_arm_pose_against_gravity() {
    let mut g1 = WeldedG1::new().expect("G1");
    // Elbows bent and upper arms raised forward, as in the teleoperation's starting postures.
    let pose = [-0.3, 0.2, 0.0, 0.9, 0.3, 0.0, 0.0, -0.3, -0.2, 0.0, 0.9, -0.3, 0.0, 0.0];
    g1.reset(&pose);
    let per_control = (CONTROL_DT / H).round() as usize;
    for step in 0..1000 {
        if step % per_control == 0 {
            g1.control(&pose).expect("control");
        }
        g1.substep().expect("step");
    }
    let err = g1.arm_q().iter().zip(pose).map(|(q, c)| (q - c).abs()).fold(0.0, f64::max);
    println!("largest arm error after 2 s holding: {err:.2e} rad");
    assert!(err < 1e-3, "the feedforward should cancel gravity; worst arm error {err} rad");
}

#[test]
fn the_kitchen_servo_moves_an_elbow_at_its_own_low_gain() {
    let mut g1 = WeldedG1::new().expect("G1");
    let mut pose = [-0.3, 0.2, 0.0, 0.6, 0.3, 0.0, 0.0, -0.3, -0.2, 0.0, 0.6, -0.3, 0.0, 0.0];
    g1.reset(&pose);
    let (qa, d) = g1.arm[3];
    // The elbow's own inertia about its axis with the rest of the arm servoed, from the mass matrix's diagonal.
    crba_into(&g1.model, &g1.q, &mut g1.art, g1.dm.raw_mass_mut()).expect("CRBA");
    let m = g1.dm.raw_mass_mut().entry(d, d);
    let (kp, kd) = (g1.kp[d], g1.kd[d]);
    assert_eq!((kp, kd), (KP_PER_EFFORT * 25.0, KD_PER_EFFORT * 25.0), "a 25 N·m elbow");
    // The same law on the scalar joint, stepped implicitly at the world's substep: time to 63 % of a 0.3 rad step.
    let (mut x, mut xv, mut t_lin) = (0.0_f64, 0.0_f64, f64::NAN);
    for k in 0..5000 {
        xv = (m * xv + H * kp * (0.3 - x)) / (m + H * kd + H * H * kp);
        x += H * xv;
        if x >= 0.63 * 0.3 {
            t_lin = (k + 1) as f64 * H;
            break;
        }
    }
    pose[3] += 0.3;
    let per_control = (CONTROL_DT / H).round() as usize;
    let mut t_sim = f64::NAN;
    for step in 0..5000 {
        if step % per_control == 0 {
            g1.control(&pose).expect("control");
        }
        g1.substep().expect("step");
        if g1.q[qa] >= 0.6 + 0.63 * 0.3 {
            t_sim = (step + 1) as f64 * H;
            break;
        }
    }
    println!("elbow: inertia {m:.4} kg·m², kp {kp} N·m/rad, kd {kd} N·m·s/rad; 63 % rise {t_sim:.3} s (scalar law {t_lin:.3} s)");
    assert!(t_lin.is_finite() && t_sim.is_finite());
    assert!((t_sim / t_lin - 1.0).abs() < 0.25, "the elbow rose in {t_sim} s; its scalar servo law predicts {t_lin} s");
}

#[test]
fn commands_parse_into_episodes_of_fourteen_joints() {
    let text = "# header\nepisode 7 2\n0 1 2 3 4 5 6 7 8 9 10 11 12 13\n1 1 1 1 1 1 1 1 1 1 1 1 1 1\nepisode 9 1\n\
                0 0 0 0 0 0 0 0 0 0 0 0 0 0.5\n";
    let eps = parse_commands(text).expect("parse");
    assert_eq!(eps.iter().map(|(id, rows)| (*id, rows.len())).collect::<Vec<_>>(), vec![(7, 2), (9, 1)]);
    assert_eq!(eps[0].1[0][13], 13.0);
    assert!(parse_commands("episode 1 1\n1 2 3\n").is_err());
    assert!(parse_commands("1 2 3 4 5 6 7 8 9 10 11 12 13 14\n").is_err());
}

#[test]
#[ignore = "needs G1_REPLAY_COMMANDS and G1_REPLAY_OUT (tools/kitchen_demo/g1_teleop_data.py)"]
fn replay_unitree_teleop_commands() {
    let input = std::env::var("G1_REPLAY_COMMANDS").expect("G1_REPLAY_COMMANDS");
    let output = std::env::var("G1_REPLAY_OUT").expect("G1_REPLAY_OUT");
    let episodes = parse_commands(&std::fs::read_to_string(&input).expect("commands")).expect("parse");
    assert!(!episodes.is_empty());
    let mut g1 = WeldedG1::new().expect("G1");
    let started = std::time::Instant::now();
    let mut text = String::from("# simulated G1 arm joint positions (rad) at 30 fps: kitchen servo law, base welded\n");
    let mut frames = 0;
    for (id, cmd) in &episodes {
        assert!(cmd.len() >= 2, "episode {id} is too short");
        let sim = g1.replay(cmd).unwrap_or_else(|err| panic!("episode {id}: {err}"));
        assert!(sim.iter().flatten().all(|x| x.is_finite()), "episode {id} diverged");
        let _ = writeln!(text, "episode {id} {}", sim.len());
        for row in &sim {
            let line: Vec<String> = row.iter().map(|x| format!("{x:.9e}")).collect();
            let _ = writeln!(text, "{}", line.join(" "));
        }
        frames += cmd.len();
    }
    std::fs::write(&output, text).expect("write predictions");
    println!("replayed {} episodes, {frames} frames ({:.0} s of motion) in {:.1} s -> {output}",
        episodes.len(), frames as f64 / FPS, started.elapsed().as_secs_f64());
}

//! Separate a turn of the planner's friction box on a frozen state from an actual change of walk.
use super::{APPROACH_GAIN, CONTROL_DT, DT, TO_DOCK_M, TURN_RPS, YAW_GAIN, base, robot, step_controlled, wrap};
use frob_kitchen_world::control::StanceQp;
use frob_kitchen_world::{Controller, World};
use fs_alloc::{ArenaConfig, ArenaPool};
use fs_exec::{Budget, CancelGate, Cx, ExecMode, StreamKey};
use fs_solver::qp::{QpStart, QpStatus, QpWorkspace, solve_qp};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

fn rotate([x, y]: [f64; 2], angle: f64) -> [f64; 2] {
    let (s, c) = angle.sin_cos();
    [c * x - s * y, s * x + c * y]
}

// Solve in the original frame. Under simultaneous yaw of the whole scene the objective,
// dynamics, joint bounds, point velocities and free yaw moments pull back unchanged.
// An inequality with world normal u on the rotated force R f becomes (Rᵀ u) · f <= b.
// Rotate the constraint basis independently to distinguish a fixed box from one that follows.
fn pulled_rows(q: &StanceQp<'_>, scene: f64, basis: f64) -> Vec<f64> {
    let n = q.problem.linear.len();
    let mut rows = q.problem.rows.to_vec();
    assert_eq!(q.friction_rows.len() * 3, (n - q.force_start) * 4);
    for (face, row) in q.friction_rows.clone().enumerate() {
        let k = row * n + q.force_start + 3 * (face / 4);
        let normal = rotate([rows[k], rows[k + 1]], basis);
        [rows[k], rows[k + 1]] = rotate(normal, -scene);
    }
    rows
}

fn dot(row: &[f64], x: &[f64]) -> f64 {
    assert_eq!(row.len(), x.len());
    row.iter().zip(x).map(|(a, b)| a * b).sum()
}

fn slack_n(q: &StanceQp<'_>, rows: &[f64], x: &[f64]) -> f64 {
    let upper = q.problem.row_upper.unwrap();
    let n = x.len();
    assert!(!q.friction_rows.is_empty());
    q.friction_rows
        .clone()
        .map(|r| {
            let slack = (upper[r] - dot(&rows[r * n..(r + 1) * n], x)) * q.force_unit_n;
            assert!(slack.is_finite());
            slack
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn assembled_g1_friction_faces_distinguish_a_quarter_turn_from_an_eighth() {
    let (_w, c) = robot("g1", 0.0);
    let q = c.last_stance_qp().expect("settled stance");
    let margin = |fx: f64, fy: f64, scene, basis| {
        let mut x = vec![0.0; q.problem.linear.len()];
        for f in x[q.force_start..].chunks_exact_mut(3) {
            f.copy_from_slice(&[fx / q.force_unit_n, fy / q.force_unit_n, 100.0 / q.force_unit_n]);
        }
        slack_n(&q, &pulled_rows(&q, scene, basis), &x)
    };
    for (scene, basis) in [(0.0, 0.0), (FRAC_PI_2, 0.0), (FRAC_PI_4, FRAC_PI_4)] {
        assert!((margin(50.0, 50.0, scene, basis) - 5.0).abs() < 1e-10);
    }
    let diagonal = margin(50.0, 50.0, FRAC_PI_4, 0.0);
    assert!((diagonal - (55.0 - 50.0_f64.hypot(50.0))).abs() < 1e-10);
    // A diagonal alone cannot distinguish R from Rᵀ. At +30° this vector's y face binds first.
    let asymmetric = margin(50.0, 20.0, std::f64::consts::FRAC_PI_6, 0.0);
    assert!((asymmetric - (55.0 - 25.0 - 10.0 * 3.0_f64.sqrt())).abs() < 1e-10);
    for delta in [-1e-6, 0.0, 1e-6] {
        assert!((margin(55.0 + delta, 0.0, 0.0, 0.0) + delta).abs() < 1e-10);
    }
}

struct Replay {
    x: Vec<f64>,
    torque_nm: Vec<f64>,
    active: Vec<usize>,
    slack_n: f64,
}

// An independent cold workspace. Never lend the counterfactual solution to the next period.
fn replay(q: &StanceQp<'_>, rows: &[f64]) -> Replay {
    let mut problem = q.problem;
    problem.rows = rows;
    let n = problem.linear.len();
    let lo = problem.row_lower.unwrap();
    let hi = problem.row_upper.unwrap();
    let mut ws = QpWorkspace::new(n, lo.len()).expect("replay workspace");
    let pool = ArenaPool::new(ArenaConfig::default());
    let gate = CancelGate::new_clock_free();
    pool.scope(|arena| {
        let key = StreamKey {
            seed: 7,
            kernel_id: 0x6b77_6263,
            tile: 0,
            iteration: 0,
        };
        let cx = Cx::new(&gate, arena, key, Budget::INFINITE, ExecMode::Deterministic);
        let rep = solve_qp(&problem, &mut ws, QpStart::Cold, &cx).expect("frozen solve");
        assert_eq!(rep.status, QpStatus::Optimal, "residuals {:?}", rep.residuals);
        let x = rep.solution;
        assert!(x.iter().all(|v| v.is_finite()));
        // The bounds of each effort row are ±effort - bias. Restore the bias to get the
        // planned joint torque before servo damping, distinct from the world's readback.
        let torque_nm = q
            .torque_rows
            .iter()
            .map(|&(r, _)| dot(&rows[r * n..(r + 1) * n], x) - 0.5 * (lo[r] + hi[r]))
            .collect();
        let active = rep
            .active_set
            .as_slice()
            .iter()
            .enumerate()
            .filter_map(|(i, a)| a.is_active().then_some(i))
            .collect();
        Replay {
            x: x.to_vec(),
            torque_nm,
            active,
            slack_n: slack_n(q, rows, x),
        }
    })
}

fn max_difference(a: &[f64], b: &[f64]) -> f64 {
    assert_eq!(a.len(), b.len());
    assert!(!a.is_empty());
    a.iter()
        .zip(b)
        .map(|(x, y)| {
            assert!(x.is_finite() && y.is_finite());
            (x - y).abs()
        })
        .fold(0.0, f64::max)
}

fn frozen(c: &Controller, name: &str, tick: usize, log: bool) -> bool {
    let q = c.last_stance_qp().expect("completed update");
    let original = replay(&q, q.problem.rows);
    let rows = pulled_rows(&q, FRAC_PI_4, 0.0);
    let rotated = replay(&q, &rows);
    let control = replay(&q, &pulled_rows(&q, FRAC_PI_4, FRAC_PI_4));
    let forces = |s: &Replay| {
        s.x[q.force_start..]
            .iter()
            .map(|a| a * q.force_unit_n)
            .collect::<Vec<_>>()
    };
    let baseline = forces(&original);
    let turned = forces(&rotated);
    let df = max_difference(&baseline, &turned);
    let dt = max_difference(&original.torque_nm, &rotated.torque_nm);
    let violation = slack_n(&q, &rows, &original.x);
    assert!(max_difference(&baseline, &forces(&control)) < 1e-5);
    assert!(max_difference(&original.torque_nm, &control.torque_nm) < 1e-5);
    // A feasible original optimum can change if the rotated box also relaxes binding rows.
    // An infeasible one cannot stay put. Allow the solver's small feasibility residual.
    assert!(violation > -1e-3 || df > 1e-5);
    let changed = df > 1e-5 || dt > 1e-5;
    if changed || log {
        println!(
            "{name} tick={tick} frozen status=Optimal slack_n={:.7}/{:.7} original_in_rotated_n={violation:.7} active={:?}/{:?} back_force_n={turned:?} max_delta_n={df:.7} max_delta_nm={dt:.7}",
            original.slack_n, rotated.slack_n, original.active, rotated.active
        );
    }
    changed
}

struct Walk {
    world: World,
    controller: Controller,
    yaw: f64,
    next_command: f64,
    height: f64,
    support_seen: u8,
    load_seconds: f64,
    slide_m: f64,
}

struct Reading {
    support: u8,
    feet_xy: Vec<f64>,
    velocity_xy: [f64; 2],
    plan_n: Vec<f64>,
    floor_n: Vec<f64>,
    tau_nm: Vec<f64>,
}

impl Walk {
    fn new(name: &str, yaw: f64) -> Self {
        // The initial root lies on the rotation axis, with zero twist. The URDF, feet and
        // heading turn together before settling. Gravity and the dry floor stay fixed.
        let (mut world, controller) = robot(name, yaw);
        world.set_slip_readback(true);
        world.set_torque_readback(true);
        let height = base(&mut world, name).0[2];
        Self {
            world,
            controller,
            yaw,
            next_command: 0.0,
            height,
            support_seen: 0,
            load_seconds: 0.0,
            slide_m: 0.0,
        }
    }

    fn advance(&mut self, name: &str, tick: usize) -> Reading {
        let c = &mut self.controller;
        let w = &mut self.world;
        if (tick - 1) as f64 * CONTROL_DT >= self.next_command {
            self.next_command += DT;
            let [tx, ty] = rotate([TO_DOCK_M, 0.0], self.yaw);
            let [x, y] = c.telemetry.station;
            let err = wrap((ty - y).atan2(tx - x) - base(w, name).1);
            let v = (APPROACH_GAIN * (tx - x).hypot(ty - y)).min(0.30) * err.cos();
            c.set_base_command(v, 0.0, (YAW_GAIN * err).clamp(-TURN_RPS, TURN_RPS));
        }
        step_controlled(w, std::slice::from_mut(c), CONTROL_DT).expect("walk");
        assert!(base(w, name).0[2] > 0.6 * self.height, "{name} tick={tick} fell");
        let t = &c.telemetry;
        let range = w.owner_links(name).expect("links");
        let mut contact = Vec::new();
        w.link_contact_forces_into(&mut contact).expect("floor forces");
        let back = |x, y| rotate([x, y], -self.yaw);
        let mut sample = Reading {
            support: 0,
            feet_xy: vec![],
            velocity_xy: back(t.com_vel[0], t.com_vel[1]),
            plan_n: vec![],
            floor_n: vec![],
            tau_nm: w.last_torques(name).expect("realized torques").tau.clone(),
        };
        assert_eq!(c.feet.len(), 2);
        for (i, f) in c.feet.iter().enumerate() {
            let link = range.start + f.link;
            let floor = w.take_foot_floor(link);
            self.load_seconds += floor.loaded_s;
            self.slide_m += floor.slide_m;
            let [x, y, _] = t.feet_pos[i];
            sample.feet_xy.extend(back(x, y));
            let [fx, fy, fz, _] = t.foot_force_plan[i];
            sample.plan_n.extend(back(fx, fy));
            sample.plan_n.push(fz);
            let [fx, fy, fz] = contact[link];
            sample.floor_n.extend(back(fx, fy));
            sample.floor_n.push(fz);
            if fz > super::LOADED * c.mass * super::G {
                sample.support |= 1 << i;
            }
        }
        // A contact bounce in double stance is not a support switch.
        if matches!(sample.support, 1 | 2)
            && t.stance.iter().filter(|&&planted| planted).count() == 1
            && t.stance[sample.support.trailing_zeros() as usize]
        {
            self.support_seen |= sample.support;
        }
        sample
    }
}

fn compare(name: &str) {
    let (mut a, mut b) = (Walk::new(name, 0.0), Walk::new(name, FRAC_PI_4));
    let (mut first_live, mut first_frozen) = (None, None);
    let mut last_support = (0, 0);
    let mut replays = 0;
    for tick in 1..=1000 {
        let (p, r) = (a.advance(name, tick), b.advance(name, tick));
        let feet = max_difference(&p.feet_xy, &r.feet_xy);
        let velocity = max_difference(&p.velocity_xy, &r.velocity_xy);
        let plan = max_difference(&p.plan_n, &r.plan_n);
        let floor = max_difference(&p.floor_n, &r.floor_n);
        let torque = max_difference(&p.tau_nm, &r.tau_nm);
        let support = (p.support, r.support);
        let status = (&a.controller.telemetry.qp_status, &b.controller.telemetry.qp_status);
        // Report the first discrepancy above numerical noise. A different contact impulse
        // after separate settling is not evidence that the friction rows caused it.
        let differs = feet > 1e-6
            || velocity > 1e-6
            || plan.max(floor).max(torque) > 1e-4
            || p.support != r.support
            || status.0 != status.1;
        let first = differs && first_live.is_none();
        if first {
            first_live = Some(tick);
        }
        let switched = support != last_support;
        last_support = support;
        let log = tick == 1 || first || switched;
        if log {
            println!(
                "{name} tick={tick} live status={status:?} support={support:?} feet_delta_m={feet} com_delta_mps={velocity} plan_delta_n={plan} floor_back_n={:?} floor_delta_n={floor} torque_delta_nm={torque} slip_m={:?}",
                r.floor_n,
                (a.slide_m, b.slide_m)
            );
        }
        if (log || first_frozen.is_none()) && !a.controller.last_stance_qp().unwrap().friction_rows.is_empty() {
            replays += 1;
            if frozen(&a.controller, name, tick, log) {
                first_frozen.get_or_insert(tick);
            }
        }
        if a.support_seen == 3 && b.support_seen == 3 && tick as f64 * CONTROL_DT >= 1.0 {
            break;
        }
    }
    println!(
        "{name} first_live={first_live:?} first_frozen={first_frozen:?} frozen_periods={replays} slip_m={:?}",
        (a.slide_m, b.slide_m)
    );
    assert!(replays > 0);
    for walk in [a, b] {
        assert_eq!(walk.support_seen, 3, "{name} yaw={} did not exchange support", walk.yaw);
        assert!(walk.load_seconds > 0.0 && walk.slide_m.is_finite() && walk.slide_m >= 0.0);
    }
}

#[test]
fn g1_frozen_yaw_and_measured_support_switch() {
    compare("g1");
}

#[test]
fn optimus_frozen_yaw_and_measured_support_switch() {
    compare("optimus");
}

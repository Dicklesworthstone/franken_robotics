//! Balancing on one driven axle (RC2-14, step 3).
//!
//! State: distance along the path, tilt and heading, and their rates. The motion over one control period is measured on
//! the robot's own simulation, wheel servos, soft contact and delay included, by moving one coordinate at a time.
//! Distance and heading need no measurement: on a level floor nothing depends on where the robot stands.
use super::legs::about;
use super::riccati::{Regulator, least_reachable, regulator};
use super::{
    Input, Plant, Rolling, Sensed, Servo, Shift, Target, Timing, cross, dot, turned, wrapped,
};
use frob_algebra::dense::{AlgebraError, DenseMatrix};
use frob_core::mechanism::Mechanism;
use frob_core::model::{Point, add, sub};
use std::collections::VecDeque;

const STATES: usize = 6;
pub const NAMES: [&str; STATES] = [
    "distance",
    "tilt",
    "heading",
    "speed",
    "tilt rate",
    "turn rate",
];
/// Common and opposite drive of the two sides.
const INPUTS: usize = 2;
/// Size of a measured displacement, in the robot's own units.
const PROBE: f64 = 1e-4;
/// Time for the resting robot to sink into its soft contact.
const SETTLE_S: f64 = 0.15;
/// A direction of the state counts as out of reach below this share of the energy that the best one gets.
const OUT_OF_REACH: f64 = 1e-9;
/// Longest delay, in control periods. Every one of them adds two to the numbers that the regulator is worked out for.
const MOST_PAST: usize = 32;
const UP: Point = [0., 0., 1.];

/// Costs in the robot's own units, see [`super::TABLE`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weights {
    pub position: f64,
    pub tilt: f64,
    pub heading: f64,
    pub speed: f64,
    pub tilt_rate: f64,
    pub turn_rate: f64,
    pub torque: f64,
    /// Largest acceleration a course may ask for, in units of gravity.
    pub acceleration: f64,
}

/// The robot's own units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    /// Height of the mass that balances above the axle, never less than the wheel's own size counts.
    pub length_m: f64,
    pub time_s: f64,
    pub torque_n_m: f64,
}

/// Why no feedback came out.
#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    /// The drives cannot move the state along this direction (unit vector in the order of [`NAMES`], own units).
    OutOfReach {
        direction: [f64; STATES],
        share: f64,
    },
    /// The synthesis itself failed.
    Failed(String),
    /// The robot is outside what this rule covers.
    NotCovered(String),
}

impl From<String> for Fault {
    fn from(e: String) -> Self {
        Self::Failed(e)
    }
}

impl From<AlgebraError> for Fault {
    fn from(e: AlgebraError) -> Self {
        Self::Failed(e.to_string())
    }
}

/// Where the robot's axle was at rest, and how its state is read from the base link.
#[derive(Debug, Clone, PartialEq)]
struct Frame {
    forward: Point,
    side: Point,
    /// From the base link's origin to the middle of the axle, at rest.
    arm: Point,
    rest: [f64; 4],
}

impl Frame {
    /// Middle of the axle in the world, and the state with distance and heading in world terms.
    fn read(&self, s: &Sensed) -> ([f64; 2], f64, f64, [f64; 3]) {
        let q = times(s.quat_wxyz, conjugate(self.rest));
        let arm = turned(q, self.arm);
        let axle = add(s.position, arm);
        let along_axle = turned(q, self.side);
        let level = (along_axle[0].hypot(along_axle[1])).max(1e-9);
        let side = [along_axle[0] / level, along_axle[1] / level, 0.];
        let ahead = cross(side, UP);
        let up = turned(q, UP);
        let tilt = dot(up, ahead).atan2(up[2]);
        let turn = |v: Point| dot(cross(self.side, v), UP).atan2(dot(self.side, v));
        let velocity = add(s.velocity, cross(s.spin, arm));
        (
            [axle[0], axle[1]],
            turn(side),
            tilt,
            [dot(velocity, ahead), dot(s.spin, side), s.spin[2]],
        )
    }
}

fn conjugate(q: [f64; 4]) -> [f64; 4] {
    [q[0], -q[1], -q[2], -q[3]]
}

fn times(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let (u, v) = ([a[1], a[2], a[3]], [b[1], b[2], b[3]]);
    let c = cross(u, v);
    let w = a[0] * b[0] - dot(u, v);
    [
        w,
        a[0] * v[0] + b[0] * u[0] + c[0],
        a[0] * v[1] + b[0] * u[1] + c[1],
        a[0] * v[2] + b[0] * u[2] + c[2],
    ]
}

/// A balancing controller, ready to run.
#[derive(Debug, Clone, PartialEq)]
pub struct Balancer {
    rolling: Rolling,
    inputs: Vec<Input>,
    frame: Frame,
    /// Tilt of the base at which the mass centre stands above the axle, or hangs under it.
    pub lean_rad: f64,
    pub scale: Scale,
    /// Rows: common and opposite drive. Columns: [`NAMES`], then the drives already on their way, newest first.
    pub regulator: Regulator,
    pub weights: Weights,
    past: VecDeque<[f64; INPUTS]>,
}

struct Rule<'a, P> {
    plant: &'a mut P,
    rolling: &'a Rolling,
    inputs: &'a [Input],
    frame: Frame,
}

impl Rolling {
    /// Forward rolling speed of each wheel for a unit of common and of opposite drive.
    fn share(&self, side: Point) -> Vec<[f64; INPUTS]> {
        self.driven
            .iter()
            .map(|w| {
                [
                    w.sense,
                    -w.sense * dot(sub(w.at, self.middle), side).signum(),
                ]
            })
            .collect()
    }
}

/// The command for a drive in the order of `rolling.driven`, spread over all control inputs.
fn spread(rolling: &Rolling, inputs: &[Input], side: Point, drive: [f64; INPUTS]) -> Vec<f64> {
    let mut out = vec![0.; inputs.len()];
    for (w, share) in rolling.driven.iter().zip(rolling.share(side)) {
        let x = share[0] * drive[0] + share[1] * drive[1];
        out[w.input] = match inputs[w.input].servo {
            Servo::Torque { gear } => x / gear,
            _ => x,
        };
    }
    out
}

impl Frame {
    /// The resting robot with its base leaning by `lean` about the axle, the wheels where they stand.
    fn leaning(&self, rolling: &Rolling, inputs: usize, lean: f64) -> Shift {
        let mut joints = vec![0.; inputs];
        for w in &rolling.driven {
            joints[w.input] = -w.sense * lean;
        }
        Shift {
            base: sub(self.arm, about(self.side, lean, self.arm)),
            turn: self.side.map(|x| x * lean),
            joints,
        }
    }

    /// How that robot moves when its distance, tilt or heading changes at `rate`.
    fn moving(
        &self,
        rolling: &Rolling,
        inputs: usize,
        lean: f64,
        (coordinate, rate): (usize, f64),
    ) -> Shift {
        let (mut out, mut roll) = (Shift::default(), vec![0.; inputs]);
        for w in &rolling.driven {
            let away = dot(sub(w.at, rolling.middle), self.side);
            roll[w.input] = w.sense
                * rate
                * match coordinate {
                    0 => 1. / w.radius_m,
                    1 => -1., // the wheel keeps its place on the floor while the body tilts
                    _ => -away / w.radius_m,
                };
        }
        match coordinate {
            0 => out.base = self.forward.map(|x| x * rate),
            k => {
                out.turn = if k == 1 { self.side } else { UP }.map(|x| x * rate);
                out.base = cross(about(self.side, lean, self.arm), out.turn);
            }
        }
        out.joints = roll;
        out
    }
}

impl<P: Plant> Rule<'_, P> {
    /// Leaning by `lean`, as deep in its soft contact as `sink` says.
    fn pose(&self, lean: f64, sink: f64) -> Shift {
        let mut out = self.frame.leaning(self.rolling, self.inputs.len(), lean);
        out.base[2] += sink;
        out
    }

    fn drive(&self, drive: [f64; INPUTS]) -> Vec<f64> {
        spread(self.rolling, self.inputs, self.frame.side, drive)
    }

    /// State after `steps` steps, from `pose` moving with `rate`; the drive changes after `early` steps.
    fn after(
        &mut self,
        pose: &Shift,
        rate: &Shift,
        drives: [[f64; INPUTS]; 2],
        early: u32,
        steps: u32,
    ) -> Result<[f64; STATES], Fault> {
        self.plant.place(pose, rate)?;
        for (drive, count) in drives.into_iter().zip([early, steps - early]) {
            if count > 0 {
                let command = self.drive(drive);
                self.plant.hold(&command, count)?;
            }
        }
        let (at, heading, tilt, rates) = self.frame.read(&self.plant.sense()?);
        let start = self.rolling.middle;
        let gone = [at[0] - start[0], at[1] - start[1], 0.];
        Ok([
            dot(gone, self.frame.forward),
            tilt,
            heading,
            rates[0],
            rates[1],
            rates[2],
        ])
    }
}

/// Works out a balancing controller for a robot of [`super::Class::Balancing`].
pub fn synthesize<P: Plant>(
    m: &Mechanism,
    rolling: &Rolling,
    inputs: &[Input],
    timing: Timing,
    gravity: f64,
    weights: Weights,
    plant: &mut P,
) -> Result<Balancer, Fault> {
    let gains: Vec<Option<f64>> = rolling
        .driven
        .iter()
        .map(|w| match inputs[w.input].servo {
            Servo::Speed { gain } => Ok(Some(gain)),
            Servo::Torque { .. } => Ok(None),
            Servo::Position { .. } => Err(Fault::NotCovered(
                "a wheel with a position servo cannot balance".into(),
            )),
        })
        .collect::<Result<_, _>>()?;
    let gain = gains[0];
    if gains.iter().any(|g| g.is_some() != gain.is_some()) {
        return Err(Fault::NotCovered(
            "some driven wheels take a speed and others a torque".into(),
        ));
    }

    // The mass that balances is everything but the driven wheels.
    let (mut mass, mut sum) = (0., [0.; 3]);
    for (i, l) in m.links.iter().enumerate() {
        if !rolling.driven.iter().any(|w| m.carries(w.link, i)) {
            mass += l.mass_kg;
            sum = add(sum, sub(l.center, rolling.middle).map(|x| x * l.mass_kg));
        }
    }
    let above = sum.map(|x| x / mass);
    let side = cross(UP, rolling.forward);
    let height = above[2].hypot(dot(above, rolling.forward));
    let radius = rolling.driven.iter().map(|w| w.radius_m).fold(0., f64::max);
    let length = height.hypot(radius);
    let scale = Scale {
        length_m: length,
        time_s: (length / gravity).sqrt(),
        torque_n_m: mass * gravity * length,
    };
    // Over the axle, or under it where it hangs by itself.
    let half = if above[2] < 0. { -1. } else { 1. };
    let lean = -(half * dot(above, rolling.forward)).atan2(half * above[2]);

    plant.place(&Shift::default(), &Shift::default())?;
    let at_rest = plant.sense()?;
    let frame = Frame {
        forward: rolling.forward,
        side,
        arm: sub(rolling.middle, at_rest.position),
        rest: at_rest.quat_wxyz,
    };
    let mut rule = Rule {
        plant,
        rolling,
        inputs,
        frame,
    };

    // Let it sink into the soft contact while it stands upright, then start every measurement from there.
    let upright = rule.pose(lean, 0.);
    let still = Shift::default();
    let step_s = rule.plant.step_s();
    let settle = (SETTLE_S / step_s).ceil() as u32;
    rule.plant.place(&upright, &still)?;
    let before = rule.plant.sense()?.position;
    let idle = rule.drive([0.; INPUTS]);
    rule.plant.hold(&idle, settle)?;
    let after = rule.plant.sense()?;
    let tilted = rule.frame.read(&after).2 - lean;
    if tilted.abs() > 0.05 {
        return Err(Fault::Failed(format!(
            "the upright pose drifts by {tilted:.3} rad within {SETTLE_S} s"
        )));
    }
    let sink = after.position[2] - before[2];
    let rest = rule.pose(lean, sink);

    let (period, delay) = timing.steps(step_s);
    let (whole, part) = ((delay / period) as usize, delay % period);
    let past = whole + usize::from(part > 0);
    if past > MOST_PAST {
        return Err(Fault::NotCovered(format!(
            "the delay lasts {past} control periods, more than {MOST_PAST}"
        )));
    }

    let units = [
        length,
        1.,
        1.,
        length / scale.time_s,
        1. / scale.time_s,
        1. / scale.time_s,
    ];
    // A drive that brings the torque `m g l`, or for a speed servo the speed error that does.
    let full = scale.torque_n_m / rolling.driven.len() as f64 / gain.unwrap_or(1.);
    let zero = [[0.; INPUTS]; 2];
    let difference = |hi: [f64; STATES], lo: [f64; STATES], by: f64| -> [f64; STATES] {
        std::array::from_fn(|i| {
            let d = hi[i] - lo[i];
            (if i == 2 { wrapped(d) } else { d }) / (2. * by)
        })
    };
    let n = STATES + INPUTS * past;
    let mut a = DenseMatrix::zeros(n, n);
    let mut b = DenseMatrix::zeros(n, INPUTS);
    a.set(0, 0, 1.);
    a.set(2, 2, 1.);
    for column in [1, 3, 4, 5] {
        let by = PROBE * units[column];
        let mut ends = [[0.; STATES]; 2];
        for (end, by) in ends.iter_mut().zip([by, -by]) {
            *end = if column == 1 {
                rule.after(&rule.pose(lean + by, sink), &still, zero, 0, period)?
            } else {
                let count = rule.inputs.len();
                let rate = rule
                    .frame
                    .moving(rule.rolling, count, lean, (column % 3, by));
                rule.after(&rest, &rate, zero, 0, period)?
            };
        }
        for (row, x) in difference(ends[0], ends[1], by).into_iter().enumerate() {
            a.set(row, column, x);
        }
    }
    for input in 0..INPUTS {
        let by = PROBE * full;
        // The older of two drives acts until the newer one arrives, `part` steps into the period.
        for (age, slot) in [(whole + 1, 0), (whole, 1)] {
            if slot == 0 && part == 0 {
                continue;
            }
            let mut ends = [[0.; STATES]; 2];
            for (end, by) in ends.iter_mut().zip([by, -by]) {
                let mut drives = zero;
                drives[slot][input] = by;
                *end = rule.after(&rest, &still, drives, part, period)?;
            }
            for (row, x) in difference(ends[0], ends[1], by).into_iter().enumerate() {
                match age {
                    0 => b.set(row, input, x),
                    _ => a.set(row, STATES + INPUTS * (age - 1) + input, x),
                }
            }
        }
        if past > 0 {
            b.set(STATES + input, input, 1.);
            for k in 1..past {
                a.set(
                    STATES + INPUTS * k + input,
                    STATES + INPUTS * (k - 1) + input,
                    1.,
                );
            }
        }
    }

    // Into the robot's own units, where the weights live.
    let unit = |i: usize| if i < STATES { units[i] } else { full };
    let own_a = matrix(n, n, |r, c| a.get(r, c) * unit(c) / unit(r))?;
    let own_b = matrix(n, INPUTS, |r, c| b.get(r, c) * full / unit(r))?;
    let count = ((3. * scale.time_s / timing.period_s).ceil() as usize).clamp(STATES, 2000) + past;
    let (direction, share) =
        least_reachable(&own_a, &own_b, count, STATES).map_err(|e| e.to_string())?;
    if share < OUT_OF_REACH {
        let direction = std::array::from_fn(|i| direction[i]);
        return Err(Fault::OutOfReach { direction, share });
    }

    // A speed servo's torque is its gain times the error in speed, so the cost of torque ties the drive to the state.
    let w = weights;
    let mut q = DenseMatrix::zeros(n, n);
    for (i, x) in [
        w.position,
        w.tilt,
        w.heading,
        w.speed,
        w.tilt_rate,
        w.turn_rate,
    ]
    .into_iter()
    .enumerate()
    {
        q.set(i, i, x);
    }
    let mut torque_of_state = DenseMatrix::zeros(INPUTS, n);
    if gain.is_some() {
        let first = rolling.driven[0];
        let arm = rolling
            .driven
            .iter()
            .map(|w| dot(sub(w.at, rolling.middle), side).abs())
            .fold(0., f64::max);
        torque_of_state.set(0, 3, -units[3] / first.radius_m / full);
        torque_of_state.set(0, 4, units[4] / full);
        torque_of_state.set(1, 5, -units[5] * arm / first.radius_m / full);
    }
    let cost = DenseMatrix::identity(INPUTS).scale(w.torque);
    // With `u = v - S x` the torque is `v`, and the plain equation applies to `v`.
    let free_a = own_a.sub(&own_b.matmul(&torque_of_state)?)?;
    let mut regulator = regulator(&free_a, &own_b, &q, &cost).map_err(|e| e.to_string())?;
    let own_gain = regulator.gain.add(&torque_of_state)?;
    regulator.gain = matrix(INPUTS, n, |r, c| own_gain.get(r, c) * full / unit(c))?;

    let frame = rule.frame.clone();
    Ok(Balancer {
        rolling: rolling.clone(),
        inputs: inputs.to_vec(),
        frame,
        lean_rad: lean,
        scale,
        regulator,
        weights,
        past: VecDeque::from(vec![[0.; INPUTS]; past]),
    })
}

fn matrix(
    rows: usize,
    cols: usize,
    at: impl Fn(usize, usize) -> f64,
) -> Result<DenseMatrix, AlgebraError> {
    let data = (0..rows * cols).map(|k| at(k / cols, k % cols)).collect();
    DenseMatrix::from_row_major(rows, cols, data)
}

impl Balancer {
    /// Forgets the drives on their way, for a new run.
    pub fn reset(&mut self) {
        self.past.iter_mut().for_each(|d| *d = [0.; INPUTS]);
    }

    /// The start in which the base leans by `lean` over the axle, with the wheels where they stand at rest.
    #[must_use]
    pub fn leaning(&self, lean: f64) -> Shift {
        self.frame.leaning(&self.rolling, self.inputs.len(), lean)
    }

    #[must_use]
    pub fn forward(&self) -> Point {
        self.frame.forward
    }

    /// Middle of the axle and heading, as a [`Target`] counts them.
    pub fn place(&self, now: &Sensed) -> ([f64; 2], f64) {
        let (at, turned, ..) = self.frame.read(now);
        (at, self.heading() + turned)
    }

    /// The heading at rest, from which [`Frame::read`] counts.
    fn heading(&self) -> f64 {
        let [x, y, _] = self.frame.forward;
        y.atan2(x)
    }

    pub fn tilt(&self, now: &Sensed) -> f64 {
        self.frame.read(now).2 - self.lean_rad
    }

    /// The command for the control period that begins now.
    pub fn command(&mut self, now: &Sensed, target: &Target) -> Vec<f64> {
        let (at, turned, tilt, [speed, tilt_rate, turn_rate]) = self.frame.read(now);
        let heading = self.heading() + turned;
        let (s, c) = target.heading.sin_cos();
        let ahead = [c, s, 0.];
        let off = [at[0] - target.at[0], at[1] - target.at[1], 0.];
        let across = dot(cross(ahead, off), UP);
        // An axle cannot move sideways: it steers back onto the path, and only while it moves along.
        let pace =
            target.speed / (target.speed.abs() + 0.1 * self.scale.length_m / self.scale.time_s);
        let steer = (across / self.scale.length_m).atan() * pace;
        let mut state = vec![
            dot(off, ahead),
            tilt - self.lean_rad,
            wrapped(heading - target.heading + steer),
            speed - target.speed,
            tilt_rate,
            turn_rate - target.turn_rate,
        ];
        if frob_core::planted!(crate::planted::CATALOG, "nc-2883") {
            state[1] = 0.;
        }
        if frob_core::planted!(crate::planted::CATALOG, "nc-2884") {
            state[0] = 0.;
        }
        // Far from the target the pull is limited, or the robot would lean over to catch up.
        let far = 2. * self.scale.length_m;
        state[0] = state[0].clamp(-far, far);
        state.extend(self.past.iter().flatten());
        let gain = &self.regulator.gain;
        let drive: [f64; INPUTS] = std::array::from_fn(|i| {
            -state
                .iter()
                .enumerate()
                .map(|(k, x)| gain.get(i, k) * x)
                .sum::<f64>()
        });
        if !self.past.is_empty() {
            self.past.pop_back();
            self.past.push_front(drive);
        }
        let steady = self.steady(target);
        let side = self.frame.side;
        let mut out = spread(&self.rolling, &self.inputs, side, drive);
        for (x, s) in out.iter_mut().zip(steady) {
            *x += s;
        }
        out
    }

    /// Wheel speeds that belong to the target's own motion. A torque input needs none.
    fn steady(&self, target: &Target) -> Vec<f64> {
        let mut out = vec![0.; self.inputs.len()];
        for w in &self.rolling.driven {
            if let Servo::Speed { .. } = self.inputs[w.input].servo {
                let away = dot(sub(w.at, self.rolling.middle), self.frame.side);
                out[w.input] = w.sense * (target.speed - away * target.turn_rate) / w.radius_m;
            }
        }
        out
    }
}

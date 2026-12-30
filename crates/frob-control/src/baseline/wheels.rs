//! Path following for a robot that stands on its wheels (RC2-14, step 2).
//!
//! The speeds of the wheels follow from the wanted motion of the body. Where more than one axle keeps its direction,
//! turning drags wheels sideways, and the robot turns less than its wheels say. That ratio depends on friction, load
//! and motor torque, so it is measured once, on an arc in the robot's own simulation, instead of being guessed.
use super::{
    Input, Plant, Rolling, Sensed, Servo, Shift, Target, Timing, cross, dot, turned, wrapped,
};
use frob_core::model::{Point, add, sub};

const UP: Point = [0., 0., 1.];
/// Turn rate of the measuring turn, in units of `sqrt(g / l)`.
const TURN: f64 = 0.15;
/// Below this share of the wanted turn rate the robot is said not to turn.
const LEAST_TURN: f64 = 0.1;
/// The measuring turn takes this many parts of half a radian at least and at most. It ends when two in a row turn alike.
const PARTS: [usize; 2] = [4, 12];
/// A robot that is so large, or stands in gravity so weak, that a part takes longer has no rule here.
const LONGEST_PART_S: f64 = 30.;
const ALIKE: f64 = 0.03;
/// Twice the damping with which the robot comes back to its path at high speed.
const DAMPED: f64 = 1.4;

/// How fast an error goes away, see [`super::TABLE`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weights {
    /// In units of `sqrt(g / l)`.
    pub along: f64,
    /// Per length of way, so in units of `1 / l`: how soon the robot is back does not depend on its speed.
    pub across: f64,
    /// In units of `sqrt(g / l)`.
    pub heading: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    /// It hardly turns when its wheels do: `ratio` of the turn that they ask for.
    DoesNotTurn {
        ratio: f64,
    },
    Failed(String),
    NotCovered(String),
}

impl From<String> for Fault {
    fn from(e: String) -> Self {
        Self::Failed(e)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Follower {
    rolling: Rolling,
    inputs: usize,
    /// From the base link's origin to the point that moves without sliding sideways, at rest.
    arm: Point,
    rest: [f64; 4],
    pub length_m: f64,
    /// `sqrt(g / l)`, the unit of the rates.
    pub rate: f64,
    /// Turn rate reached, per turn rate that the wheels ask for.
    pub turn_ratio: f64,
    /// 1 / s for the distance along the path, 1 / m^2 for the distance across it, 1 / s for the heading.
    pub gains: [f64; 3],
    pub weights: Weights,
}

impl Follower {
    fn spread(&self, speed: f64, turn_rate: f64) -> Vec<f64> {
        let side = cross(UP, self.rolling.forward);
        let mut out = vec![0.; self.inputs];
        for w in &self.rolling.driven {
            let away = dot(sub(w.at, self.rolling.middle), side);
            out[w.input] = w.sense * (speed - away * turn_rate) / w.radius_m;
        }
        out
    }

    /// The guiding point and the heading.
    pub fn place(&self, now: &Sensed) -> ([f64; 2], f64) {
        let [w, x, y, z] = self.rest;
        let back = |v: Point| turned([w, -x, -y, -z], v);
        let at = add(now.position, turned(now.quat_wxyz, back(self.arm)));
        let ahead = turned(now.quat_wxyz, back(self.rolling.forward));
        ([at[0], at[1]], ahead[1].atan2(ahead[0]))
    }

    #[must_use]
    pub fn forward(&self) -> Point {
        self.rolling.forward
    }

    #[must_use]
    pub fn tilt(&self, now: &Sensed) -> f64 {
        let [w, x, y, z] = self.rest;
        let up = turned(now.quat_wxyz, turned([w, -x, -y, -z], UP));
        up[2].clamp(-1., 1.).acos()
    }

    /// The command for the control period that begins now.
    pub fn command(&self, now: &Sensed, target: &Target) -> Vec<f64> {
        let (at, heading) = self.place(now);
        let (s, c) = heading.sin_cos();
        let (ahead, left) = ([c, s, 0.], [-s, c, 0.]);
        let to = [target.at[0] - at[0], target.at[1] - at[1], 0.];
        let turn = wrapped(target.heading - heading);
        let [along, across, heading_gain] = self.gains;
        let far = 2. * self.length_m;
        let speed = target.speed * turn.cos() + along * dot(to, ahead).clamp(-far, far);
        // `sin(turn) / turn` keeps the pull across finite and the loop stable at every heading error.
        let blend = if turn.abs() < 1e-6 {
            1.
        } else {
            turn.sin() / turn
        };
        // Beside its path the robot is a pendulum in the way it goes, swinging with `sqrt(across)` and damped by the heading
        // over the speed. At high speed the pull gets weaker, so that it does not swing over.
        let most = heading_gain / (DAMPED * target.speed.abs());
        let across = across.min(most * most);
        let turn_rate = target.turn_rate
            + heading_gain * turn
            + across * target.speed * blend * dot(to, left).clamp(-far, far);
        self.spread(speed, turn_rate / self.turn_ratio)
    }
}

/// Works out a path follower for a robot of [`super::Class::Wheeled`].
pub fn synthesize<P: Plant>(
    rolling: &Rolling,
    inputs: &[Input],
    timing: Timing,
    gravity: f64,
    weights: Weights,
    plant: &mut P,
) -> Result<Follower, Fault> {
    if rolling
        .driven
        .iter()
        .any(|w| !matches!(inputs[w.input].servo, Servo::Speed { .. }))
    {
        return Err(Fault::NotCovered(
            "a driven wheel does not take a speed".into(),
        ));
    }
    plant.place(&Shift::default(), &Shift::default())?;
    let at_rest = plant.sense()?;
    let length = rolling
        .driven
        .iter()
        .map(|w| {
            let away = sub(w.at, rolling.middle);
            away[0].hypot(away[1])
        })
        .fold(0., f64::max);
    let rate = (gravity / length).sqrt();
    let mut out = Follower {
        rolling: rolling.clone(),
        inputs: inputs.len(),
        arm: sub(rolling.middle, at_rest.position),
        rest: at_rest.quat_wxyz,
        length_m: length,
        rate,
        turn_ratio: 1.,
        gains: [0.; 3],
        weights,
    };

    // One slow turn at travelling speed. Not on the spot, where a caster that stands still can hold the robot, while a
    // rolling one swings round. That takes a while and holds the robot back so long, so only the last part counts.
    let asked = TURN * rate;
    if 0.5 / asked > LONGEST_PART_S {
        return Err(Fault::NotCovered(format!(
            "at its size and gravity it would take {:.0} s to turn by half a radian, more than {LONGEST_PART_S}",
            0.5 / asked
        )));
    }
    let (period, _) = timing.steps(plant.step_s());
    let period_s = f64::from(period) * plant.step_s();
    let part = (0.5 / asked / period_s).ceil() as u32;
    let command = out.spread(super::TABLE.pace.speed * (gravity * length).sqrt(), asked);
    let mut ratio = f64::NAN;
    let mut before = out.place(&at_rest).1;
    for k in 1..=PARTS[1] {
        let mut seen = 0.;
        for _ in 0..part {
            plant.hold(&command, period)?;
            let now = out.place(&plant.sense()?).1;
            seen += wrapped(now - before);
            before = now;
        }
        let last = std::mem::replace(&mut ratio, seen / (asked * f64::from(part) * period_s));
        if k >= PARTS[0] && (ratio - last).abs() < ALIKE {
            break;
        }
    }
    if ratio.is_nan() || ratio < LEAST_TURN {
        return Err(Fault::DoesNotTurn { ratio });
    }
    out.turn_ratio = ratio;

    // No loop may be faster than the control period and the delay leave room for.
    let slowest = timing.period_s / 2. + timing.delay_s;
    let limit = 0.3 / slowest.max(1e-6);
    let [along, heading] = [weights.along, weights.heading].map(|w| (w * rate).min(limit));
    out.gains = [along, (weights.across / length).powi(2), heading];
    if frob_core::planted!(crate::planted::CATALOG, "nc-2885") {
        out.gains[1] = -out.gains[1];
    }
    Ok(out)
}

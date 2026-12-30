//! A controller worked out from the robot itself (RC2-14).
//!
//! [`classify`] looks at what touches the floor and what drives it, never at a name. Each class has one rule and one
//! row of weights in [`TABLE`]; a design never gets its own. Whatever depends on wheel servos, contact softness, the
//! control period or a delay is measured on the robot's own simulation through [`Plant`], one control period at a time.
//!
//! The answer is one of the three outcomes of the plan (section 22.6): a controller, a failure with its class, or the
//! statement that no rule here fits, with the reason.
use frob_core::mechanism::{Mechanism, Motion, Support};
use frob_core::model::{Point, add, sub};

pub mod balance;
pub mod course;
pub mod force;
pub mod ground;
pub mod legs;
pub mod pilot;
pub mod riccati;
pub mod wheels;

/// Weights that a rule may use, one row per class. All are dimensionless: lengths are counted in the robot's own length
/// `l`, times in `sqrt(l / g)` and torques in `m g l`, so that one row fits a 5 kg and a 50 kg body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Table {
    pub balance: balance::Weights,
    pub wheels: wheels::Weights,
    pub legs: legs::Weights,
    pub pace: Pace,
}

/// How a robot moves when nobody asks for a speed: in units of `sqrt(g l)` and of `g`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pace {
    pub speed: f64,
    pub acceleration: f64,
}

pub const TABLE: Table = Table {
    balance: balance::Weights {
        position: 1.,
        tilt: 1.,
        heading: 1.,
        speed: 0.5,
        tilt_rate: 0.1,
        turn_rate: 0.5,
        torque: 20.,
        acceleration: 0.08,
    },
    wheels: wheels::Weights {
        along: 0.4,
        across: 1.8,
        heading: 1.3,
    },
    legs: legs::Weights {
        cycle: 2.6,
        on_floor: 0.6,
        lift: 0.18,
        capture: 1.,
        trunk: 1.,
    },
    pace: Pace {
        speed: 0.2,
        acceleration: 0.04,
    },
};

/// Position and speed of one actuated joint, in radians or metres.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct JointState {
    pub at: f64,
    pub rate: f64,
}

/// What a controller sees at the start of a control period. World axes, z up.
#[derive(Debug, Clone, PartialEq)]
pub struct Sensed {
    /// Origin of the base link.
    pub position: Point,
    pub quat_wxyz: [f64; 4],
    /// Velocity of that origin.
    pub velocity: Point,
    pub spin: Point,
    /// One entry per control input.
    pub joints: Vec<JointState>,
}

/// Where the robot should be now, and how that place moves.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Target {
    pub at: [f64; 2],
    /// Direction in which the robot looks: 0 along x, and growing to the left.
    pub heading: f64,
    pub speed: f64,
    pub turn_rate: f64,
}

/// How a control input reaches its joint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Servo {
    /// The input is a speed; the torque is `gain` times the error in speed.
    Speed { gain: f64 },
    /// The input is a position; the torque is `stiffness` times the error less `damping` times the speed.
    Position { stiffness: f64, damping: f64 },
    /// The input times `gear` is the torque.
    Torque { gear: f64 },
}

/// One control input: the link whose joint it drives, and how.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Input {
    pub link: usize,
    pub servo: Servo,
}

/// A small displacement of the resting robot, or its rate. World axes, about the origin of the base link.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shift {
    pub base: Point,
    pub turn: Point,
    /// One entry per control input.
    pub joints: Vec<f64>,
}

/// The robot's own simulation, as far as a rule here needs it.
pub trait Plant {
    /// The resting pose at standstill, displaced by `offset` and moving with `rate`. Forgets everything before.
    fn place(&mut self, offset: &Shift, rate: &Shift) -> Result<(), String>;
    /// Holds a command for `steps` physics steps.
    fn hold(&mut self, command: &[f64], steps: u32) -> Result<(), String>;
    fn sense(&mut self) -> Result<Sensed, String>;
    fn step_s(&self) -> f64;
    /// From now on the floor rises by `angle` along `uphill`, a unit vector in the floor.
    fn slope(&mut self, _uphill: Point, _angle: f64) -> Result<(), String> {
        Err("this plant has a level floor only".into())
    }
}

/// Times that belong to the design, not to the simulation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timing {
    pub period_s: f64,
    pub delay_s: f64,
}

impl Timing {
    /// Physics steps in one control period and in the delay, rounded to whole ones. [`Self::fits`] says whether that
    /// changed anything.
    pub fn steps(&self, step_s: f64) -> (u32, u32) {
        let count = |t: f64| (t / step_s).round().clamp(0., 1e6) as u32;
        (count(self.period_s).max(1), count(self.delay_s))
    }

    /// # Errors
    /// Names a time that is no whole number of the simulation's steps, so that no run could keep it.
    pub fn fits(&self, step_s: f64) -> Result<(), String> {
        let (period, delay) = self.steps(step_s);
        for (what, time, steps) in [
            ("control period", self.period_s, period),
            ("control delay", self.delay_s, delay),
        ] {
            let off = (f64::from(steps) * step_s - time).abs();
            if off.is_nan() || off > 1e-6 * step_s {
                return Err(format!(
                    "a {what} of {} ms is no whole number of the simulation's steps of {} ms",
                    1e3 * time,
                    1e3 * step_s
                ));
            }
        }
        Ok(())
    }
}

/// How a robot carries and drives itself.
#[derive(Debug, Clone, PartialEq)]
pub enum Class {
    /// Stands by itself on wheels, two or more of them driven.
    Wheeled(Rolling),
    /// Stands on one driven axle. It falls without control, unless its mass hangs below the axle.
    Balancing(Rolling),
    /// Stands on three or more feet, each at the end of its own chain of driven joints.
    Legged(Vec<Leg>),
    /// Stands on two feet.
    Biped(Vec<Leg>),
}

/// The wheels of a robot whose driven axles are parallel.
#[derive(Debug, Clone, PartialEq)]
pub struct Rolling {
    pub driven: Vec<Wheel>,
    /// Unit vector in the floor along which it rolls.
    pub forward: Point,
    /// Middle of the wheels that keep their direction, at axle height. It is the point that moves without sliding sideways.
    pub middle: Point,
}

impl Rolling {
    /// Makes that way of the two ahead in which the base itself looks: along its x axis, or its y axis if it rolls across
    /// the first one. `base` is its attitude at rest.
    fn look(&mut self, base: [f64; 4]) {
        let along = |axis| dot(self.forward, turned(base, axis));
        let x = along([1., 0., 0.]);
        let way = if x.abs() > 0.1 {
            x
        } else {
            along([0., 1., 0.])
        };
        if way < 0. {
            self.forward = self.forward.map(|x| -x);
            for wheel in &mut self.driven {
                wheel.sense = -wheel.sense;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wheel {
    /// Index of the control input.
    pub input: usize,
    pub link: usize,
    pub radius_m: f64,
    /// Centre of the wheel.
    pub at: Point,
    /// +1 where a positive speed of the joint rolls the robot forward, -1 where it rolls it back.
    pub sense: f64,
    pub max_torque: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Leg {
    /// Control inputs from the hip down.
    pub inputs: Vec<usize>,
    /// The link that carries the foot, and where it touches.
    pub foot: usize,
    pub at: Point,
}

/// Why no rule fits.
#[derive(Debug, Clone, PartialEq)]
pub struct NotCovered {
    pub reason: String,
}

fn no<T>(reason: impl Into<String>) -> Result<T, NotCovered> {
    Err(NotCovered {
        reason: reason.into(),
    })
}

pub(crate) fn dot(a: Point, b: Point) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

pub(crate) fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The vector of the body's axes in world axes.
pub(crate) fn turned(q: [f64; 4], v: Point) -> Point {
    let axis = [q[1], q[2], q[3]];
    let once = cross(axis, v).map(|x| 2. * x);
    let twice = cross(axis, once);
    std::array::from_fn(|i| v[i] + q[0] * once[i] + twice[i])
}

/// An angle brought into `-pi..=pi`.
pub(crate) fn wrapped(angle: f64) -> f64 {
    angle.sin().atan2(angle.cos())
}

/// The joint about whose axis the wheel under `s` turns: the nearest one towards the base that is not rigid.
fn joint_of(m: &Mechanism, link: usize) -> Option<usize> {
    let mut at = Some(link);
    while let Some(i) = at {
        if m.links[i].motion != Motion::Rigid {
            return Some(i);
        }
        at = m.links[i].parent;
    }
    None
}

/// Driven or not: any joint between `link` and the base that is neither rigid nor the base itself.
fn moving_joints(m: &Mechanism, link: usize) -> Vec<usize> {
    let (mut out, mut at) = (Vec::new(), Some(link));
    while let Some(i) = at {
        if !matches!(m.links[i].motion, Motion::Rigid | Motion::Free) {
            out.push(i);
        }
        at = m.links[i].parent;
    }
    out.reverse();
    out
}

/// Supports of a robot, one entry per link that touches: its joint and the middle of its contact points.
fn touching(m: &Mechanism) -> Vec<(usize, Point, Vec<Support>)> {
    let mut out: Vec<(usize, Point, Vec<Support>)> = Vec::new();
    for s in &m.supports {
        match out.iter_mut().find(|(link, ..)| *link == s.link) {
            Some((_, _, all)) => all.push(*s),
            None => out.push((s.link, s.at, vec![*s])),
        }
    }
    for (_, middle, all) in &mut out {
        *middle =
            std::array::from_fn(|i| all.iter().map(|s| s.at[i]).sum::<f64>() / all.len() as f64);
    }
    out
}

/// Which rule fits this robot, from its contacts and drives alone.
pub fn classify(m: &Mechanism, inputs: &[Input]) -> Result<Class, NotCovered> {
    if m.links.first().map(|l| l.motion) != Some(Motion::Free) {
        return no("the base is fixed to the world, so there is nothing to move");
    }
    let input_of = |joint: usize| inputs.iter().position(|i| i.link == joint);
    let touching = touching(m);
    if touching.is_empty() {
        return no("no link can touch the floor");
    }
    let mut driven = Vec::new();
    let mut fixed_way = Vec::new(); // wheels that cannot swivel, driven or not: axis and centre
    let mut feet = Vec::new();
    for (link, middle, all) in &touching {
        let Some(joint) = joint_of(m, *link) else {
            continue;
        };
        let chain = moving_joints(m, *link);
        match (
            all.iter().find_map(|s| s.wheel_radius_m),
            m.links[joint].motion,
        ) {
            (Some(radius_m), Motion::Turn { axis, at }) => {
                let above = chain.iter().filter(|&&j| j != joint);
                if above.clone().any(|&j| input_of(j).is_some()) {
                    return no(format!(
                        "wheel `{}` hangs from a driven joint; steered wheels and wheels on legs have no rule here",
                        m.links[*link].name
                    ));
                }
                // The joint may sit anywhere on the axle: the wheel is where it touches.
                let along = dot(sub(*middle, at), axis);
                let at = add(at, axis.map(|x| x * along));
                let swivels = above.count() > 0;
                if !swivels {
                    fixed_way.push((axis, at));
                }
                if let Some(input) = input_of(joint) {
                    if swivels {
                        return no(format!("caster `{}` is driven", m.links[*link].name));
                    }
                    driven.push((
                        axis,
                        Wheel {
                            input,
                            link: joint,
                            radius_m,
                            at,
                            sense: 1.,
                            // It drives both ways, so the weaker one counts.
                            max_torque: m.links[joint].effort.most().map(|[a, b]| a.min(b)),
                        },
                    ));
                }
            }
            (None, _) if !chain.is_empty() && chain.iter().all(|&j| input_of(j).is_some()) => feet
                .push(Leg {
                    inputs: chain.iter().filter_map(|&j| input_of(j)).collect(),
                    foot: *link,
                    at: *middle,
                }),
            _ => {}
        }
    }
    match (driven.is_empty(), feet.len()) {
        (false, 0) => rolling(m, driven, &fixed_way, &touching),
        (false, _) => no("driven wheels and driven feet touch the floor together"),
        (true, 0) => no("nothing that touches the floor is driven"),
        (true, 1) => no("one driven foot"),
        (true, n) => {
            if feet.iter().enumerate().any(|(i, a)| {
                feet[..i]
                    .iter()
                    .any(|b| a.inputs.iter().any(|x| b.inputs.contains(x)))
            }) {
                return no("two feet hang from one driven joint");
            }
            Ok(if n == 2 {
                Class::Biped(feet)
            } else {
                Class::Legged(feet)
            })
        }
    }
}

fn rolling(
    m: &Mechanism,
    driven: Vec<(Point, Wheel)>,
    fixed_way: &[(Point, Point)],
    touching: &[(usize, Point, Vec<Support>)],
) -> Result<Class, NotCovered> {
    let first = driven[0].0;
    // Rolls along the floor at right angles to its axle. Which way is ahead shows once the base's attitude is known, see
    // [`Rolling::look`].
    let mut forward = cross(first, [0., 0., 1.]);
    let size = dot(forward, forward).sqrt();
    if size < 0.99 {
        return no("a driven axle is not level");
    }
    forward = forward.map(|x| x / size);
    let ahead = if forward[0].abs() > 1e-6 {
        forward[0]
    } else {
        forward[1]
    };
    if ahead < 0. {
        forward = forward.map(|x| -x);
    }
    let mut wheels = Vec::new();
    for (axis, mut wheel) in driven {
        let rolls = cross(axis, [0., 0., 1.]);
        let along = dot(rolls, forward);
        if along.abs() < 0.999 {
            return no("the driven axles are not parallel");
        }
        wheel.sense = along.signum();
        wheels.push(wheel);
    }
    let count = fixed_way.len() as f64;
    let middle =
        std::array::from_fn(|i| fixed_way.iter().map(|(_, at)| at[i]).sum::<f64>() / count);
    let side = cross([0., 0., 1.], forward);
    let spread = |way: Point| {
        let all = touching
            .iter()
            .flat_map(|(_, _, s)| s)
            .map(|s| dot(s.at, way));
        all.clone().fold(f64::NEG_INFINITY, f64::max) - all.fold(f64::INFINITY, f64::min)
    };
    let (long, wide) = (spread(forward), spread(side));
    let rolling = Rolling {
        driven: wheels,
        forward,
        middle,
    };
    let sides = rolling.driven.iter().map(|w| dot(sub(w.at, middle), side));
    let turns = sides.clone().any(|y| y > 1e-3) && sides.clone().any(|y| y < -1e-3);
    if !turns {
        return no("no driven wheel on each side of the middle, so it cannot steer");
    }
    // Wheels touch along a line at right angles to `forward`. One such line alone holds nothing up.
    if long < 1e-3 * wide.max(1e-3) {
        return Ok(Class::Balancing(rolling));
    }
    let center = dot(m.center(), forward);
    let ends = touching
        .iter()
        .flat_map(|(_, _, s)| s)
        .map(|s| dot(s.at, forward));
    if center > ends.clone().fold(f64::NEG_INFINITY, f64::max)
        || center < ends.fold(f64::INFINITY, f64::min)
    {
        return no("its mass centre is not above its wheels, so it tips over at rest");
    }
    Ok(Class::Wheeled(rolling))
}

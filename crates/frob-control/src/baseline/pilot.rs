//! One face for the three rules of [`super`]: work out a controller, let it drive the robot's simulation along a
//! course, and find out how far it can be trusted (RC2-14, steps 1 and 6).
use super::{
    Class, Input, Plant, Sensed, Servo, Shift, TABLE, Target, Timing,
    balance::{self, Balancer, NAMES},
    classify,
    course::{Course, Path},
    legs::{self, Walker},
    wheels::{self, Follower},
};
use frob_core::{mechanism::Mechanism, model::Point};
use std::collections::VecDeque;

/// A robot that leans this far from the pose it should hold has fallen.
const FALLEN_RAD: f64 = 0.9;
/// A robot keeps up with its course if it reaches this part of the speed.
const KEEPS_UP: f64 = 0.95;
/// Tests that a search between two bounds may take after the bounds themselves.
const HALVINGS: u32 = 5;

/// A controller that is ready to run.
#[derive(Debug, Clone, PartialEq)]
pub enum Pilot {
    Balancing(Box<Balancer>),
    Rolling(Box<Follower>),
    Walking(Box<Walker>),
}

/// Why there is no controller.
#[derive(Debug, Clone, PartialEq)]
pub enum No {
    /// No rule fits the robot, or its drives cannot hold it. `mode` is then the motion they cannot reach.
    NotSynthesizable {
        reason: String,
        mode: Option<String>,
    },
    /// A rule fits, but its calculation did not come through.
    Failed { reason: String },
}

fn uncovered(reason: String) -> No {
    No::NotSynthesizable { reason, mode: None }
}

/// The parts of a motion that matter, largest first: `tilt 0.98, tilt rate -0.17`.
fn named(direction: &[f64]) -> String {
    let mut parts: Vec<(f64, &str)> = direction.iter().copied().zip(NAMES).collect();
    parts.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
    let most = parts.first().map_or(0., |p| p.0.abs());
    parts
        .iter()
        .filter(|p| p.0.abs() > 0.1 * most)
        .map(|(x, name)| format!("{name} {x:.2}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Classifies the robot and works out the controller of its class.
///
/// # Errors
/// [`No`] says whether no rule fits or a calculation failed.
pub fn synthesize<P: Plant>(
    m: &Mechanism,
    inputs: &[Input],
    timing: Timing,
    gravity: f64,
    friction: f64,
    plant: &mut P,
) -> Result<(Class, Pilot), No> {
    timing.fits(plant.step_s()).map_err(uncovered)?;
    let mut class = classify(m, inputs).map_err(|e| uncovered(e.reason))?;
    if let Class::Wheeled(rolling) | Class::Balancing(rolling) = &mut class {
        let rest = plant
            .place(&Shift::default(), &Shift::default())
            .and_then(|()| plant.sense())
            .map_err(|reason| No::Failed { reason })?;
        rolling.look(rest.quat_wxyz);
    }
    let pilot = match &class {
        Class::Balancing(rolling) => {
            let c = balance::synthesize(m, rolling, inputs, timing, gravity, TABLE.balance, plant);
            Pilot::Balancing(Box::new(c.map_err(|e| match e {
                balance::Fault::OutOfReach { direction, share } => {
                    let mode = named(&direction);
                    No::NotSynthesizable {
                        reason: format!(
                            "the wheels cannot move the robot along one of its motions ({mode}): full drive gives {share:.1e} of it"
                        ),
                        mode: Some(mode),
                    }
                }
                balance::Fault::NotCovered(reason) => uncovered(reason),
                balance::Fault::Failed(reason) => No::Failed { reason },
            })?))
        }
        Class::Wheeled(rolling) => {
            let c = wheels::synthesize(rolling, inputs, timing, gravity, TABLE.wheels, plant);
            Pilot::Rolling(Box::new(c.map_err(|e| match e {
                wheels::Fault::DoesNotTurn { ratio } => No::NotSynthesizable {
                    reason: format!(
                        "it cannot steer: it turns {ratio:.3} times as fast as its wheels ask for"
                    ),
                    mode: Some("heading".into()),
                },
                wheels::Fault::NotCovered(reason) => uncovered(reason),
                wheels::Fault::Failed(reason) => No::Failed { reason },
            })?))
        }
        Class::Legged(feet) | Class::Biped(feet) => {
            let at = (gravity, friction);
            let c = legs::synthesize(m, feet, inputs, timing, at, TABLE.legs, plant);
            Pilot::Walking(Box::new(c.map_err(|e| match e {
                legs::Fault::NotCovered(reason) => uncovered(reason),
                legs::Fault::Failed(reason) => No::Failed { reason },
            })?))
        }
    };
    Ok((class, pilot))
}

impl Class {
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Wheeled(_) => "wheeled",
            Self::Balancing(_) => "balancing",
            Self::Legged(_) => "legged",
            Self::Biped(_) => "biped",
        }
    }

    /// Two feet get the standing controller only.
    #[must_use]
    pub fn travels(&self) -> bool {
        !matches!(self, Self::Biped(_))
    }
}

impl Pilot {
    /// The robot's own length `l`.
    #[must_use]
    pub fn length_m(&self) -> f64 {
        match self {
            Self::Balancing(c) => c.scale.length_m,
            Self::Rolling(c) => c.length_m,
            Self::Walking(c) => c.length_m,
        }
    }

    /// The speed for a course that states none.
    #[must_use]
    pub fn usual_speed(&self, gravity: f64) -> f64 {
        TABLE.pace.speed * (gravity * self.length_m()).sqrt()
    }

    /// Unit vector in the floor along which it moves ahead at rest.
    #[must_use]
    pub fn forward(&self) -> Point {
        match self {
            Self::Balancing(c) => c.forward(),
            Self::Rolling(c) => c.forward(),
            Self::Walking(c) => c.forward(),
        }
    }

    /// Forgets the run before.
    pub fn reset(&mut self) {
        match self {
            Self::Balancing(c) => c.reset(),
            Self::Rolling(_) => {}
            Self::Walking(c) => c.reset(),
        }
    }

    /// Guiding point over the floor, and heading, as a [`Target`] counts them.
    #[must_use]
    pub fn place(&self, now: &Sensed) -> ([f64; 2], f64) {
        match self {
            Self::Balancing(c) => c.place(now),
            Self::Rolling(c) => c.place(now),
            Self::Walking(c) => c.place(now),
        }
    }

    /// Angle between the robot and the pose that it should hold.
    #[must_use]
    pub fn tilt(&self, now: &Sensed) -> f64 {
        match self {
            Self::Balancing(c) => c.tilt(now).abs(),
            Self::Rolling(c) => c.tilt(now),
            Self::Walking(c) => c.tilt(now),
        }
    }

    /// Height of the floor under a place, as far as the controller was told about it.
    #[must_use]
    pub fn floor_m(&self, at: [f64; 2]) -> f64 {
        match self {
            Self::Walking(c) => c.ground().height(at),
            Self::Balancing(_) | Self::Rolling(_) => 0.,
        }
    }

    /// The command for the control period that begins now.
    pub fn command(&mut self, now: &Sensed, target: &Target) -> Vec<f64> {
        match self {
            Self::Balancing(c) => c.command(now, target),
            Self::Rolling(c) => c.command(now, target),
            Self::Walking(c) => c.command(now, target),
        }
    }

    /// The start in which a run begins. A balancer stands with its mass over its axle, leaning by `tilt_rad` more.
    #[must_use]
    pub fn start(&self, tilt_rad: f64) -> Shift {
        match self {
            Self::Balancing(c) => c.leaning(c.lean_rad + tilt_rad),
            _ => Shift::default(),
        }
    }

    /// `length_m` straight ahead from where the robot stands now.
    #[must_use]
    pub fn ahead(&self, now: &Sensed, length_m: f64, speed: f64, gravity: f64) -> Course {
        let (from, heading) = self.place(now);
        Course {
            path: Path::Line { from, heading },
            length_m,
            speed,
            acceleration: TABLE.pace.acceleration * gravity,
            turn_rate: 0.5,
            wait_s: 0.5,
        }
    }
}

/// Brings commands to the drives: once per control period, and only after the delay.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    period: u32,
    delay: u32,
    /// Steps since the last command was due.
    step: u32,
    /// The command that acts now, then those on their way with the steps that they still need.
    queue: VecDeque<(u32, Vec<f64>)>,
}

impl Line {
    /// `idle` acts until the first command arrives.
    #[must_use]
    pub fn new(timing: Timing, step_s: f64, idle: Vec<f64>) -> Self {
        let (period, delay) = timing.steps(step_s);
        Self {
            period,
            delay,
            step: 0,
            queue: VecDeque::from(vec![(0, idle)]),
        }
    }

    /// Whether a control period starts, for which [`Self::send`] brings the command.
    #[must_use]
    pub const fn due(&self) -> bool {
        self.step == 0
    }

    pub fn send(&mut self, command: Vec<f64>) {
        self.queue.push_back((self.delay, command));
    }

    /// What acts during the next step.
    pub fn next_step(&mut self) -> &[f64] {
        self.step = (self.step + 1) % self.period;
        while self.queue.get(1).is_some_and(|(wait, _)| *wait == 0) {
            self.queue.pop_front();
        }
        for (wait, _) in self.queue.iter_mut().skip(1) {
            *wait -= 1;
        }
        &self.queue[0].1
    }

    /// Simulates the control period at whose start `command` was decided.
    ///
    /// # Errors
    /// Whatever the simulation refuses.
    pub fn advance<P: Plant>(&mut self, plant: &mut P, command: Vec<f64>) -> Result<(), String> {
        self.send(command);
        for _ in 0..self.period {
            plant.hold(self.next_step(), 1)?;
        }
        Ok(())
    }
}

/// The input that leaves every joint as it is: no speed, no torque, the present position.
#[must_use]
pub fn idle(inputs: &[Input], now: &Sensed) -> Vec<f64> {
    inputs
        .iter()
        .zip(&now.joints)
        .map(|(i, joint)| match i.servo {
            Servo::Position { .. } => joint.at,
            Servo::Speed { .. } | Servo::Torque { .. } => 0.,
        })
        .collect()
}

/// What came of one run.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Trial {
    /// Simulated time, up to the fall if there was one.
    pub seconds: f64,
    pub fell: bool,
    pub worst_tilt_rad: f64,
    /// Distance between the robot and its place on the course.
    pub mean_error_m: f64,
    pub most_error_m: f64,
    pub end_error_m: f64,
    pub end_speed_m_s: f64,
    /// Straight line from the start to the end.
    pub gone_m: f64,
}

impl Trial {
    /// Upright at the end, close to the end of its course and at rest, all measured in the robot's own length.
    #[must_use]
    pub fn arrived(&self, length_m: f64, gravity: f64) -> bool {
        !self.fell
            && self.most_error_m < 1.5 * length_m
            && self.end_error_m < 0.5 * length_m
            && self.end_speed_m_s < 0.1 * (gravity * length_m).sqrt()
    }
}

/// A robot on its course: where it has to be, what it is told, and how well it does.
#[derive(Debug, Clone, PartialEq)]
pub struct Drive {
    /// Takes a command whenever one is due.
    pub line: Line,
    course: Course,
    period_s: f64,
    /// Height and place at the start.
    height: f64,
    from: [f64; 2],
    readings: u32,
    /// Of the distances between the robot and its place.
    sum: f64,
    trial: Trial,
}

impl Drive {
    /// `now` is the robot at its start.
    #[must_use]
    pub fn new(
        pilot: &Pilot,
        (inputs, timing): (&[Input], Timing),
        step_s: f64,
        course: &Course,
        now: &Sensed,
    ) -> Self {
        Self {
            line: Line::new(timing, step_s, idle(inputs, now)),
            course: course.clone(),
            period_s: f64::from(timing.steps(step_s).0) * step_s,
            height: now.position[2],
            from: pilot.place(now).0,
            readings: 0,
            sum: 0.,
            trial: Trial::default(),
        }
    }

    /// Length of a control period on the grid of the run's steps.
    #[must_use]
    pub const fn period_s(&self) -> f64 {
        self.period_s
    }

    /// Takes the reading with which a control period starts and answers where the robot has to be. Not to be called
    /// again once the robot has fallen.
    pub fn read(&mut self, pilot: &Pilot, now: &Sensed) -> Target {
        let away = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        let out = &mut self.trial;
        out.seconds = f64::from(self.readings) * self.period_s;
        let target = self.course.at(out.seconds);
        let (at, _) = pilot.place(now);
        let tilt = pilot.tilt(now);
        let error = away(at, target.at);
        out.worst_tilt_rad = out.worst_tilt_rad.max(tilt);
        out.most_error_m = out.most_error_m.max(error);
        out.end_error_m = error;
        out.end_speed_m_s = now.velocity[0].hypot(now.velocity[1]);
        out.gone_m = away(at, self.from);
        self.readings += 1;
        self.sum += error;
        out.mean_error_m = self.sum / f64::from(self.readings);
        // Not "greater than": a state that is no number has fallen too.
        let sunk = self.height + pilot.floor_m(at) - now.position[2];
        let stands = tilt < FALLEN_RAD && sunk < 0.5 * pilot.length_m();
        out.fell = !stands;
        target
    }

    /// How it went up to the last reading.
    #[must_use]
    pub const fn trial(&self) -> &Trial {
        &self.trial
    }
}

/// Lets `pilot` drive from `start` along the course and then rest for `rest_s`. `see` gets every control period and ends
/// the run by returning `false`.
///
/// # Errors
/// Whatever the simulation refuses.
pub fn run<P: Plant>(
    pilot: &mut Pilot,
    plant: &mut P,
    how: (&[Input], Timing),
    course: &Course,
    (start, rest_s): (&Shift, f64),
    mut see: impl FnMut(f64, &Sensed, &Target) -> bool,
) -> Result<Trial, String> {
    pilot.reset();
    plant.place(start, &Shift::default())?;
    let mut now = plant.sense()?;
    let mut drive = Drive::new(pilot, how, plant.step_s(), course, &now);
    let periods = ((course.duration_s() + rest_s) / drive.period_s()).ceil() as u32;
    for i in 0..=periods {
        let target = drive.read(pilot, &now);
        let so_far = drive.trial();
        if so_far.fell || i == periods || !see(so_far.seconds, &now, &target) {
            break;
        }
        let command = pilot.command(&now, &target);
        drive.line.advance(plant, command)?;
        now = plant.sense()?;
    }
    Ok(*drive.trial())
}

/// The largest value that passed, and whether anything larger was seen to fail.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Largest {
    /// 0 if not even the smallest passed.
    pub passed: f64,
    /// The smallest value that failed. `None` if the whole range passed.
    pub failed: Option<f64>,
}

/// Halves the way between the largest value that passed and the smallest that failed. It takes for granted that whatever
/// fails also fails for larger values.
fn search(
    range: [f64; 2],
    mut passes: impl FnMut(f64) -> Result<bool, String>,
) -> Result<Largest, String> {
    let [mut low, mut high] = range;
    if passes(high)? {
        return Ok(Largest {
            passed: high,
            failed: None,
        });
    }
    if !passes(low)? {
        return Ok(Largest {
            passed: 0.,
            failed: Some(low),
        });
    }
    for _ in 0..HALVINGS {
        let middle = (low + high) / 2.;
        if passes(middle)? {
            low = middle;
        } else {
            high = middle;
        }
    }
    Ok(Largest {
        passed: low,
        failed: Some(high),
    })
}

/// Whether a robot went as fast as its course where that has its full speed: `seen` is when and where it was there. A
/// course that runs away drags a slower robot along for a while, and the first half of the way may belong to the run-up.
fn keeps_up(seen: &[(f64, [f64; 2])], speed: f64) -> bool {
    match &seen[seen.len() / 2..] {
        [(from, a), .., (to, b)] => {
            (b[0] - a[0]).hypot(b[1] - a[1]) >= KEEPS_UP * speed * (to - from)
        }
        _ => true,
    }
}

/// How far the controller can be trusted on a level or evenly sloped floor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// Tilt from which it gets upright and back to its place, forward and back, the smaller of both. `None` for a robot
    /// that stands by itself.
    pub tilt_rad: Option<Largest>,
    pub speed_m_s: Largest,
    /// Slope that it climbs at its usual speed.
    pub slope_rad: Largest,
    pub runs: u32,
}

/// Tries the controller out: tilts, speeds and slopes, each by halving.
///
/// # Errors
/// Whatever the simulation refuses, and `stopped` if `go_on` says no.
pub fn limits<P: Plant>(
    pilot: &mut Pilot,
    plant: &mut P,
    how: (&[Input], Timing),
    gravity: f64,
    go_on: impl Fn() -> bool,
) -> Result<Limits, String> {
    let length = pilot.length_m();
    let own_speed = (gravity * length).sqrt();
    let upright = pilot.start(0.);
    let forward = pilot.forward();
    let mut runs = 0;
    let mut arrives = |pilot: &mut Pilot, plant: &mut P, start: &Shift, course: &Course| {
        runs += 1;
        let mut fast = Vec::new();
        let trial = run(
            pilot,
            plant,
            how,
            course,
            (start, 3.),
            |t, now, target| {
                if target.speed >= course.speed {
                    fast.push((t, [now.position[0], now.position[1]]));
                }
                go_on()
            },
        )?;
        if go_on() {
            Ok(trial.arrived(length, gravity) && keeps_up(&fast, course.speed))
        } else {
            Err("stopped".to_owned())
        }
    };
    plant.place(&upright, &Shift::default())?;
    let here = plant.sense()?;

    let tilt_rad = if matches!(pilot, Pilot::Balancing(_)) {
        let stay = Course {
            wait_s: 3.,
            ..pilot.ahead(&here, 0., 1., gravity)
        };
        Some(search([0.02, 0.8], |tilt| {
            Ok(arrives(pilot, plant, &pilot.start(tilt), &stay)?
                && arrives(pilot, plant, &pilot.start(-tilt), &stay)?)
        })?)
    } else {
        None
    };
    // Three seconds at full speed besides the ramps.
    let speed_m_s = search([0.05 * own_speed, 2. * own_speed], |speed| {
        let ramps = speed * speed / (TABLE.pace.acceleration * gravity);
        let course = pilot.ahead(&here, 3. * speed + ramps, speed, gravity);
        arrives(pilot, plant, &upright, &course)
    })?;
    let usual = pilot.usual_speed(gravity);
    let climb = pilot.ahead(&here, 6. * length, usual, gravity);
    let slope_rad = search([0.02, 0.7], |slope| {
        plant.slope(forward, slope)?;
        arrives(pilot, plant, &upright, &climb)
    });
    plant.slope(forward, 0.)?;
    Ok(Limits {
        tilt_rad,
        speed_m_s,
        slope_rad: slope_rad?,
        runs,
    })
}

#[cfg(test)]
mod tests {
    use super::super::JointState;
    use super::*;

    /// Remembers what acted for how long.
    struct Tape(Vec<(f64, u32)>);

    impl Plant for Tape {
        fn place(&mut self, _: &Shift, _: &Shift) -> Result<(), String> {
            Ok(())
        }
        fn hold(&mut self, command: &[f64], steps: u32) -> Result<(), String> {
            match self.0.last_mut() {
                Some((last, count)) if *last == command[0] => *count += steps,
                _ => self.0.push((command[0], steps)),
            }
            Ok(())
        }
        fn sense(&mut self) -> Result<Sensed, String> {
            Err("nothing to sense".into())
        }
        fn step_s(&self) -> f64 {
            0.002
        }
    }

    fn tape(period_s: f64, delay_s: f64, commands: u32) -> Vec<(f64, u32)> {
        let timing = Timing { period_s, delay_s };
        let mut plant = Tape(Vec::new());
        let mut line = Line::new(timing, plant.step_s(), vec![0.]);
        for i in 1..=commands {
            line.advance(&mut plant, vec![f64::from(i)]).unwrap();
        }
        plant.0
    }

    #[test]
    fn a_command_acts_after_the_delay_and_for_one_period() {
        // 10 steps per period. Without a delay each command acts at once.
        assert_eq!(tape(0.02, 0., 3), [(1., 10), (2., 10), (3., 10)]);
        // 4 steps late: the idle command fills the gap, and the last one is cut by the end of the run.
        assert_eq!(tape(0.02, 0.008, 3), [(0., 4), (1., 10), (2., 10), (3., 6)]);
        // Two and a half periods late: three commands are on their way at once.
        assert_eq!(tape(0.02, 0.05, 4), [(0., 25), (1., 10), (2., 5)]);
        // Exactly one period late.
        assert_eq!(tape(0.02, 0.02, 3), [(0., 10), (1., 10), (2., 10)]);
    }

    #[test]
    fn idle_keeps_a_servo_where_its_joint_is() {
        let servo = |servo| Input { link: 1, servo };
        let inputs = [
            servo(Servo::Position {
                stiffness: 240.,
                damping: 6.,
            }),
            servo(Servo::Speed { gain: 0.4 }),
            servo(Servo::Torque { gear: 2. }),
        ];
        let now = Sensed {
            position: [0.; 3],
            quat_wxyz: [1., 0., 0., 0.],
            velocity: [0.; 3],
            spin: [0.; 3],
            joints: vec![JointState { at: 0.7, rate: 0. }; 3],
        };
        assert_eq!(idle(&inputs, &now), [0.7, 0., 0.]);
    }

    #[test]
    fn a_search_brackets_the_edge_and_says_when_it_saw_none() {
        let mut tried = 0;
        let found = search([1., 9.], |x| {
            tried += 1;
            Ok(x < 5.3)
        })
        .unwrap();
        let failed = found.failed.unwrap();
        assert!(found.passed < 5.3 && 5.3 <= failed, "{found:?}");
        assert!((failed - found.passed - 8. / 32.).abs() < 1e-12);
        assert_eq!(tried, 7);
        let all = search([1., 9.], |_| Ok(true)).unwrap();
        assert_eq!((all.passed, all.failed), (9., None));
        let none = search([1., 9.], |_| Ok(false)).unwrap();
        assert_eq!((none.passed, none.failed), (0., Some(1.)));
        assert!(search([1., 9.], |_| Err("stopped".into())).is_err());
    }

    #[test]
    fn a_robot_that_its_course_leaves_behind_does_not_keep_up() {
        // It starts late and then goes at `pace`.
        let way = |pace: f64| -> Vec<(f64, [f64; 2])> {
            (0..100)
                .map(|k| {
                    let t = f64::from(k) * 0.02;
                    let x = pace * (t - 0.3).max(0.);
                    (t, [0.6 * x, 0.8 * x])
                })
                .collect()
        };
        assert!(keeps_up(&way(0.4), 0.4));
        assert!(!keeps_up(&way(0.37), 0.4));
        // A robot that is to stay, or whose course is too short for its speed, has nothing to keep up with.
        assert!(keeps_up(&[], 0.4) && keeps_up(&[(1., [0.; 2])], 0.4));
    }

    #[test]
    fn a_time_between_two_steps_is_refused_and_not_rounded() {
        let fits = |period_s, delay_s| Timing { period_s, delay_s }.fits(0.002);
        fits(0.02, 0.).unwrap();
        fits(0.002, 0.02).unwrap();
        for (period_s, delay_s, name) in [
            (0.005, 0., "control period of 5 ms"),
            (0.0005, 0., "control period of 0.5 ms"),
            (0.02, 0.003, "control delay of 3 ms"),
            (f64::NAN, 0., "control period"),
        ] {
            let e = fits(period_s, delay_s).unwrap_err();
            assert!(e.contains(name) && e.contains("steps of 2 ms"), "{e}");
        }
    }

    #[test]
    fn a_motion_out_of_reach_is_named_by_its_large_parts() {
        let mut direction = [0.; NAMES.len()];
        direction[1] = -0.2;
        direction[4] = 0.98;
        direction[0] = 0.01;
        let text = named(&direction);
        assert_eq!(text, format!("{} 0.98, {} -0.20", NAMES[4], NAMES[1]));
    }

    #[test]
    fn a_run_that_ends_off_its_course_has_not_arrived() {
        let good = Trial {
            most_error_m: 0.1,
            end_error_m: 0.01,
            ..Trial::default()
        };
        assert!(good.arrived(0.3, 9.81));
        for bad in [
            Trial { fell: true, ..good },
            Trial {
                most_error_m: 0.5,
                ..good
            },
            Trial {
                end_error_m: 0.2,
                ..good
            },
            Trial {
                end_speed_m_s: 0.3,
                ..good
            },
            Trial {
                end_error_m: f64::NAN,
                ..good
            },
        ] {
            assert!(!bad.arrived(0.3, 9.81), "{bad:?}");
        }
    }
}

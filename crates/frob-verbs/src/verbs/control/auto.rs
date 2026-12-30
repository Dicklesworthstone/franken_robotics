//! What acts on a robot scene during a run: constant values, or with `--controller auto` the baseline controller that
//! `control synth` makes for the robot (RC2-14).
use super::{
    plant::{Eyes, Simulated},
    synth,
};
use crate::{
    envelope::{HandlerFault, Tree},
    handlers::{
        design::real,
        sim_run::{
            scene::{Floor, RobotInput, step_length},
            stack_guard::{object, text},
        },
    },
    operator::argument_fields,
};
use frob_control::baseline::{
    Input, Plant, Sensed, Timing,
    course::{Course, Path},
    ground::Ground,
    pilot::{self, Drive, No, Pilot, Trial},
};
use frob_core::refusal::Repair;
use frob_fsim::referee::{
    Rational, RefereeRefusal,
    batch::BatchControl,
    scene::{RefereeScene, SceneOptions, SceneStep},
};
use frob_scene::terrain::World;
use std::{
    f64::consts::{PI, TAU},
    sync::Arc,
};

/// The value of `--controller` that asks for it.
pub(in crate::handlers) const AUTO: &str = "auto";
/// What the robot is told without a mission: straight ahead at its usual speed until the run ends.
const AHEAD: &str = "ahead";
/// In a generated world: straight ahead at its usual speed, and to a stop at the world's goal.
const GOAL: &str = "goal";

pub(in crate::handlers) enum Control {
    /// One value for every control input.
    Constant(Vec<f64>),
    Auto(Box<Auto>),
}

impl Control {
    /// What acts on the robot of `scene` for the next `steps` steps: `constant`, or `baseline` if there is one.
    pub(in crate::handlers) fn new(
        scene: &mut RefereeScene,
        constant: Vec<f64>,
        baseline: Option<&Arc<Baseline>>,
        steps: f64,
    ) -> Result<Self, RefereeRefusal> {
        let Some(baseline) = baseline else {
            return Ok(Self::Constant(constant));
        };
        let seconds = steps * scene.facts().step_s;
        baseline.set_off(scene, seconds)
    }

    /// Identity and task of the controller, as the run's manifest states them.
    pub(in crate::handlers) fn identity(&self) -> Option<(&str, &str)> {
        match self {
            Self::Constant(_) => None,
            Self::Auto(auto) => Some(auto.of.identity()),
        }
    }

    /// The constant value of every input in `names`, as the manifest states it.
    pub(in crate::handlers) fn named(&self, names: &[String]) -> Vec<(String, f64)> {
        match self {
            Self::Constant(values) => names.iter().cloned().zip(values.iter().copied()).collect(),
            Self::Auto(_) => Vec::new(),
        }
    }

    /// How the robot kept to its course, and whether it fell.
    pub(in crate::handlers) fn drive(&self) -> Option<(Tree, bool)> {
        match self {
            Self::Constant(_) => None,
            Self::Auto(auto) => {
                let trial = auto.drive.trial();
                Some((went(trial), trial.fell))
            }
        }
    }
}

impl BatchControl for Control {
    fn step(&mut self, scene: &mut RefereeScene, h: Rational) -> Result<SceneStep, RefereeRefusal> {
        match self {
            Self::Constant(control) => scene.step(control, h),
            Self::Auto(auto) => {
                let control = auto.next_step(scene)?;
                scene.step(control, h)
            }
        }
    }

    fn end(&mut self, scene: &mut RefereeScene) -> Result<(), RefereeRefusal> {
        match self {
            Self::Constant(_) => Ok(()),
            Self::Auto(auto) => auto.end(scene),
        }
    }
}

/// Where a mission sends a robot, in the axes of the scene.
pub(in crate::handlers) struct Errand {
    /// The corners of its way, the first where it starts. With fewer than two it stands.
    pub corners: Vec<[f64; 2]>,
    /// Its usual ones if the mission states none.
    pub speed_m_s: Option<f64>,
    pub acceleration_m_s2: Option<f64>,
    /// Where the generated world starts.
    pub world: [f64; 2],
}

/// Directions closer than this are one.
const SAME_WAY_RAD: f64 = 1e-9;
/// A robot that has to turn before it sets off is told to go this far first, because a course turns only at corners.
const BEFORE_A_TURN_M: f64 = 1e-3;

/// The path of an errand for a guiding point at `at`, and its length.
fn path_of(corners: &[[f64; 2]], (at, heading): ([f64; 2], f64)) -> (Path, f64) {
    let mut points: Vec<[f64; 2]> = corners
        .iter()
        .map(|p| [0, 1].map(|i| p[i] - corners[0][i] + at[i]))
        .collect();
    let legs = points
        .windows(2)
        .map(|w| [w[1][0] - w[0][0], w[1][1] - w[0][1]]);
    let length = legs.clone().map(|[x, y]| x.hypot(y)).sum();
    let first = legs.map(|[x, y]| y.atan2(x)).next();
    let first = first.filter(|_| length > 0.).unwrap_or(heading);
    let off = (first - heading + PI).rem_euclid(TAU) - PI;
    if off.abs() > SAME_WAY_RAD {
        let (y, x) = heading.sin_cos();
        let start = [at[0] + BEFORE_A_TURN_M * x, at[1] + BEFORE_A_TURN_M * y];
        points.insert(1, start);
    } else if points.len() < 3 {
        let straight = Path::Line {
            from: at,
            heading: first,
        };
        return (straight, length);
    }
    (Path::Corners(points), length)
}

/// How far from an edge a foot has the stated height below it: it must not touch the face, and not rest on the rounding.
fn clear_of_edges(world: &World, foot_radius_m: f64) -> f64 {
    let rounding = world.edges_m().map_or(0., |[_, greatest]| greatest);
    foot_radius_m.max(rounding)
}

/// How the time between two decisions came about: a template states it, a file from elsewhere does not.
#[derive(Clone, Copy)]
pub(in crate::handlers) enum Decides {
    Design(Timing),
    Default(Timing),
}

impl Decides {
    /// What a file from elsewhere says nothing about. A template has its own fields for it, with the same defaults.
    pub(in crate::handlers) const IMPORTED: Self = Self::Default(Timing {
        period_s: 0.02,
        delay_s: 0.,
    });

    pub(super) const fn timing(self) -> Timing {
        match self {
            Self::Design(timing) | Self::Default(timing) => timing,
        }
    }

    /// As a run with steps of `step_s` can keep it. What a design states stays, and is refused where it does not fit.
    pub(super) fn settled(self, step_s: f64) -> Self {
        match self {
            Self::Design(_) => self,
            Self::Default(timing) => {
                let (period, delay) = timing.steps(step_s);
                let [period_s, delay_s] = [period, delay].map(|n| f64::from(n) * step_s);
                Self::Default(Timing { period_s, delay_s })
            }
        }
    }

    pub(super) fn describe(self) -> Tree {
        let timing = self.timing();
        object([
            ("period_s", real(timing.period_s)),
            ("delay_s", real(timing.delay_s)),
            (
                "from",
                text(match self {
                    Self::Design(_) => "design",
                    Self::Default(_) => "default",
                }),
            ),
        ])
    }
}

/// The baseline controller of one robot. Every run of the robot sets off with an [`Auto`] of its own.
#[derive(Clone)]
pub(in crate::handlers) struct Baseline {
    id: String,
    class: &'static str,
    decides: Decides,
    speed_m_s: f64,
    gravity: f64,
    step_s: f64,
    pilot: Pilot,
    inputs: Vec<Input>,
    eyes: Eyes,
    /// The way to the goal of a generated world.
    goal_m: Option<f64>,
    knows: Knows,
}

/// What the controller is told about the floor. It does not measure it.
#[derive(Clone)]
enum Knows {
    /// There is nothing to know.
    Level,
    /// Where the floor changes its height, and how far a foot must stay away from there.
    Steps(Vec<(f64, f64)>, f64),
    /// It goes as on a level floor.
    Nothing,
}

impl Knows {
    fn about(floor: &Floor, pilot: &Pilot, foot_radius_m: Option<f64>) -> Self {
        let Floor::World(terrain) = floor else {
            return Self::Level;
        };
        match (terrain.world.steps(), pilot, foot_radius_m) {
            (Some(steps), ..) if steps.is_empty() => Self::Level,
            (Some(steps), Pilot::Walking(_), Some(radius)) => {
                Self::Steps(steps, clear_of_edges(&terrain.world, radius))
            }
            _ => Self::Nothing,
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Level => "level",
            Self::Steps(..) => "known",
            Self::Nothing => "unknown",
        }
    }
}

fn goal(floor: &Floor) -> Option<f64> {
    match floor {
        Floor::Level(_) => None,
        Floor::World(terrain) => Some(terrain.world.goal_m()),
    }
}

impl Baseline {
    /// Works the controller out on simulations of its own, on a level floor with the friction of this one. There is no
    /// trial drive and no search for limits: `control synth` has those.
    pub(in crate::handlers) fn new(
        robot: &RobotInput,
        floor: &Floor,
        options: &SceneOptions,
    ) -> Result<Arc<Self>, HandlerFault> {
        let friction = floor.friction();
        let level = Floor::Level(friction);
        let alone = robot.standing(None, options, None)?.scene;
        let scene = robot.standing(Some(&level), options, None)?.scene;
        let gravity = synth::gravity(&scene)?;
        let step_s = scene.facts().step_s;
        let (_, _, step) = step_length(step_s)?;
        let profile = synth::describe_profile(scene.profile());
        let decides = robot.decides.settled(step_s);
        let timing = decides.timing();
        let make = || -> Result<_, String> {
            let mechanism = alone.mechanism()?;
            let mut plant = Simulated::new(scene, step)?;
            let links: Vec<String> = mechanism.links.iter().map(|l| l.name.clone()).collect();
            let inputs = plant.inputs(&links)?;
            let (class, pilot) =
                pilot::synthesize(&mechanism, &inputs, timing, gravity, friction, &mut plant)
                    .map_err(|no| match no {
                        No::NotSynthesizable { reason, .. } | No::Failed { reason } => reason,
                    })?;
            Ok((class, pilot, plant, inputs))
        };
        let (class, pilot, plant, inputs) = make().map_err(none)?;
        let speed = pilot.usual_speed(gravity);
        let id = synth::identity(
            &robot.model_id,
            profile,
            decides.describe(),
            (gravity, friction),
            synth::gains(&pilot),
        )?;
        Ok(Arc::new(Self {
            id,
            class: class.name(),
            decides,
            speed_m_s: if class.travels() { speed } else { 0. },
            gravity,
            step_s: plant.step_s(),
            knows: Knows::about(floor, &pilot, robot.foot_radius_m),
            goal_m: goal(floor),
            pilot,
            inputs,
            eyes: plant.into_eyes(),
        }))
    }

    /// This controller on `floor`, in a run of steps of `step_s`. On floors of one friction it is the same controller
    /// and only knows more, so many worlds need it made once.
    pub(in crate::handlers) fn told(
        &self,
        floor: &Floor,
        foot_radius_m: Option<f64>,
        step_s: f64,
    ) -> Arc<Self> {
        Arc::new(Self {
            knows: Knows::about(floor, &self.pilot, foot_radius_m),
            goal_m: goal(floor),
            step_s,
            ..self.clone()
        })
    }

    /// The robot of `scene`, which stands as [`RobotInput::standing`] sets it down, sets off for `seconds`. Speeds that
    /// it has already stay.
    fn set_off(
        self: &Arc<Self>,
        scene: &mut RefereeScene,
        seconds: f64,
    ) -> Result<Control, RefereeRefusal> {
        self.stand(scene)?;
        let now = self.eyes.sense(scene)?;
        // Without a goal the course ends after the run does, so that the robot is on its way all the time.
        let way = self.speed_m_s * seconds;
        let way = self.goal_m.map_or(way, |goal| way.min(goal));
        let mut course = self.pilot.ahead(&now, way, self.speed_m_s, self.gravity);
        if self.goal_m.is_some() && self.speed_m_s > 0. {
            // The way through a world goes along its x, wherever the robot looks.
            (course.path, course.length_m) =
                path_of(&[[0., 0.], [way, 0.]], self.pilot.place(&now));
        }
        let world = [now.position[0], now.position[1]];
        Ok(self.depart(world, &course, &now))
    }

    /// Puts a robot that was just set down into the pose in which it rests: a balancer with its mass over its axle.
    pub(in crate::handlers) fn stand(
        &self,
        scene: &mut RefereeScene,
    ) -> Result<(), RefereeRefusal> {
        self.eyes.lean(scene, &self.pilot.start(0.))
    }

    /// Whether the robot has to stay upright on a slope, and does not lean with it.
    pub(in crate::handlers) const fn balances(&self) -> bool {
        matches!(self.pilot, Pilot::Balancing(_))
    }

    /// The point over the floor that the controller guides, and the heading of the robot.
    pub(in crate::handlers) fn place(
        &self,
        scene: &mut RefereeScene,
    ) -> Result<([f64; 2], f64), RefereeRefusal> {
        Ok(self.pilot.place(&self.eyes.sense(scene)?))
    }

    /// The robot sets off on its errand from where it stands now.
    pub(in crate::handlers) fn send(
        self: &Arc<Self>,
        scene: &mut RefereeScene,
        errand: &Errand,
    ) -> Result<Control, RefereeRefusal> {
        let now = self.eyes.sense(scene)?;
        // A robot of a class that cannot travel stands, whatever it is told.
        let travels = self.speed_m_s > 0.;
        let speed = errand.speed_m_s.unwrap_or(self.speed_m_s);
        let mut course = self.pilot.ahead(&now, 0., speed, self.gravity);
        if travels && errand.corners.len() > 1 {
            (course.path, course.length_m) = path_of(&errand.corners, self.pilot.place(&now));
        }
        if let Some(acceleration) = errand.acceleration_m_s2 {
            course.acceleration = acceleration;
        }
        Ok(self.depart(errand.world, &course, &now))
    }

    fn depart(self: &Arc<Self>, world: [f64; 2], course: &Course, now: &Sensed) -> Control {
        let mut pilot = self.pilot.clone();
        pilot.reset();
        if let (Pilot::Walking(walker), Knows::Steps(edges, margin_m)) = (&mut pilot, &self.knows) {
            walker.know(Ground {
                from: world,
                along: [1., 0.],
                edges: edges.clone(),
                margin_m: *margin_m,
            });
        }
        let how = (&self.inputs[..], self.decides.timing());
        let drive = Drive::new(&pilot, how, self.step_s, course, now);
        Control::Auto(Box::new(Auto {
            of: Arc::clone(self),
            pilot,
            drive,
            let_go: None,
        }))
    }

    pub(in crate::handlers) fn identity(&self) -> (&str, &str) {
        (&self.id, self.course())
    }

    fn course(&self) -> &'static str {
        self.goal_m.map_or(AHEAD, |_| GOAL)
    }

    pub(in crate::handlers) fn describe(&self) -> Tree {
        object([
            ("id", text(&self.id)),
            ("class", text(self.class)),
            ("timing", self.decides.describe()),
            ("course", text(self.course())),
            ("terrain", text(self.knows.name())),
            ("speed_m_s", real(self.speed_m_s)),
            ("note", text(synth::NOTE)),
        ])
    }
}

/// One robot on its way.
pub(in crate::handlers) struct Auto {
    of: Arc<Baseline>,
    pilot: Pilot,
    drive: Drive,
    /// The robot has fallen, and this acts on its joints for the rest of the run.
    let_go: Option<Vec<f64>>,
}

impl Auto {
    fn next_step(&mut self, scene: &mut RefereeScene) -> Result<&[f64], RefereeRefusal> {
        if self.drive.line.due() {
            let command = if let Some(idle) = &self.let_go {
                idle.clone()
            } else {
                let now = self.of.eyes.sense(scene)?;
                let target = self.drive.read(&self.pilot, &now);
                if self.drive.trial().fell {
                    let idle = pilot::idle(&self.of.inputs, &now);
                    self.let_go = Some(idle.clone());
                    idle
                } else {
                    self.pilot.command(&now, &target)
                }
            };
            self.drive.line.send(command);
        }
        Ok(self.drive.line.next_step())
    }

    /// The reading at the very end, if the run ends with a control period.
    fn end(&mut self, scene: &mut RefereeScene) -> Result<(), RefereeRefusal> {
        if self.let_go.is_none() && self.drive.line.due() {
            let now = self.of.eyes.sense(scene)?;
            self.drive.read(&self.pilot, &now);
        }
        Ok(())
    }
}

fn went(trial: &Trial) -> Tree {
    object([
        ("fell", Tree::Bool(trial.fell)),
        ("seconds", real(trial.seconds)),
        ("gone_m", real(trial.gone_m)),
        ("mean_error_m", real(trial.mean_error_m)),
        ("most_error_m", real(trial.most_error_m)),
        ("worst_tilt_rad", real(trial.worst_tilt_rad)),
    ])
}

/// A run cannot start without its controller.
fn none(reason: String) -> HandlerFault {
    let mut fields = argument_fields("controller", &reason);
    fields.observed = AUTO.into();
    fields.required = "a robot for which the baseline has a rule".into();
    fields.repairs = vec![Repair::with_detail(
        "frob control synth <robot file> --key <key> --json",
        "names the class of the robot, the motion that cannot be controlled, and why",
    )];
    HandlerFault::Refused {
        code: "FROB-REF-421".into(),
        fields,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frob_scene::terrain::Family;

    fn turn(deg: f64) -> f64 {
        deg.to_radians()
    }

    #[test]
    fn the_path_of_an_errand_starts_at_the_guiding_point() {
        // The body stands at (1, 2), and its controller guides a point 160 mm behind.
        let at = [0.84, 2.];
        let (path, length) = path_of(&[[1., 2.], [4., 2.]], (at, 0.));
        let straight = Path::Line {
            from: at,
            heading: 0.,
        };
        assert_eq!((path, length), (straight, 3.));

        let (path, length) = path_of(&[[1., 2.], [4., 2.], [4., 6.]], (at, 0.));
        let Path::Corners(points) = path else {
            panic!("{path:?}");
        };
        assert_eq!((points.len(), points[0], length), (3, at, 7.));
        assert!((points[2][0] - 3.84).abs() < 1e-12 && points[2][1] == 6.);
    }

    #[test]
    fn a_foot_keeps_off_the_rounding_of_a_step() {
        let clear = |nosing: &str| {
            let set = [("nosing_radius", nosing), ("rise", "150mm")];
            let world = World::new(Family::Stairs, 1, &set, &[]).unwrap();
            clear_of_edges(&world, 0.02)
        };
        assert_eq!((clear("2mm"), clear("50mm")), (0.02, 0.05));
        let flat = World::new(Family::Flat, 1, &[], &[]).unwrap();
        assert_eq!(clear_of_edges(&flat, 0.02), 0.02);
    }

    /// A run cannot decide between two steps. What nobody stated moves to whole ones, and what a design states does not.
    #[test]
    fn only_a_default_timing_moves_to_whole_steps() {
        let told = Timing {
            period_s: 0.02,
            delay_s: 0.004,
        };
        for (step_s, period_s) in [(0.002, 0.02), (0.003, 0.021), (0.05, 0.05)] {
            let design = Decides::Design(told).settled(step_s).timing();
            assert_eq!(design, told);
            let timing = Decides::Default(told).settled(step_s).timing();
            assert!((timing.period_s - period_s).abs() < 1e-12, "{timing:?}");
            timing.fits(step_s).unwrap();
            timing.fits(step_s / 2.).unwrap();
        }
    }

    #[test]
    fn a_robot_that_looks_aside_turns_before_it_sets_off() {
        let (path, length) = path_of(&[[0., 0.], [3., 0.]], ([0., 0.], turn(90.)));
        let Path::Corners(points) = path else {
            panic!("{path:?}");
        };
        assert_eq!((points.len(), length), (3, 3.));
        assert!(points[1][0].abs() < 1e-12 && points[1][1] == BEFORE_A_TURN_M);
        // Half a turn is one, on either side of the cut.
        for heading in [turn(180.), turn(-180.)] {
            let (path, _) = path_of(&[[0., 0.], [3., 0.]], ([0., 0.], heading));
            assert!(matches!(path, Path::Corners(p) if p.len() == 3));
        }
        for heading in [0., turn(360.)] {
            let (path, _) = path_of(&[[0., 0.], [3., 0.]], ([0., 0.], heading));
            assert!(matches!(path, Path::Line { .. }), "{heading}");
        }
    }
}

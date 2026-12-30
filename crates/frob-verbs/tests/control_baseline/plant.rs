//! The referee as the [`Plant`] of the synthesis (RC2-14).
use frob_control::baseline::{
    Input, JointState, Plant, Sensed, Servo, Shift, Timing, ground::Ground,
};
use frob_design::Design;
use frob_fsim::{
    mechanism::Mechanism,
    model::Point,
    referee::{
        Rational, RefereeState,
        scene::{
            RefereeScene, SceneOptions,
            drive::{InputKind, SceneInput},
        },
    },
};

/// A robot on its floor. Every start is the pose in which it was handed over.
pub struct Simulated {
    pub scene: RefereeScene,
    scene_inputs: Vec<SceneInput>,
    base: String,
    start: RefereeState,
    step: Rational,
    step_s: f64,
}

impl Simulated {
    pub fn new(scene: RefereeScene, step: Rational) -> Result<Self, String> {
        let scene_inputs = scene.inputs()?;
        let base = scene
            .facts()
            .link_names
            .first()
            .cloned()
            .ok_or("a robot without links")?;
        let step_s = step.to_f64().ok_or("no step length")?;
        let start = scene.state();
        Ok(Self {
            scene,
            scene_inputs,
            base,
            start,
            step,
            step_s,
        })
    }

    /// The inputs as the synthesis counts them: by the link of the mechanism that moves.
    pub fn inputs(&self, links: &[String]) -> Result<Vec<Input>, String> {
        self.scene_inputs
            .iter()
            .map(|i| {
                let name = &self.scene.facts().link_names[i.link as usize];
                let link = links
                    .iter()
                    .position(|l| l == name)
                    .ok_or_else(|| format!("no link `{name}`"))?;
                let servo = match i.kind {
                    InputKind::Speed { gain } => Servo::Speed { gain },
                    InputKind::Position { stiffness, damping } => {
                        Servo::Position { stiffness, damping }
                    }
                    InputKind::Effort { gear } => Servo::Torque { gear },
                };
                Ok(Input { link, servo })
            })
            .collect()
    }
}

impl Plant for Simulated {
    fn place(&mut self, offset: &Shift, rate: &Shift) -> Result<(), String> {
        self.scene
            .start_near(
                &self.start,
                &self.scene_inputs,
                (offset.base, offset.turn, &offset.joints),
                (rate.base, rate.turn, &rate.joints),
            )
            .map_err(|e| e.to_string())
    }

    fn hold(&mut self, command: &[f64], steps: u32) -> Result<(), String> {
        for _ in 0..steps {
            self.scene
                .step(command, self.step)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn sense(&mut self) -> Result<Sensed, String> {
        let m = self
            .scene
            .link_motion(&self.base)
            .map_err(|e| e.to_string())?;
        let joints = self.scene.input_readings(&self.scene_inputs);
        Ok(Sensed {
            position: m.position_m,
            quat_wxyz: m.quat_wxyz,
            velocity: m.linear_m_s,
            spin: m.angular_rad_s,
            joints: joints
                .into_iter()
                .map(|(at, rate)| JointState { at, rate })
                .collect(),
        })
    }

    fn step_s(&self) -> f64 {
        self.step_s
    }

    fn slope(&mut self, uphill: Point, angle: f64) -> Result<(), String> {
        self.scene.slope(uphill, angle).map_err(|e| e.to_string())
    }
}

/// A design on a level floor, ready for the synthesis.
pub struct Standing {
    pub m: Mechanism,
    pub sim: Simulated,
    pub inputs: Vec<Input>,
    pub timing: Timing,
}

pub const STEPS: u32 = 5;
pub const GOING_M: f64 = 0.28;
/// Landing behind the last edge.
const LANDING_M: f64 = 4.;
/// Radius of the edges.
const NOSING_M: f64 = 0.002;

/// Five steps ahead of a robot at the origin, their first edge at `first_m`. They stand on the floor at `floor`.
fn stairs(rise: f64, first_m: f64, floor: f64, friction: f64) -> String {
    let surface = format!(r#"friction="{friction} 0 0" priority="1""#);
    let end = first_m + f64::from(STEPS - 1) * GOING_M + LANDING_M;
    let mut out = String::new();
    for k in 0..STEPS {
        let front = first_m + f64::from(k) * GOING_M;
        let bottom = floor + f64::from(k) * rise;
        let round = [front + NOSING_M, bottom + rise - NOSING_M];
        // Below the rounded edge, then above it, then the edge itself, as in the referee's own sill.
        for (from, low, high) in [(front, bottom, round[1]), (round[0], bottom, bottom + rise)] {
            let (x, z) = ((from + end) / 2., (low + high) / 2.);
            out += &format!(
                r#"<geom type="box" pos="{x} 0 {z}" size="{} 1 {}" {surface}/>"#,
                (end - from) / 2.,
                (high - low) / 2.
            );
        }
        out += &format!(
            r#"<geom type="capsule" fromto="{0} -1 {1} {0} 1 {1}" size="{NOSING_M}" {surface}/>"#,
            round[0], round[1]
        );
    }
    out
}

/// What the walker is told about [`stairs`].
pub fn known(rise: f64, first_m: f64, foot_radius_m: f64) -> Ground {
    Ground {
        from: [0.; 2],
        along: [1., 0.],
        edges: (0..STEPS)
            .map(|k| (first_m + f64::from(k) * GOING_M, f64::from(k + 1) * rise))
            .collect(),
        margin_m: foot_radius_m,
    }
}

/// `steps` is the rise of five stairs and the distance of the first edge.
///
/// # Errors
/// Says why the design cannot be built or loaded.
pub fn stand(
    design: &Design,
    friction: f64,
    steps: Option<(f64, f64)>,
) -> Result<Standing, Box<dyn std::error::Error + Send + Sync>> {
    let robot = design.compile(true).map_err(|e| e.to_string())?;
    let m = robot.mechanism();
    let mut scene = RefereeScene::from_model(&robot, &SceneOptions::default())?;
    let floor = scene.lowest_point_m()?.ok_or("no shapes")?;
    if let Some((rise, first_m)) = steps {
        let xml = robot.mjcf().map_err(|e| e.to_string())?;
        let world = format!("<worldbody>{}", stairs(rise, first_m, floor, friction));
        let xml = xml.replacen("<worldbody>", &world, 1);
        scene = RefereeScene::from_mjcf(&xml, &SceneOptions::default())?;
    }
    scene.add_ground(floor, friction)?;
    let step = Rational::new(1, (1. / scene.facts().step_s).round() as u64).ok_or("step")?;
    let sim = Simulated::new(scene, step)?;
    let links: Vec<String> = m.links.iter().map(|l| l.name.clone()).collect();
    let inputs = sim.inputs(&links)?;
    let timing = Timing {
        period_s: robot.components.control_period_s,
        delay_s: robot.components.control_delay_s,
    };
    Ok(Standing {
        m,
        sim,
        inputs,
        timing,
    })
}

//! The referee as the [`Plant`] of a baseline controller (RC2-14).
use frob_control::baseline::{Input, JointState, Plant, Sensed, Servo, Shift};
use frob_fsim::{
    model::Point,
    referee::{
        Rational, RefereeRefusal, RefereeState,
        scene::{
            RefereeScene,
            drive::{InputKind, SceneInput},
        },
    },
};

/// What a controller sees of the robot in a scene.
#[derive(Clone)]
pub(super) struct Eyes {
    inputs: Vec<SceneInput>,
    base: String,
}

impl Eyes {
    fn of(scene: &RefereeScene) -> Result<Self, String> {
        Ok(Self {
            inputs: scene.inputs()?,
            base: scene
                .facts()
                .link_names
                .first()
                .cloned()
                .ok_or("a robot without links")?,
        })
    }

    /// Moves the robot by `offset` from where it is. What it does already goes on.
    pub(super) fn lean(
        &self,
        scene: &mut RefereeScene,
        offset: &Shift,
    ) -> Result<(), RefereeRefusal> {
        let still = Shift::default();
        scene.start_near(
            &scene.state(),
            &self.inputs,
            (offset.base, offset.turn, &offset.joints),
            (still.base, still.turn, &still.joints),
        )
    }

    pub(super) fn sense(&self, scene: &mut RefereeScene) -> Result<Sensed, RefereeRefusal> {
        let m = scene.link_motion(&self.base)?;
        let joints = scene.input_readings(&self.inputs);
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
}

/// A robot on its floor. Every start is the pose in which it was handed over.
pub(super) struct Simulated {
    scene: RefereeScene,
    eyes: Eyes,
    start: RefereeState,
    step: Rational,
    step_s: f64,
}

impl Simulated {
    pub(super) fn new(scene: RefereeScene, step: Rational) -> Result<Self, String> {
        let eyes = Eyes::of(&scene)?;
        let step_s = step.to_f64().ok_or("no step length")?;
        let start = scene.state();
        Ok(Self {
            scene,
            eyes,
            start,
            step,
            step_s,
        })
    }

    pub(super) fn into_eyes(self) -> Eyes {
        self.eyes
    }

    /// The inputs as the synthesis counts them: by the link of the mechanism that moves.
    pub(super) fn inputs(&self, links: &[String]) -> Result<Vec<Input>, String> {
        self.eyes
            .inputs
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
                &self.eyes.inputs,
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
        self.eyes.sense(&mut self.scene).map_err(|e| e.to_string())
    }

    fn step_s(&self) -> f64 {
        self.step_s
    }

    fn slope(&mut self, uphill: Point, angle: f64) -> Result<(), String> {
        self.scene.slope(uphill, angle).map_err(|e| e.to_string())
    }
}

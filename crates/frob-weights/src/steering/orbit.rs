//! Opt-in frozen steering readouts for the offline kitchen experiment.
//! Only the independent source supervisor supplies observed clips. A
//! switch to the raw backup never changes the training prefix or seed.

use std::time::{Duration, Instant};

use super::{
    Arm, CLIP_LENGTH, CONTEXT, EPOCHS, Example, MlpHead, SafeTensorsArchive, SteeringFit, WIDTH,
    WeightsError, archive, step,
};
use frob_learn::LinearPolicy;
use frob_learn::policy::orbit::{
    BlockPolicy, Channel, Channels, Context, Features, FiniteGroup, FitError, GroupAction,
    Intercept, Method, Readout, ReadoutStream, Sample, SignedPermOp, SourceOrbit, UpdateCost,
    VerifiedReadout,
};

pub const RIDGE: f64 = 0.001;
pub const PREFIXES: [usize; 7] = [12, 24, 48, 96, 192, 384, 768];
/// Calibration of the source Ackermann chassis in the shipped kitchen.
pub const WHEELBASE_M: f64 = 0.518_024_219_483_409_3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Schur,
    Analytic,
    Literal,
    Ordinary,
}

/// Measured on the source chassis for each individual command interval.
/// This supervisor supports only the specific empty lane and centre-v1
/// sensor calibration. It does not infer a body symmetry from wheel count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceTick {
    pub example: Example,
    pub tick: usize,
    pub wheelbase_m: f64,
    pub sensor_y_m: f64,
    pub payload_y_m: f64,
    pub goal_y_m: f64,
    pub dry: bool,
    pub bumper_peak_n: f64,
    pub friction_split: f64,
    pub signs: [i8; 5],
}

#[derive(Debug)]
pub enum Error {
    Context,
    Supervisor,
    Prefix,
    Fit(FitError),
    Weights(WeightsError),
}

impl From<FitError> for Error {
    fn from(error: FitError) -> Self {
        Self::Fit(error)
    }
}
impl From<WeightsError> for Error {
    fn from(error: WeightsError) -> Self {
        Self::Weights(error)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "steering readout: {self:?}")
    }
}
impl std::error::Error for Error {}

fn observed(e: Example) -> Result<Sample, Error> {
    let Example {
        lateral_m: y,
        forward_mps: v,
        action,
    } = e;
    if !y.is_finite() || !v.is_finite() || v < 0.0 || action.iter().any(|a| !a.is_finite()) {
        return Err(Error::Supervisor);
    }
    // Independent check of steering_study.ts::teacher, including
    // saturation and braking. Reject a forged all-zero signed target.
    let expected = [
        (2.0 * WHEELBASE_M * y)
            .atan2(1.15_f64.powi(2))
            .clamp(-0.52, 0.52),
        0.82 - 0.15 * y.abs().min(1.0),
        (0.4 * (v - 0.82)).max(0.0),
    ];
    if expected
        .iter()
        .zip(action)
        .any(|(a, b)| (a - b).abs() > 1e-12)
    {
        return Err(Error::Supervisor);
    }
    Ok(Sample {
        input: vec![y, v],
        target: action.to_vec(),
    })
}

impl SourceTick {
    fn sample(&self, tick: usize) -> Result<Sample, Error> {
        if self.tick != tick
            || self.wheelbase_m != WHEELBASE_M
            || !self.dry
            || self.sensor_y_m != 0.0
            || self.payload_y_m != 0.0
            || self.goal_y_m != 0.0
            || self.friction_split != 0.0
            || self.bumper_peak_n != 0.0
            || self.signs != [-1, 1, -1, 1, 1]
        {
            return Err(Error::Context);
        }
        observed(self.example)
    }
}

fn channel(name: &str, unit: &str) -> Channel {
    Channel {
        name: name.into(),
        unit: unit.into(),
        scale: 1.0,
    }
}
fn c2(layout: Vec<Channel>, perm: Vec<usize>, signs: Vec<i8>) -> Result<Channels, FitError> {
    let n = layout.len();
    let mirror = SignedPermOp::new(perm, signs)?;
    let action = GroupAction::new(FiniteGroup::C2, n, vec![SignedPermOp::identity(n), mirror])?;
    Ok(Channels {
        layout,
        elements: vec!["e".into(), "mirror".into()],
        action,
    })
}

pub struct FrozenSteering {
    spec: VerifiedReadout,
    tied: MlpHead,
    raw: MlpHead,
    seed: u32,
}

impl FrozenSteering {
    /// The two calibration views come from independent teacher calls on
    /// a held-out source pair. No target-body demonstration enters the fit.
    pub fn new(seed: u32, calibration: [Example; 2]) -> Result<Self, Error> {
        let base = SteeringFit::new(seed);
        let tied = base.policy(Arm::Tied, Some(CONTEXT)).1.clone();
        let raw = base.policy(Arm::Raw, None).1.clone();
        let h = &tied.layers[0];
        let frozen = LinearPolicy::new(2, WIDTH, h.weight.data.clone(), h.bias.clone())
            .map_err(FitError::from)?;
        let context = Context {
            source: format!("{CONTEXT}/centre-v1/{seed}"),
            observations: c2(
                vec![channel("lateral_m", "m"), channel("forward_mps", "m/s")],
                vec![0, 1],
                vec![-1, 1],
            )?,
            features: c2(
                (0..WIDTH)
                    .map(|i| channel(&format!("hidden-{i}"), "1"))
                    .collect(),
                (0..WIDTH).map(|i| i ^ 1).collect(),
                vec![1; WIDTH],
            )?,
            targets: c2(
                vec![
                    channel("steer_rad", "rad"),
                    channel("throttle", "1"),
                    channel("brake", "1"),
                ],
                vec![0, 1, 2],
                vec![-1, 1, 1],
            )?,
            map: Features::FrozenTanh(frozen),
        };
        let validation = SourceOrbit {
            context: context.source.clone(),
            views: vec![
                ("e".into(), observed(calibration[0])?),
                ("mirror".into(), observed(calibration[1])?),
            ],
        };
        let spec = VerifiedReadout::new(context, RIDGE, Intercept::Free, &[validation])?;
        Ok(Self {
            spec,
            tied,
            raw,
            seed,
        })
    }

    pub fn stream(&self, kind: Fit) -> Result<Stream<'_>, Error> {
        Ok(Stream {
            fit: self,
            kind,
            online: self.spec.stream()?,
            backup: self.raw.clone(),
            count: 0,
        })
    }
}

pub struct Stream<'a> {
    fit: &'a FrozenSteering,
    kind: Fit,
    online: ReadoutStream<'a>,
    backup: MlpHead,
    count: usize,
}

#[derive(Debug)]
pub struct TrainingCost {
    pub main: UpdateCost,
    pub supervision: Duration,
    pub backup: Duration,
    pub backup_forwards: usize,
    pub backup_backwards: usize,
}

impl Stream<'_> {
    pub fn originals(&self) -> usize {
        self.count
    }

    /// The measured tick index prevents reusing a clip at another prefix.
    /// Publish both updates together after validation, raw SGD and moments.
    pub fn train(&mut self, clip: &[SourceTick; CLIP_LENGTH]) -> Result<TrainingCost, Error> {
        if self.count >= PREFIXES[6] {
            return Err(Error::Prefix);
        }
        let stamp = Instant::now();
        let literal = self.kind == Fit::Literal;
        let mut rows = Vec::with_capacity(if literal {
            2 * CLIP_LENGTH
        } else {
            CLIP_LENGTH
        });
        for (i, tick) in clip.iter().enumerate() {
            let sample = tick.sample(self.count + i)?;
            rows.push(sample);
            if literal {
                let mut mirrored = tick.example;
                mirrored.lateral_m *= -1.0;
                mirrored.action[0] *= -1.0;
                rows.push(observed(mirrored)?);
            }
        }
        let supervision = stamp.elapsed();
        let stamp = Instant::now();
        let raw = clip.map(|t| t.example);
        let mut next = self.backup.clone();
        for _ in 0..EPOCHS {
            step(&mut next, Arm::Raw, &raw)?;
        }
        let backup = stamp.elapsed();
        let main = self
            .online
            .update(self.fit.spec.context(), self.online.count(), &rows)?;
        self.backup = next;
        self.count += CLIP_LENGTH;
        Ok(TrainingCost {
            main,
            supervision,
            backup,
            backup_forwards: EPOCHS * CLIP_LENGTH,
            backup_backwards: EPOCHS * CLIP_LENGTH,
        })
    }

    pub fn snapshot(&self, policy: BlockPolicy) -> Result<Checkpoint, Error> {
        if !PREFIXES.contains(&self.count) {
            return Err(Error::Prefix);
        }
        let method = match self.kind {
            Fit::Schur => Method::Schur,
            Fit::Analytic => Method::Analytic,
            Fit::Literal | Fit::Ordinary => Method::Ordinary,
        };
        let readout = self.online.snapshot(method, policy)?;
        if self.kind != Fit::Ordinary && readout.defect > 1e-10 {
            return Err(Error::Fit(FitError::Equivariance));
        }
        let mut primary = self.fit.tied.clone();
        let output = &mut primary.layers[1];
        output.weight.data.clone_from(&readout.policy.weights);
        output.bias.clone_from(&readout.policy.bias);
        Ok(Checkpoint {
            primary,
            backup: self.backup.clone(),
            readout,
            seed: self.fit.seed,
            kind: self.kind,
            steps: self.count,
        })
    }
}

#[derive(Debug)]
pub struct Checkpoint {
    primary: MlpHead,
    backup: MlpHead,
    pub readout: Readout,
    pub seed: u32,
    pub kind: Fit,
    pub steps: usize,
}

impl Checkpoint {
    pub fn primary(&self) -> &MlpHead {
        &self.primary
    }
    pub fn backup(&self) -> &MlpHead {
        &self.backup
    }
    pub fn archives(&self) -> Result<[SafeTensorsArchive; 2], WeightsError> {
        Ok([archive(&self.primary)?, archive(&self.backup)?])
    }
}

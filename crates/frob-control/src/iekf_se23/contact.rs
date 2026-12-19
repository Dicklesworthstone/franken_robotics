//! Contact velocity observations from consecutive encoder samples. Both
//! levers are relative to the IMU origin, in their respective body frames.
//! A stationary foot implies v = -d(R lever)/dt. Differencing the body
//! vectors first would omit the angular contribution even during pure yaw.

use super::{NisGateOutcome, RightInvariantEkf, Se23State, mat3_vec, so3_exp};

#[derive(Clone, Copy, Debug)]
pub struct Observation {
    pub from: f64,
    pub time: f64,
    pub gyro: [f64; 3],
    pub accel: [f64; 3],
    /// Left, right. None breaks stance continuity immediately.
    pub stance: [Option<[f64; 3]>; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayError {
    Clock,
    Measurement,
    Configuration,
    Divergence,
}

impl Observation {
    pub(super) fn checked_dt(self, previous: Option<f64>, period: f64) -> Result<f64, ReplayError> {
        let dt = self.time - self.from;
        if !dt.is_finite()
            || dt <= 0.
            || (dt - period).abs() > period * 1e-8
            || previous.is_some_and(|t| self.from != t)
        {
            return Err(ReplayError::Clock);
        }
        if !self
            .accel
            .iter()
            .chain(&self.gyro)
            .chain(self.stance.iter().flatten().flatten())
            .all(|x| x.is_finite())
        {
            return Err(ReplayError::Measurement);
        }
        if !self
            .gyro
            .map(|w| (w * dt).powi(2))
            .iter()
            .sum::<f64>()
            .is_finite()
        {
            return Err(ReplayError::Divergence);
        }
        Ok(dt)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ContactOdometry {
    filter: RightInvariantEkf,
    period: f64,
    last_time: Option<f64>,
    world_levers: [Option<[f64; 3]>; 2],
}

impl ContactOdometry {
    /// Start level and at rest. Yaw and position only set the world gauge.
    pub fn new(
        period: f64,
        yaw: f64,
        origin: [f64; 3],
        nis_limit: f64,
    ) -> Result<Self, ReplayError> {
        if !period.is_finite()
            || period <= 0.
            || !nis_limit.is_finite()
            || nis_limit <= 0.
            || !yaw.is_finite()
            || !origin.iter().all(|x| x.is_finite())
        {
            return Err(ReplayError::Configuration);
        }
        let initial = Se23State {
            r: so3_exp([0., 0., yaw.rem_euclid(std::f64::consts::TAU)]),
            p: origin,
            v: [0.; 3],
        };
        Ok(Self {
            filter: RightInvariantEkf::new(initial, nis_limit),
            period,
            last_time: None,
            world_levers: [None; 2],
        })
    }

    pub fn filter(&self) -> &RightInvariantEkf {
        &self.filter
    }

    /// Consume exactly one contiguous interval. Failure never advances the
    /// IMU or poisons the foot history. Each foot needs two loaded endpoints.
    pub fn step(&mut self, row: Observation) -> Result<[Option<NisGateOutcome>; 2], ReplayError> {
        let dt = row.checked_dt(self.last_time, self.period)?;
        let mut next = self.filter;
        next.propagate_imu(row.gyro, row.accel, dt);
        let levers = row
            .stance
            .map(|foot| foot.map(|r| mat3_vec(next.state.r, r)));
        let mut results = [None; 2];
        // Gate every foot against the same prior. Updating between gates
        // allows a left slip to suppress a perfectly valid right observation.
        let mut sum = [0.; 3];
        let mut count = 0.;
        for (i, result) in results.iter_mut().enumerate() {
            if let (Some(a), Some(b)) = (self.world_levers[i], levers[i]) {
                let velocity = std::array::from_fn(|j| (a[j] - b[j]) / dt);
                let outcome = next.gate_contact(velocity);
                let (NisGateOutcome::SlipRejected { nis, .. }
                | NisGateOutcome::Accepted { nis, .. }) = outcome;
                if !nis.is_finite() {
                    return Err(ReplayError::Divergence);
                }
                if matches!(outcome, NisGateOutcome::Accepted { .. }) {
                    count += 1.;
                    sum = std::array::from_fn(|j| sum[j] + velocity[j]);
                }
                *result = Some(outcome);
            }
        }
        if count > 0. {
            next.fuse_velocity(sum.map(|x| x / count), count);
        }
        let state = &next.state;
        if !(next.vel_var.is_finite() && next.vel_var > 0.)
            || !state
                .r
                .iter()
                .flatten()
                .chain(&state.v)
                .chain(&state.p)
                .chain(levers.iter().flatten().flatten())
                .all(|x| x.is_finite())
        {
            return Err(ReplayError::Divergence);
        }
        self.filter = next;
        self.world_levers = levers;
        self.last_time = Some(row.time);
        Ok(results)
    }
}

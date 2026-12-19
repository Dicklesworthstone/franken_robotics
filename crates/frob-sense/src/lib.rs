//! Deterministic seeded IMU, quantized joint encoder with latency ring buffer,
//! and binary foot/wheel contact sensor models (`RCB-08`, §20, Layer 3 rank 5).
//!
//! All physical quantities in public signatures are strictly typed via `frob_core::qty`
//! (Rule L-6). Zero `unsafe`, zero stdout/stderr printing (Rule L-7).

#![forbid(unsafe_code)]

pub mod symmetry {
    pub mod guard;
}

use std::collections::VecDeque;

use frob_core::qty::{Acceleration, Angle, AngularVelocity, Force, Ratio, Time};
use frob_dyn::ThresholdCartClimbReport;
use frob_model::{JointKind, RobotModel};

/// Deterministic SplitMix64 stream with Box–Muller Gaussian sampling (`D0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensorRng {
    state: u64,
}

impl SensorRng {
    /// Construct a deterministic PRNG from an explicit seed.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Advance the SplitMix64 state and return the next `u64`.
    #[must_use]
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Sample a uniform ratio in `(0, 1)`.
    #[must_use]
    pub fn next_unit_ratio(&mut self) -> Ratio {
        // Map 53 top bits into (0, 1) strictly away from 0.0 for safe ln().
        let mantissa = (self.next_u64() >> 11) as f64;
        let u = (mantissa + 0.5) / ((1u64 << 53) as f64);
        Ratio::new(u)
    }

    /// Sample a standard normal `N(0, 1)` variate via deterministic Box–Muller transform.
    #[must_use]
    pub fn next_standard_normal(&mut self) -> Ratio {
        let u1 = self.next_unit_ratio().value().clamp(1e-15, 1.0 - 1e-15);
        let u2 = self.next_unit_ratio().value();
        let z = (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos();
        Ratio::new(z)
    }
}

/// Configuration for a 6-axis MEMS IMU with constant bias, drift rate, and white noise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImuNoiseConfig {
    pub accel_bias: [Acceleration; 3],
    pub gyro_bias: [AngularVelocity; 3],
    pub accel_noise_std: Acceleration,
    pub gyro_noise_std: AngularVelocity,
    /// Per-tick fractional random-walk scale relative to noise std (`0` disables drift).
    pub bias_walk_scale: Ratio,
}

/// Sampled 6-axis IMU reading in body frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImuReading {
    pub tick: u64,
    pub specific_force: [Acceleration; 3],
    pub angular_rate: [AngularVelocity; 3],
    pub current_accel_bias: [Acceleration; 3],
    pub current_gyro_bias: [AngularVelocity; 3],
}

/// Stateful deterministic 6-axis IMU sensor model.
#[derive(Debug, Clone, PartialEq)]
pub struct ImuSensorModel {
    cfg: ImuNoiseConfig,
    accel_bias_state: [Acceleration; 3],
    gyro_bias_state: [AngularVelocity; 3],
    rng: SensorRng,
    tick: u64,
}

impl ImuSensorModel {
    /// Construct a seeded IMU sensor model.
    #[must_use]
    pub const fn new(cfg: ImuNoiseConfig, seed: u64) -> Self {
        Self {
            accel_bias_state: cfg.accel_bias,
            gyro_bias_state: cfg.gyro_bias,
            cfg,
            rng: SensorRng::new(seed),
            tick: 0,
        }
    }

    /// Sample one deterministic 6-axis IMU tick given true body-frame specific force and rate.
    /// Non-finite or negative `dt`, or non-finite noise parameters, fail loud with `NaN` readings
    /// instead of silently clamping `NaN` to `0.0`.
    #[must_use]
    pub fn sample(
        &mut self,
        true_specific_force: [Acceleration; 3],
        true_angular_rate: [AngularVelocity; 3],
        dt: Time,
    ) -> ImuReading {
        let raw_dt = dt.value();
        let raw_walk = self.cfg.bias_walk_scale.value();
        let raw_a_std = self.cfg.accel_noise_std.value();
        let raw_g_std = self.cfg.gyro_noise_std.value();
        if !raw_dt.is_finite()
            || raw_dt < 0.0
            || !raw_walk.is_finite()
            || raw_walk < 0.0
            || !raw_a_std.is_finite()
            || raw_a_std < 0.0
            || !raw_g_std.is_finite()
            || raw_g_std < 0.0
        {
            let reading = ImuReading {
                tick: self.tick,
                specific_force: [Acceleration::new(f64::NAN); 3],
                angular_rate: [AngularVelocity::new(f64::NAN); 3],
                current_accel_bias: self.accel_bias_state,
                current_gyro_bias: self.gyro_bias_state,
            };
            self.tick = self.tick.saturating_add(1);
            return reading;
        }
        let walk = raw_walk * raw_dt.sqrt();
        let a_std = raw_a_std;
        let g_std = raw_g_std;

        let mut sf = [Acceleration::new(0.0); 3];
        let mut wr = [AngularVelocity::new(0.0); 3];

        for i in 0..3 {
            let na = self.rng.next_standard_normal().value();
            let ng = self.rng.next_standard_normal().value();
            let wa = self.rng.next_standard_normal().value();
            let wg = self.rng.next_standard_normal().value();

            self.accel_bias_state[i] =
                Acceleration::new(self.accel_bias_state[i].value() + walk * a_std * wa);
            self.gyro_bias_state[i] =
                AngularVelocity::new(self.gyro_bias_state[i].value() + walk * g_std * wg);

            sf[i] = Acceleration::new(
                true_specific_force[i].value() + self.accel_bias_state[i].value() + a_std * na,
            );
            wr[i] = AngularVelocity::new(
                true_angular_rate[i].value() + self.gyro_bias_state[i].value() + g_std * ng,
            );
        }

        let reading = ImuReading {
            tick: self.tick,
            specific_force: sf,
            angular_rate: wr,
            current_accel_bias: self.accel_bias_state,
            current_gyro_bias: self.gyro_bias_state,
        };
        self.tick = self.tick.saturating_add(1);
        reading
    }
}

/// Configuration for a quantized joint encoder with fixed-tick latency ring buffer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EncoderConfig {
    /// Encoder bit resolution (`1..=24`; step is `2*pi / 2^bits`).
    pub resolution_bits: u8,
    /// Zero-position calibration offset.
    pub zero_offset: Angle,
    /// Fixed transport latency in discrete control ticks (`0` = zero latency).
    pub latency_ticks: usize,
    /// Additive velocity noise standard deviation.
    pub velocity_noise_std: AngularVelocity,
}

/// Delayed, quantized joint encoder sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EncoderReading {
    pub tick: u64,
    pub quantized_angle: Angle,
    pub velocity: AngularVelocity,
    pub raw_counts: i64,
}

/// Stateful deterministic quantized joint encoder with causal ring buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct EncoderModel {
    cfg: EncoderConfig,
    ring: VecDeque<EncoderReading>,
    rng: SensorRng,
    tick: u64,
}

impl EncoderModel {
    /// Construct a quantized encoder model with explicit seed.
    #[must_use]
    pub fn new(cfg: EncoderConfig, seed: u64) -> Self {
        Self {
            cfg,
            ring: VecDeque::with_capacity(cfg.latency_ticks.saturating_add(1)),
            rng: SensorRng::new(seed),
            tick: 0,
        }
    }

    /// Angular quantization step size (`2*pi / 2^bits`).
    #[must_use]
    pub fn step_angle(&self) -> Angle {
        let bits = self.cfg.resolution_bits.clamp(1, 24);
        let counts = (1u64 << bits) as f64;
        Angle::new(std::f64::consts::TAU / counts)
    }

    /// Push the current true joint state and emit the causally delayed reading.
    /// Non-finite true angles or zero offsets propagate as `NaN` rather than silently quantizing to `0.0`.
    #[must_use]
    pub fn sample(&mut self, true_angle: Angle, true_velocity: AngularVelocity) -> EncoderReading {
        let step = self.step_angle().value();
        let shifted = true_angle.value() + self.cfg.zero_offset.value();
        let scaled = shifted / step;
        let (raw_counts, quantized_angle) =
            if shifted.is_finite() && scaled.is_finite() && scaled.abs() <= (i64::MAX as f64) {
                let counts = scaled.round() as i64;
                (counts, Angle::new((counts as f64) * step))
            } else {
                (0, Angle::new(f64::NAN))
            };
        let raw_v_std = self.cfg.velocity_noise_std.value();
        let velocity = if raw_v_std.is_finite() && raw_v_std >= 0.0 {
            let v_noise = raw_v_std * self.rng.next_standard_normal().value();
            AngularVelocity::new(true_velocity.value() + v_noise)
        } else {
            AngularVelocity::new(f64::NAN)
        };
        let fresh = EncoderReading {
            tick: self.tick,
            quantized_angle,
            velocity,
            raw_counts,
        };
        self.tick = self.tick.saturating_add(1);

        if self.cfg.latency_ticks == 0 {
            return fresh;
        }
        self.ring.push_back(fresh);
        if self.ring.len() > self.cfg.latency_ticks {
            self.ring.pop_front().unwrap_or(fresh)
        } else {
            self.ring.front().copied().unwrap_or(fresh)
        }
    }
}

/// Build one deterministic `EncoderModel` per actuated joint of a `RobotModel`.
#[must_use]
pub fn build_robot_encoder_bank(
    model: &RobotModel,
    base_cfg: EncoderConfig,
    base_seed: u64,
) -> Vec<(String, EncoderModel)> {
    model
        .joints
        .iter()
        .filter(|j| !matches!(j.kind, JointKind::Fixed))
        .enumerate()
        .map(|(idx, joint)| {
            let seed = base_seed.wrapping_add((idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
            (joint.name.clone(), EncoderModel::new(base_cfg, seed))
        })
        .collect()
}

/// Configuration for a binary foot/wheel contact switch with hysteresis and bounce injection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactSensorConfig {
    pub engage_force: Force,
    pub release_force: Force,
    /// Probability in `[0, 1]` of a single-tick contact bounce/dropout fault near threshold.
    pub bounce_probability: Ratio,
}

/// Sampled binary contact reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContactReading {
    pub tick: u64,
    pub in_contact: bool,
    pub fault_injected: bool,
}

/// Stateful binary contact sensor with Schmitt-trigger hysteresis and seeded bounce faults.
#[derive(Debug, Clone, PartialEq)]
pub struct ContactSensorModel {
    cfg: ContactSensorConfig,
    latched_contact: bool,
    rng: SensorRng,
    tick: u64,
}

impl ContactSensorModel {
    /// Construct a deterministic binary contact sensor.
    #[must_use]
    pub const fn new(cfg: ContactSensorConfig, seed: u64) -> Self {
        Self {
            cfg,
            latched_contact: false,
            rng: SensorRng::new(seed),
            tick: 0,
        }
    }

    /// Sample contact switch state from true normal force.
    /// Non-finite normal force or thresholds fail closed (`in_contact = false`, `fault_injected = true`).
    #[must_use]
    pub fn sample(&mut self, true_normal_force: Force) -> ContactReading {
        let f = true_normal_force.value();
        let raw_engage = self.cfg.engage_force.value();
        let raw_release = self.cfg.release_force.value();
        let raw_p = self.cfg.bounce_probability.value();
        if !f.is_finite()
            || !raw_engage.is_finite()
            || raw_engage < 0.0
            || !raw_release.is_finite()
            || raw_release < 0.0
            || !raw_p.is_finite()
        {
            self.latched_contact = false;
            let out = ContactReading {
                tick: self.tick,
                in_contact: false,
                fault_injected: true,
            };
            self.tick = self.tick.saturating_add(1);
            return out;
        }
        let engage = raw_engage;
        let release = raw_release.min(engage);

        if !self.latched_contact && f >= engage {
            self.latched_contact = true;
        } else if self.latched_contact && f <= release {
            self.latched_contact = false;
        }

        let p = raw_p.clamp(0.0, 1.0);
        let u = self.rng.next_unit_ratio().value();
        let fault_injected = p > 0.0 && u < p;
        let reported = if fault_injected {
            !self.latched_contact
        } else {
            self.latched_contact
        };

        let out = ContactReading {
            tick: self.tick,
            in_contact: reported,
            fault_injected,
        };
        self.tick = self.tick.saturating_add(1);
        out
    }

    /// Sample wheel-lip contact from a `frob_dyn::ThresholdCartClimbReport`.
    #[must_use]
    pub fn sample_from_climb_report(
        &mut self,
        report: &ThresholdCartClimbReport,
    ) -> ContactReading {
        let push = if report.tread_push_n.is_finite() {
            report.tread_push_n.max(0.0)
        } else {
            f64::NAN
        };
        self.sample(Force::new(push))
    }
}

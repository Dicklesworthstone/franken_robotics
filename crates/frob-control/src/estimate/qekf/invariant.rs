//! Right-invariant contact and wheel filter on SE_{2+k}(3).
//!
//! The nominal quaternion, packet validation, joint innovation solve and
//! Joseph update are shared with the conventional comparator. Invariant
//! propagation, injection and touchdown use group coordinates. In particular,
//! the right-hand orientation column of the measurement is identically zero.

use super::*;
use frob_core::{id::Blake3, qty::Time};

mod gauge;
mod manifest;
pub use gauge::{GaugeReport, Observability};
pub use manifest::{FilterManifest, SensorModel};

/// The real propagation and observation Jacobians for one stable support
/// step. No posterior correction or truth signal enters the observability
/// product.
#[derive(Clone, Debug)]
pub struct Linearization {
    pub transition: Covariance,
    pub observation: Matrix<MAX_OBS, MAX_STATE>,
    pub dimension: usize,
    pub rows: usize,
}

/// One accepted but less trusted contact observation. For a wheel model
/// index zero is the wheel odometry port.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContactDownweighted {
    pub foot: usize,
    pub speed: Velocity,
    pub threshold: Velocity,
}

impl ContactDownweighted {
    pub const fn kind(self) -> &'static str {
        "contact-downweighted"
    }
}

#[derive(Clone, Debug)]
pub struct InvariantEkf {
    state: QuaternionEkf,
    model: FilterManifest,
    digest: Blake3,
    left: Option<Box<Covariance>>,
}

fn coordinates(pose: Pose, feet: [Option<Vector>; FEET]) -> impl Iterator<Item = (usize, Vector)> {
    [pose.velocity, pose.position]
        .into_iter()
        .chain(feet.into_iter().flatten())
        .enumerate()
        .map(|(i, v)| (3 + 3 * i, v))
}

// chart = Additive gives additive-to-right; LeftInvariant gives left-to-right.
// Inverse maps use the exact triangular block inverse, never a matrix solve.
fn chart_map(
    pose: Pose,
    feet: [Option<Vector>; FEET],
    chart: ErrorConvention,
    inverse: bool,
) -> Covariance {
    let mut transform = eye(MAX_STATE);
    if chart == ErrorConvention::RightInvariant {
        return transform;
    }
    let r = if chart == ErrorConvention::Additive {
        ID
    } else {
        matrix(pose.attitude.matrix())
    };
    let rot = if inverse { transpose(r) } else { r };
    block(&mut transform, 0, 0, rot, 1.);
    for (row, position) in coordinates(pose, feet) {
        block(&mut transform, row, row, rot, 1.);
        if inverse {
            block(&mut transform, row, 0, mul(rot, skew(position)), -1.);
        } else {
            block(&mut transform, row, 0, mul(skew(position), rot), 1.);
        }
    }
    transform
}

/// Biases are expressed in the sensor frame in both charts. Transform
/// every cross-block too, including velocity/contact and contact/bias.
pub fn transport_covariance(
    pose: Pose,
    feet: [Option<Vector>; FEET],
    input: &Covariance,
    from: ErrorConvention,
    to: ErrorConvention,
) -> Result<Covariance, EstimateError> {
    let n = 15 + 3 * feet.iter().flatten().count();
    if !pose.finite()
        || feet.iter().flatten().flatten().any(|x| !x.is_finite())
        || input[..n]
            .iter()
            .any(|row| row[..n].iter().any(|x| !x.is_finite()))
    {
        return Err(EstimateError::InvalidInput);
    }
    let first = chart_map(pose, feet, from, false);
    let second = chart_map(pose, feet, to, true);
    let transform = product(&second, &first, n, n, n);
    let result = sandwich(&transform, input, n, n);
    if result.iter().flatten().any(|x| !x.is_finite()) {
        return Err(EstimateError::Arithmetic);
    }
    Ok(result)
}

/// Continuous-time derivative in the right-invariant error chart. The
/// gravity and p-dot blocks do not depend on attitude or translation.
fn dynamics(state: &QuaternionEkf) -> Covariance {
    let mut a = [[0.; MAX_STATE]; MAX_STATE];
    let n = state.dimension();
    let r = matrix(state.pose.attitude.matrix());
    let g_sign = if frob_core::planted!(crate::planted::CATALOG, "inekf-flip-gravity-skew") {
        -1.
    } else {
        1.
    };
    block(&mut a, 3, 0, skew(state.gravity), g_sign);
    block(&mut a, 6, 3, ID, 1.);
    block(&mut a, 0, n - 6, r, -1.);
    block(&mut a, 3, n - 3, r, -1.);
    for (row, value) in coordinates(state.pose, state.contacts()) {
        block(&mut a, row, n - 6, mul(skew(value), r), -1.);
    }
    a
}

fn transition(state: &QuaternionEkf, dt: f64) -> Covariance {
    let n = state.dimension();
    let mut phi = dynamics(state);
    for (i, row) in phi[..n].iter_mut().enumerate() {
        for x in &mut row[..n] {
            *x *= dt;
        }
        row[i] += 1.;
    }
    // The third power of the bias-free block vanishes. Bias columns use
    // first order integration as specified by the contact model.
    block(&mut phi, 6, 0, skew(state.gravity), 0.5 * dt * dt);
    phi
}

fn propagate_right(
    state: &mut QuaternionEkf,
    imu: &ImuPacket,
) -> Result<Covariance, EstimateError> {
    let n = state.dimension();
    let dt = imu.period.value();
    let phi = transition(state, dt);
    let adjoint = chart_map(
        state.pose,
        state.contacts(),
        ErrorConvention::LeftInvariant,
        false,
    );
    state.predict_nominal(imu)?;
    state.map_errors(&phi, n);
    // Discrete process loading Φ Ad_X. A contact's isotropic walk is
    // independent of other columns, so that term is added at correction,
    // after the slip estimate determines the variance for this interval.
    let loading = product(&phi, &adjoint, n, n, n);
    let q = state.noise;
    for i in 0..n {
        for j in 0..=i {
            let mut value = 0.;
            for (offset, power) in [
                (0, q.gyro),
                (3, q.accel),
                (n - 6, q.gyro_walk),
                (n - 3, q.accel_walk),
            ] {
                if power == 0. {
                    continue;
                }
                for k in offset..offset + 3 {
                    value += loading[i][k] * loading[j][k] * power;
                }
            }
            state.p[i][j] += dt * value;
            state.p[j][i] = state.p[i][j];
        }
    }
    state.validate()?;
    Ok(phi)
}

/// Apply one exponential to every column, including *maintained* landmarks.
/// The translation of exp(φ,ρ) is J_l(φ)ρ. Biases are ordinary vectors.
pub(super) fn retract_right(
    state: &mut QuaternionEkf,
    delta: [f64; MAX_STATE],
) -> Result<(), EstimateError> {
    let n = state.dimension();
    let v = |i: usize| [delta[i], delta[i + 1], delta[i + 2]];
    let rot = exp(v(0))?;
    let r = matrix(rot.matrix());
    let j = left_jacobian(v(0))?;
    let update = |i, x| add(apply(r, x), apply(j, v(i)));
    state.pose.attitude = rot
        .compose(state.pose.attitude)
        .map_err(|_| EstimateError::Arithmetic)?;
    state.pose.velocity = update(3, state.pose.velocity);
    state.pose.position = update(6, state.pose.position);
    for (i, foot) in state.feet.iter_mut().enumerate() {
        if state.active[i] {
            *foot = update(slot(&state.active, i), *foot);
        }
    }
    state.bias.gyro = add(state.bias.gyro, v(n - 6));
    state.bias.accel = add(state.bias.accel, v(n - 3));
    Ok(())
}

impl InvariantEkf {
    /// Prior vector variances are supplied in ordinary world coordinates.
    /// Transform them and both possible initial gauge anchors exactly once.
    pub fn new(model: FilterManifest, initial: Pose) -> Result<Self, EstimateError> {
        let digest = model.digest()?;
        let mut state = QuaternionEkf::new(
            initial,
            model.initial_bias,
            model.gravity,
            model.noise,
            model.prior,
        )?;
        let j = chart_map(initial, [None; FEET], ErrorConvention::Additive, false);
        state.map_errors(&j, 15);
        let mut filter = Self {
            state,
            model,
            digest,
            left: None,
        };
        filter.refresh()?;
        Ok(filter)
    }

    /// At rest, specific force gives two tilt angles. Yaw, position and
    /// velocity are initialized at the gauge origin. No truth is consulted.
    pub fn at_rest(
        model: FilterManifest,
        force: Vector,
        feet: &ProprioPacket,
    ) -> Result<Self, EstimateError> {
        let [x, y, z] = sub(force, model.initial_bias.accel);
        if feet.tick != 0 || feet.wheels.is_some() || norm([x, y, z]) < 1e-9 {
            return Err(EstimateError::InvalidInput);
        }
        let pitch = (-x).atan2(y.hypot(z));
        let roll = y.atan2(z);
        let attitude = exp([0., pitch, 0.])?
            .compose(exp([roll, 0., 0.])?)
            .map_err(|_| EstimateError::Arithmetic)?;
        let mut filter = Self::new(
            model,
            Pose {
                attitude,
                ..Pose::default()
            },
        )?;
        filter.check_model(feet)?;
        for foot in feet.contacts.iter().flatten() {
            if !foot
                .lever
                .into_iter()
                .chain(foot.velocity_body)
                .all(f64::is_finite)
            {
                return Err(EstimateError::InvalidInput);
            }
            if let Some(n) = foot.covariance_body {
                Cholesky::factor(&n, 3)?;
            }
        }
        filter.state.resize::<true>(feet, [1.; FEET]);
        filter.refresh()?;
        Ok(filter)
    }

    pub fn manifest(&self) -> &FilterManifest {
        &self.model
    }
    pub fn manifest_hash(&self) -> Blake3 {
        self.digest
    }
    pub fn contact_events(
        &self,
        record: &InnovationRecord,
    ) -> impl Iterator<Item = ContactDownweighted> {
        let threshold = Velocity::new(self.model.noise.slip_mps);
        record
            .slipping
            .into_iter()
            .zip(record.speed)
            .enumerate()
            .filter_map(move |(foot, (slip, speed))| {
                let speed = speed?;
                slip.then_some(ContactDownweighted {
                    foot,
                    speed,
                    threshold,
                })
            })
    }
    pub fn contacts(&self) -> [Option<Vector>; FEET] {
        self.state.contacts()
    }
    pub fn dynamics(&self) -> Covariance {
        dynamics(&self.state)
    }

    /// Apply the fixed lever transform from measured IMU kinematics to the
    /// base origin. The input is the measured body gyro at the checked time.
    pub fn base_pose(&self, gyro: Vector) -> Result<Pose, EstimateError> {
        if !gyro.into_iter().all(f64::is_finite) {
            return Err(EstimateError::InvalidInput);
        }
        let mut pose = self.state.pose;
        let r = matrix(pose.attitude.matrix());
        let offset = self.model.imu_lever;
        let omega = sub(gyro, self.state.bias.gyro);
        pose.position = sub(pose.position, apply(r, offset));
        pose.velocity = sub(pose.velocity, apply(r, apply(skew(omega), offset)));
        if !pose.finite() {
            return Err(EstimateError::Arithmetic);
        }
        Ok(pose)
    }

    fn check_model(&self, packet: &ProprioPacket) -> Result<(), EstimateError> {
        let max = self.model.sensors.capacity();
        if packet.contacts[max..].iter().any(Option::is_some)
            || (max > 0 && packet.wheels.is_some())
        {
            return Err(EstimateError::InvalidInput);
        }
        Ok(())
    }

    fn refresh(&mut self) -> Result<(), EstimateError> {
        self.state.validate()?;
        if self.model.convention == ErrorConvention::LeftInvariant {
            let left = transport_covariance(
                self.state.pose,
                self.contacts(),
                &self.state.p,
                ErrorConvention::RightInvariant,
                ErrorConvention::LeftInvariant,
            )?;
            **self
                .left
                .get_or_insert_with(|| Box::new([[0.; MAX_STATE]; MAX_STATE])) = left;
        }
        Ok(())
    }

    /// Observe the Jacobians that the filter actually used. This operation
    /// is restricted to fixed support so every row product has one domain.
    pub fn step_traced(
        &mut self,
        imu: &ImuPacket,
        packet: &ProprioPacket,
    ) -> Result<Linearization, EstimateError> {
        self.check_model(packet)?;
        let mut next = self.clone();
        let trace = traced::<true>(&mut next.state, imu, packet)?;
        next.refresh()?;
        *self = next;
        Ok(trace)
    }

    /// Nonlinear error evolution compared with the variational equation.
    /// The same sensor stream advances both poses with no corrective updates.
    pub fn probe(
        &self,
        packets: &[ImuPacket],
        initial: [Vector; 3],
        bias: Bias,
    ) -> Result<ProbeReport, EstimateError> {
        let magnitude = initial.iter().flatten().map(|x| x * x).sum::<f64>().sqrt();
        if packets.is_empty() || magnitude == 0. || !magnitude.is_finite() {
            return Err(EstimateError::InvalidInput);
        }
        let mut truth = self.state.clone();
        let mut estimate = truth.clone();
        let n = truth.dimension();
        let mut linear = [0.; MAX_STATE];
        for (i, v) in initial.iter().enumerate() {
            linear[i * 3..i * 3 + 3].copy_from_slice(v);
        }
        linear[n - 6..n - 3].copy_from_slice(&bias.gyro);
        linear[n - 3..n].copy_from_slice(&bias.accel);
        retract_right(&mut estimate, linear)?;
        let mut departure = Vec::with_capacity(packets.len());
        let mut elapsed = 0.;
        for imu in packets {
            let phi = transition(&estimate, imu.period.value());
            let previous = linear;
            for (y, row) in linear.iter_mut().zip(&phi).take(n) {
                *y = row[..n].iter().zip(previous).map(|(x, y)| x * y).sum();
            }
            for state in [&mut truth, &mut estimate] {
                state.predict_nominal(imu)?;
                state.tick = imu.tick;
                state.pending = None;
            }
            elapsed += imu.period.value();
            let rot = estimate
                .pose
                .attitude
                .compose(truth.pose.attitude.inverse())
                .map_err(|_| EstimateError::Arithmetic)?;
            let angle = rot.log().angular;
            let w = [angle.x, angle.y, angle.z];
            let inv = matrix(
                So3::dexp_inv(tangent(scale(w, -1.))).map_err(|_| EstimateError::Arithmetic)?,
            );
            let tangent_vector = |a, b| apply(inv, sub(a, apply(matrix(rot.matrix()), b)));
            let error = [
                w,
                tangent_vector(estimate.pose.velocity, truth.pose.velocity),
                tangent_vector(estimate.pose.position, truth.pose.position),
            ];
            let value = error
                .into_iter()
                .flatten()
                .zip(linear)
                .map(|(x, y)| (x - y).powi(2))
                .sum::<f64>()
                .sqrt()
                / magnitude;
            if !value.is_finite() {
                return Err(EstimateError::Arithmetic);
            }
            departure.push((Time::new(elapsed), value));
        }
        Ok(ProbeReport {
            initial,
            bias,
            departure,
        })
    }
}

#[derive(Clone, Debug)]
pub struct ProbeReport {
    pub initial: [Vector; 3],
    pub bias: Bias,
    pub departure: Vec<(Time, f64)>,
}

impl Estimator for InvariantEkf {
    fn propagate(&mut self, imu: &ImuPacket) -> Result<(), EstimateError> {
        let mut next = self.clone();
        propagate_right(&mut next.state, imu)?;
        next.refresh()?;
        *self = next;
        Ok(())
    }

    fn update(&mut self, packet: &ProprioPacket) -> Result<InnovationRecord, EstimateError> {
        self.check_model(packet)?;
        let mut next = self.clone();
        let (record, _) = next.state.measure::<true>(packet)?;
        next.refresh()?;
        *self = next;
        Ok(record)
    }

    fn pose(&self) -> Pose {
        self.state.pose
    }
    fn bias(&self) -> Bias {
        self.state.bias
    }
    fn error_convention(&self) -> ErrorConvention {
        self.model.convention
    }
    fn covariance(&self) -> CovarianceView<'_> {
        // The gauge alignment is performed on physical world positions.
        // Project only the three position rows back to additive errors.
        let state = &self.state;
        let n = state.dimension();
        let mut d = [[0.; MAX_STATE]; 3];
        block(&mut d, 0, 6, ID, 1.);
        block(&mut d, 0, 0, skew(state.pose.position), -1.);
        let p = sandwich(&d, &state.p, 3, n);
        let cross = product(&d, &state.cross, 3, n, 5);
        CovarianceView {
            matrix: self.left.as_deref().unwrap_or(&state.p),
            dimension: n,
            convention: self.model.convention,
            relative_position: state.aligned_covariance(&p, &cross),
        }
    }
}

fn traced<const RIGHT: bool>(
    state: &mut QuaternionEkf,
    imu: &ImuPacket,
    packet: &ProprioPacket,
) -> Result<Linearization, EstimateError> {
    if packet.contacts.map(|f| f.is_some()) != state.active {
        return Err(EstimateError::InvalidInput);
    }
    let transition = if RIGHT {
        propagate_right(state, imu)?
    } else {
        state.predict(imu)?
    };
    let (innovation, observation) = state.measure::<RIGHT>(packet)?;
    Ok(Linearization {
        transition,
        observation,
        dimension: state.dimension(),
        rows: innovation.dimension,
    })
}

impl QuaternionEkf {
    pub fn step_traced(
        &mut self,
        imu: &ImuPacket,
        packet: &ProprioPacket,
    ) -> Result<Linearization, EstimateError> {
        let mut next = self.clone();
        let trace = traced::<false>(&mut next, imu, packet)?;
        *self = next;
        Ok(trace)
    }
}

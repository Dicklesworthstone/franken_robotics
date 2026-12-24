//! Unit quaternion error-state EKF with additive world vectors. The IMU
//! Jacobian uses the current R and specific force. A fresh foot is an
//! uncertain landmark, never a known world point.

use super::{api::*, score::heading, statistics::Cholesky};
use frob_core::qty::Velocity;
use frob_lie::{LieGroup, So3};

pub mod invariant;

fn eye(n: usize) -> Covariance {
    let mut a = [[0.; MAX_STATE]; MAX_STATE];
    for (i, row) in a.iter_mut().take(n).enumerate() {
        row[i] = 1.
    }
    a
}

// Sparse rows (in particular augmentation, liftoff, and prediction)
// should never turn into dense cubic work for unused contact slots.
fn product<const M: usize, const K: usize, const N: usize>(
    a: &Matrix<M, K>,
    b: &Matrix<K, N>,
    rows: usize,
    inner: usize,
    cols: usize,
) -> Matrix<M, N> {
    let mut c = [[0.; N]; M];
    for (i, row) in a[..rows].iter().enumerate() {
        for (j, &v) in row[..inner].iter().enumerate() {
            if v == 0. {
                continue;
            }
            for (entry, source) in c[i][..cols].iter_mut().zip(&b[j]) {
                *entry += v * source;
            }
        }
    }
    c
}

fn sandwich<const M: usize, const K: usize>(
    a: &Matrix<M, K>,
    p: &Square<K>,
    rows: usize,
    inner: usize,
) -> Square<M> {
    let ap = product(a, p, rows, inner, inner);
    let mut out = [[0.; M]; M];
    for (i, row) in a[..rows].iter().enumerate() {
        for (k, &v) in row[..inner].iter().enumerate() {
            if v == 0. {
                continue;
            }
            for (val, column) in out[i][..=i].iter_mut().zip(&ap) {
                *val += v * column[k];
            }
        }
        for j in 0..i {
            out[j][i] = out[i][j];
        }
    }
    out
}

fn add_block<const N: usize>(p: &mut Square<N>, i: usize, b: Square<3>, factor: f64) {
    for (j, row) in b.into_iter().enumerate() {
        for (k, value) in row.into_iter().enumerate() {
            p[i + j][i + k] += factor * value
        }
    }
}

fn left_jacobian(v: Vector) -> Result<Square<3>, EstimateError> {
    So3::dexp(tangent(scale(v, -1.)))
        .map(matrix)
        .map_err(|_| EstimateError::Arithmetic)
}

fn exp(v: Vector) -> Result<So3, EstimateError> {
    So3::exp(tangent(v)).map_err(|_| EstimateError::Arithmetic)
}

fn point(position: Vector, r: Square<3>, lever: Vector) -> Vector {
    add(position, apply(r, lever))
}

fn slot(mask: &[bool; FEET], id: usize) -> usize {
    9 + 3 * mask[..id].iter().filter(|&&on| on).count()
}

/// Diagonal prior variances in SI units. A zero bias prior together with
/// zero bias walk freezes that state for controlled model comparisons.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prior {
    pub rotation: Vector,
    pub velocity: Vector,
    pub position: Vector,
    pub gyro_bias: Vector,
    pub accel_bias: Vector,
}

impl Default for Prior {
    fn default() -> Self {
        Self {
            rotation: [1e-4; 3],
            velocity: [1e-4; 3],
            position: [1e-4; 3],
            gyro_bias: [1e-6; 3],
            accel_bias: [1e-4; 3],
        }
    }
}

#[derive(Clone, Debug)]
pub struct QuaternionEkf {
    pose: Pose,
    bias: Bias,
    gravity: Vector,
    noise: SensorNoise,
    tick: u64,
    pending: Option<ImuPacket>,
    feet: [Vector; FEET],
    active: [bool; FEET],
    p: Covariance,
    // First sample position and heading remain random. Transporting the
    // cross terms avoids charging an arbitrary initial gauge to drift.
    origin: Vector,
    anchor: Square<5>,
    cross: Matrix<MAX_STATE, 5>,
    axes: [bool; 2],
}

impl QuaternionEkf {
    pub fn new(
        pose: Pose,
        bias: Bias,
        gravity: Vector,
        noise: SensorNoise,
        prior: Prior,
    ) -> Result<Self, EstimateError> {
        let mut p = [[0.; MAX_STATE]; MAX_STATE];
        let variances = [
            prior.rotation,
            prior.velocity,
            prior.position,
            prior.gyro_bias,
            prior.accel_bias,
        ];
        for (i, v) in variances.into_iter().flatten().enumerate() {
            if !v.is_finite() || v < 0. || (i < 9 && v == 0.) {
                return Err(EstimateError::InvalidInput);
            }
            p[i][i] = v;
        }
        if !pose.finite()
            || !bias
                .gyro
                .into_iter()
                .chain(bias.accel)
                .chain(gravity)
                .all(f64::is_finite)
            || gravity[2] >= 0.
            || gravity[..2] != [0., 0.]
            || [
                noise.gyro,
                noise.accel,
                noise.gyro_walk,
                noise.accel_walk,
                noise.contact_walk,
                noise.lever,
                noise.slip_mps,
                noise.slip_factor,
            ]
            .into_iter()
            .any(|v| !v.is_finite() || v < 0.)
            || noise.slip_mps == 0.
            || noise.slip_factor < 1.
            || noise.lever == 0.
        {
            return Err(EstimateError::InvalidInput);
        }
        let mut anchor = [[0.; 5]; 5];
        let mut cross = [[0.; 5]; MAX_STATE];
        let gradients = [0, 1].map(|axis| heading(pose.attitude, axis).map(|(_, g)| g));
        let axes = gradients.map(|g| g.is_some());
        for i in 0..3 {
            anchor[i][i] = prior.position[i];
            cross[i + 6][i] = prior.position[i];
            for (j, gradient) in gradients.iter().enumerate() {
                if let Some(g) = gradient {
                    cross[i][3 + j] = g[i] * prior.rotation[i];
                    for (k, other) in gradients.iter().enumerate() {
                        if let Some(h) = other {
                            anchor[3 + j][3 + k] += cross[i][3 + j] * h[i];
                        }
                    }
                }
            }
        }
        Ok(Self {
            pose,
            bias,
            gravity,
            noise,
            tick: 0,
            pending: None,
            feet: [[0.; 3]; FEET],
            active: [false; FEET],
            p,
            origin: pose.position,
            anchor,
            cross,
            axes,
        })
    }

    pub fn contacts(&self) -> [Option<Vector>; FEET] {
        std::array::from_fn(|i| self.active[i].then_some(self.feet[i]))
    }

    fn dimension(&self) -> usize {
        slot(&self.active, FEET) + 6
    }

    fn map_errors(&mut self, transform: &Covariance, destination: usize) {
        let source = self.dimension();
        self.p = sandwich(transform, &self.p, destination, source);
        self.cross = product(transform, &self.cross, destination, source, 5);
    }

    fn aligned_covariance(
        &self,
        position: &Square<3>,
        cross: &Matrix<3, 5>,
    ) -> [Option<Square<3>>; 2] {
        [0, 1].map(|axis| {
            (self.axes[axis] && (self.tick > 0 || self.pending.is_some()))
                .then(|| self.relative_position(axis, position, cross))
        })
    }

    fn relative_position(
        &self,
        axis: usize,
        position: &Square<3>,
        cross: &Matrix<3, 5>,
    ) -> Square<3> {
        let mut initial = [[0.; 5]; 3];
        block(&mut initial, 0, 0, ID, -1.);
        for (row, rot) in initial
            .iter_mut()
            .zip(skew(sub(self.pose.position, self.origin)))
        {
            row[3 + axis] = rot[2];
        }
        let mut rel = sandwich(&initial, &self.anchor, 3, 5);
        for i in 0..3 {
            for j in 0..3 {
                rel[i][j] += position[i][j];
                for k in 0..5 {
                    rel[i][j] += initial[i][k] * cross[j][k] + initial[j][k] * cross[i][k];
                }
            }
        }
        rel
    }

    fn validate(&self) -> Result<(), EstimateError> {
        if !self.pose.finite()
            || self
                .p
                .iter()
                .flatten()
                .chain(self.cross.iter().flatten())
                .chain(self.feet.iter().flatten())
                .chain(self.bias.gyro.iter())
                .chain(self.bias.accel.iter())
                .any(|x| !x.is_finite())
            || (0..self.dimension()).any(|i| self.p[i][i] < 0.)
        {
            return Err(EstimateError::Arithmetic);
        }
        Ok(())
    }

    fn predict_nominal(
        &mut self,
        imu: &ImuPacket,
    ) -> Result<(Square<3>, Vector, Vector), EstimateError> {
        if self.pending.is_some() || self.tick.checked_add(1) != Some(imu.tick) {
            return Err(EstimateError::PacketOrder);
        }
        let dt = imu.period.value();
        if !dt.is_finite()
            || dt <= 0.
            || !imu
                .gyro
                .into_iter()
                .chain(imu.specific_force)
                .all(f64::is_finite)
        {
            return Err(EstimateError::InvalidInput);
        }
        let r = matrix(self.pose.attitude.matrix());
        let dt2 = 0.5 * dt * dt;
        let omega = scale(sub(imu.gyro, self.bias.gyro), dt);
        let specific_force =
            if frob_core::planted!(crate::planted::CATALOG, "inekf-planted-accel-bias") {
                add(imu.specific_force, [0.2, 0., 0.])
            } else {
                imu.specific_force
            };
        let force = apply(r, sub(specific_force, self.bias.accel));
        let a = add(force, self.gravity);
        self.pose.position = add(
            self.pose.position,
            add(scale(self.pose.velocity, dt), scale(a, dt2)),
        );
        self.pose.velocity = add(self.pose.velocity, scale(a, dt));
        self.pose.attitude = self
            .pose
            .attitude
            .compose(exp(omega)?)
            .map_err(|_| EstimateError::Arithmetic)?;
        self.pending = Some(*imu);
        Ok((r, omega, force))
    }

    fn predict(&mut self, imu: &ImuPacket) -> Result<Covariance, EstimateError> {
        let (r, omega, force) = self.predict_nominal(imu)?;
        let dt = imu.period.value();
        let dt2 = 0.5 * dt * dt;
        let n = self.dimension();
        let mut phi = eye(n);
        let gyro = mul(r, left_jacobian(omega)?);
        block(&mut phi, 0, n - 6, gyro, -dt);
        block(&mut phi, 3, 0, skew(force), -dt);
        block(&mut phi, 6, 0, skew(force), -dt2);
        block(&mut phi, 3, n - 3, r, -dt);
        block(&mut phi, 6, n - 3, r, -dt2);
        block(&mut phi, 6, 3, ID, dt);
        self.map_errors(&phi, n);
        add_block(
            &mut self.p,
            0,
            mul(gyro, transpose(gyro)),
            self.noise.gyro * dt,
        );
        let av = self.noise.accel * dt;
        for i in 0..3 {
            self.p[3 + i][3 + i] += av;
            self.p[3 + i][6 + i] += av * dt * 0.5;
            self.p[6 + i][3 + i] = self.p[3 + i][6 + i];
            self.p[6 + i][6 + i] += av * dt * dt * 0.25;
            self.p[n - 6 + i][n - 6 + i] += self.noise.gyro_walk * dt;
            self.p[n - 3 + i][n - 3 + i] += self.noise.accel_walk * dt;
        }
        self.validate()?;
        Ok(phi)
    }

    fn correct<const RIGHT: bool>(
        &mut self,
        h: &Matrix<MAX_OBS, MAX_STATE>,
        noise: &Square<MAX_OBS>,
        record: &mut InnovationRecord,
    ) -> Result<(), EstimateError> {
        let m = record.dimension;
        if m == 0 {
            return Ok(());
        }
        let n = self.dimension();
        record.covariance = sandwich(h, &self.p, m, n);
        for (row, obs) in record.covariance[..m].iter_mut().zip(noise) {
            for (x, &y) in row[..m].iter_mut().zip(obs) {
                *x += y;
            }
        }
        let solver = Cholesky::factor(&record.covariance, m)?;
        let hp = product(h, &self.p, m, n, n);
        let mut gain = [[0.; MAX_OBS]; MAX_STATE];
        let mut change = [0.; MAX_STATE];
        let mut joseph = eye(n);
        for i in 0..n {
            gain[i] = solver.solve(std::array::from_fn(|j| hp[j][i]));
            for (k, &weight) in gain[i][..m].iter().enumerate() {
                change[i] += weight * record.residual[k];
                for (x, y) in joseph[i][..n].iter_mut().zip(&h[k]) {
                    *x -= weight * y;
                }
            }
        }
        self.map_errors(&joseph, n);
        let knk = sandwich(&gain, noise, n, m);
        for (row, q) in self.p[..n].iter_mut().zip(&knk) {
            for (x, y) in row[..n].iter_mut().zip(q) {
                *x += y;
            }
        }
        if RIGHT {
            return invariant::retract_right(self, change);
        }
        let delta = |i: usize| [change[i], change[i + 1], change[i + 2]];
        let angle = delta(0);
        self.pose.attitude = exp(angle)?
            .compose(self.pose.attitude)
            .map_err(|_| EstimateError::Arithmetic)?;
        self.pose.velocity = add(self.pose.velocity, delta(3));
        self.pose.position = add(self.pose.position, delta(6));
        for (id, foot) in self.feet.iter_mut().enumerate() {
            if self.active[id] {
                *foot = add(*foot, delta(slot(&self.active, id)));
            }
        }
        self.bias.gyro = add(self.bias.gyro, delta(n - 6));
        self.bias.accel = add(self.bias.accel, delta(n - 3));
        // Recenter the attitude tangent on the new nominal quaternion.
        let mut reset = eye(n);
        block(&mut reset, 0, 0, left_jacobian(angle)?, 1.);
        self.map_errors(&reset, n);
        Ok(())
    }

    fn resize<const RIGHT: bool>(&mut self, packet: &ProprioPacket, factors: [f64; FEET]) {
        let active = packet.contacts.map(|foot| foot.is_some());
        if active == self.active {
            return;
        }
        let r = matrix(self.pose.attitude.matrix());
        let mut j = eye(9);
        let old = self.dimension() - 6;
        let new = slot(&active, FEET);
        block(&mut j, new, old, ID, 1.);
        block(&mut j, new + 3, old + 3, ID, 1.);
        for (id, contact) in packet.contacts.iter().enumerate() {
            let Some(foot) = contact else { continue };
            let row = slot(&active, id);
            if self.active[id] {
                block(&mut j, row, slot(&self.active, id), ID, 1.);
            } else {
                self.feet[id] = point(self.pose.position, r, foot.lever);
                block(&mut j, row, 6, ID, 1.);
                // In the right chart the common rotation of foot and
                // position has already been factored out.
                if !RIGHT {
                    block(&mut j, row, 0, skew(apply(r, foot.lever)), -1.);
                }
            }
        }
        self.map_errors(&j, new + 6);
        for (id, contact) in packet.contacts.iter().enumerate() {
            if self.active[id] {
                continue;
            }
            if let Some(foot) = contact {
                let body = foot
                    .covariance_body
                    .unwrap_or(diagonal([self.noise.lever; 3]));
                add_block(
                    &mut self.p,
                    slot(&active, id),
                    sandwich(&r, &body, 3, 3),
                    factors[id],
                );
            }
        }
        self.active = active;
    }

    fn measure<const RIGHT: bool>(
        &mut self,
        packet: &ProprioPacket,
    ) -> Result<(InnovationRecord, Matrix<MAX_OBS, MAX_STATE>), EstimateError> {
        let imu = self.pending.ok_or(EstimateError::PacketOrder)?;
        if imu.tick != packet.tick {
            return Err(EstimateError::PacketOrder);
        }
        if packet.wheels.is_some() && packet.contacts.iter().any(Option::is_some) {
            return Err(EstimateError::InvalidInput);
        }
        let mut h = [[0.; MAX_STATE]; MAX_OBS];
        let mut measurement = [[0.; MAX_OBS]; MAX_OBS];
        let mut record = InnovationRecord::default();
        let mut factors = [1.; FEET];
        let r = matrix(self.pose.attitude.matrix());
        let angular = skew(sub(imu.gyro, self.bias.gyro));
        for id in 0..FEET {
            let (body, noise, speed) = if let Some(foot) = packet.contacts[id] {
                let velocity = add(apply(angular, foot.lever), foot.velocity_body);
                (
                    foot.lever,
                    foot.covariance_body
                        .unwrap_or(diagonal([self.noise.lever; 3])),
                    norm(point(self.pose.velocity, r, velocity)),
                )
            } else if let Some(wheel) = packet.wheels.filter(|_| id == 0) {
                (
                    wheel.velocity_body,
                    wheel.covariance_body,
                    wheel.slip.value(),
                )
            } else {
                continue;
            };
            if !speed.is_finite() || speed < 0. || !body.into_iter().all(f64::is_finite) {
                return Err(EstimateError::InvalidInput);
            }
            Cholesky::factor(&noise, 3)?;
            let slipping = speed > self.noise.slip_mps;
            if RIGHT
                && slipping
                && frob_core::planted!(crate::planted::CATALOG, "inekf-drop-slipping-contact")
            {
                continue;
            }
            record.speed[id] = Some(Velocity::new(speed));
            record.slipping[id] = slipping;
            if slipping
                && !(RIGHT
                    && frob_core::planted!(crate::planted::CATALOG, "inekf-trust-slipping-contact"))
            {
                factors[id] = self.noise.slip_factor;
            }
            let at = record.dimension;
            let rotated = apply(r, body);
            let residual = if packet.wheels.is_some() {
                block(&mut h, at, 3, ID, 1.);
                sub(rotated, self.pose.velocity)
            } else if self.active[id] {
                let col = slot(&self.active, id);
                add_block(
                    &mut self.p,
                    col,
                    ID,
                    self.noise.contact_walk * imu.period.value() * factors[id],
                );
                block(&mut h, at, 6, ID, -1.);
                block(&mut h, at, col, ID, 1.);
                sub(rotated, sub(self.feet[id], self.pose.position))
            } else {
                continue;
            };
            if !RIGHT
                || frob_core::planted!(
                    crate::planted::CATALOG,
                    "inekf-comparator-rank-linearization"
                )
            {
                block(&mut h, at, 0, skew(rotated), 1.);
            }
            add_block(
                &mut measurement,
                at,
                sandwich(&r, &noise, 3, 3),
                factors[id],
            );
            record.residual[at..at + 3].copy_from_slice(&residual);
            record.downweighted[at..at + 3].fill(slipping);
            record.dimension += 3;
        }
        // One common prior for all maintained feet. Retired feet have no
        // rows in H, so marginalization commutes with this correction.
        self.correct::<RIGHT>(&h, &measurement, &mut record)?;
        self.resize::<RIGHT>(packet, factors);
        self.tick = imu.tick;
        self.pending = None;
        self.validate()?;
        Ok((record, h))
    }
}

impl Estimator for QuaternionEkf {
    fn propagate(&mut self, imu: &ImuPacket) -> Result<(), EstimateError> {
        let mut next = self.clone();
        next.predict(imu)?;
        *self = next;
        Ok(())
    }
    fn update(&mut self, packet: &ProprioPacket) -> Result<InnovationRecord, EstimateError> {
        let mut next = self.clone();
        let (innovation, _) = next.measure::<false>(packet)?;
        *self = next;
        Ok(innovation)
    }
    fn pose(&self) -> Pose {
        self.pose
    }
    fn covariance(&self) -> CovarianceView<'_> {
        CovarianceView {
            matrix: &self.p,
            dimension: self.dimension(),
            convention: self.error_convention(),
            relative_position: self.aligned_covariance(
                &std::array::from_fn(|i| std::array::from_fn(|j| self.p[6 + i][6 + j])),
                &std::array::from_fn(|i| self.cross[6 + i]),
            ),
        }
    }
    fn error_convention(&self) -> ErrorConvention {
        ErrorConvention::Additive
    }
    fn bias(&self) -> Bias {
        self.bias
    }
}

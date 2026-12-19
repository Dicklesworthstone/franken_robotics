//! Biped contact-aided right-invariant filter. In the live principal block,
//! errors are rotation, velocity, position, gyro bias, accelerometer bias,
//! then one world landmark per loaded foot in left-to-right order. Biases
//! stay in body coordinates. Only the first 15 + 3k rows/columns exist.
//!
//! The two-foot bound keeps the filter allocation-free. A tick first drops
//! released contacts, propagates, updates all continuing contacts together,
//! then augments touchdowns. A switch-on sample is never used twice.

use frob_lie::{LieGroup, Mat3, So3, So3Tangent, Vec3};

use super::contact::{ContactOdometry, Observation, ReplayError};
use super::{Se23State, mat3_mul, mat3_vec};

type V = [f64; 3];
type Square<const N: usize> = [[f64; N]; N];
const VELOCITY: usize = 3;
const POSITION: usize = 6;
const GYRO: usize = 9;
const ACCEL: usize = 12;
const BASE: usize = 15;
const MAX: usize = BASE + 6;
type Cov = Square<MAX>;

/// White noise power per second for the continuous states, and variance
/// per sample for the foot-centre measurement in the IMU frame. All are
/// isotropic, in SI. `lever` is the *post-kinematics* position variance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SensorNoise {
    pub gyro: f64,
    pub accel: f64,
    pub gyro_walk: f64,
    pub accel_walk: f64,
    pub contact_walk: f64,
    pub lever: f64,
    pub slip_mps: f64,
    pub slip_factor: f64,
}

impl SensorNoise {
    /// Declared synthetic sensor model for the kitchen pilot. The floor and
    /// body never select different noise settings. These are not hardware
    /// calibration claims. The slip threshold includes sole compliance.
    pub const KITCHEN: Self = Self {
        gyro: 1e-6,
        accel: 4e-4,
        gyro_walk: 1e-10,
        accel_walk: 1e-6,
        contact_walk: 1e-5,
        lever: 4e-8,
        slip_mps: 0.25,
        slip_factor: 100.,
    };
}

/// A joint innovation. Only the leading `dimension` entries of z and the
/// corresponding square of S are populated. Speeds are absent at touchdown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Innovation {
    pub dimension: usize,
    pub residual: [f64; 6],
    pub covariance: Square<6>,
    pub nis: f64,
    pub speed_mps: [Option<f64>; 2],
    pub downweighted: [bool; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct LandmarkFilter {
    state: Se23State,
    gyro_bias: V,
    accel_bias: V,
    feet: [Option<V>; 2],
    levers: [Option<V>; 2],
    p: Cov,
    period: f64,
    previous: Option<f64>,
    noise: SensorNoise,
}

fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] + b[i])
}

fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}

fn skew([x, y, z]: V) -> Square<3> {
    [[0., -z, y], [z, 0., -x], [-y, x, 0.]]
}

fn tangent([x, y, z]: V) -> So3Tangent {
    So3Tangent::new(Vec3::new(x, y, z))
}

fn rows(a: Mat3) -> Square<3> {
    std::array::from_fn(|i| std::array::from_fn(|j| a.m[3 * i + j]))
}

fn exp(w: V) -> Result<Square<3>, ReplayError> {
    let r = So3::exp(tangent(w)).map_err(|_| ReplayError::Divergence)?;
    Ok(rows(r.matrix()))
}

fn identity(n: usize) -> Cov {
    let mut a = [[0.; MAX]; MAX];
    for (i, row) in a[..n].iter_mut().enumerate() {
        row[i] = 1.;
    }
    a
}

fn block(a: &mut Cov, i: usize, j: usize, b: Square<3>, scale: f64) {
    for (row, source) in a[i..i + 3].iter_mut().zip(b) {
        for (entry, value) in row[j..j + 3].iter_mut().zip(source) {
            *entry = scale * value;
        }
    }
}

/// A P Aᵀ, accumulating only one triangle of the symmetric result.
fn congruence(a: &Cov, p: &Cov, n: usize) -> Cov {
    let mut out = [[0.; MAX]; MAX];
    for i in 0..n {
        let mut ap = [0.; MAX];
        for (&x, row) in a[i][..n].iter().zip(p) {
            if x != 0. {
                for (y, z) in ap[..n].iter_mut().zip(row) {
                    *y += x * z;
                }
            }
        }
        for j in 0..=i {
            let dot = ap[..n].iter().zip(a[j]).map(|(x, y)| x * y).sum();
            out[i][j] = dot;
            out[j][i] = dot;
        }
    }
    out
}

fn cholesky<const N: usize>(a: &Square<N>, n: usize) -> Result<Square<N>, ReplayError> {
    let mut l = [[0.; N]; N];
    for i in 0..n {
        for j in 0..=i {
            let v = a[i][j] - (0..j).map(|k| l[i][k] * l[j][k]).sum::<f64>();
            if !v.is_finite() || (i == j && v <= 0.) {
                return Err(ReplayError::Divergence);
            }
            l[i][j] = if i == j { v.sqrt() } else { v / l[j][j] };
        }
    }
    Ok(l)
}

/// Solve (L Lᵀ) x = b without forming an inverse.
fn solve(l: &Square<6>, mut b: [f64; 6], n: usize) -> [f64; 6] {
    for i in 0..n {
        b[i] = (b[i] - (0..i).map(|k| l[i][k] * b[k]).sum::<f64>()) / l[i][i];
    }
    for i in (0..n).rev() {
        b[i] = (b[i] - (i + 1..n).map(|k| l[k][i] * b[k]).sum::<f64>()) / l[i][i];
    }
    b
}

impl LandmarkFilter {
    /// Start level at rest. Transform the entire initial covariance from the
    /// local frame, including position/attitude cross-covariance at `origin`.
    pub fn new(period: f64, yaw: f64, origin: V, noise: SensorNoise) -> Result<Self, ReplayError> {
        if ![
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
        .all(|x| x.is_finite() && x > 0.)
            || noise.slip_factor < 1.
        {
            return Err(ReplayError::Configuration);
        }
        let state = ContactOdometry::new(period, yaw, origin, 1.)?
            .filter()
            .state;
        let mut filter = Self {
            state,
            gyro_bias: [0.; 3],
            accel_bias: [0.; 3],
            feet: [None; 2],
            levers: [None; 2],
            p: [[0.; MAX]; MAX],
            period,
            previous: None,
            noise,
        };
        let variance = [1e-4, 0.05, 1e-4, 1e-6, 1e-4];
        for i in 0..BASE {
            filter.p[i][i] = variance[i / 3];
        }
        filter.p = congruence(&filter.adjoint(), &filter.p, BASE);
        cholesky(&filter.p, BASE)?;
        Ok(filter)
    }

    #[must_use]
    pub fn state(&self) -> Se23State {
        self.state
    }

    #[must_use]
    pub fn biases(&self) -> (V, V) {
        (self.gyro_bias, self.accel_bias)
    }

    #[must_use]
    pub fn landmarks(&self) -> [Option<V>; 2] {
        self.feet
    }

    #[must_use]
    pub fn dimension(&self) -> usize {
        BASE + 3 * self.feet.iter().flatten().count()
    }

    /// Each row has the fixed backing capacity. The first `dimension()`
    /// columns are live. No prior on absent feet survives marginalization.
    #[must_use]
    pub fn covariance(&self) -> &[[f64; MAX]] {
        &self.p[..self.dimension()]
    }

    fn adjoint(&self) -> Cov {
        let mut ad = identity(self.dimension());
        let r = self.state.r;
        block(&mut ad, 0, 0, r, 1.);
        let points = [(VELOCITY, self.state.v), (POSITION, self.state.p)];
        let feet = self
            .feet
            .iter()
            .flatten()
            .enumerate()
            .map(|(i, &d)| (BASE + 3 * i, d));
        for (i, point) in points.into_iter().chain(feet) {
            block(&mut ad, i, i, r, 1.);
            block(&mut ad, i, 0, mat3_mul(skew(point), r), 1.);
        }
        ad
    }

    // Reindex by foot identity, even when left liftoff moves right into slot
    // zero. At touchdown ξ_d = ξ_p + R w; copy every position correlation.
    fn resize(&mut self, next: [Option<V>; 2]) {
        if self.feet.map(|v| v.is_some()) == next.map(|v| v.is_some()) {
            return;
        }
        let mut index = std::array::from_fn::<_, MAX, _>(|i| i);
        let mut variance = [0.; MAX];
        let (mut old, mut new) = (BASE, BASE);
        for (i, lever) in next.into_iter().enumerate() {
            let active = self.feet[i].is_some();
            if let Some(h) = lever {
                for j in 0..3 {
                    index[new + j] = if active { old + j } else { POSITION + j };
                    if !active {
                        variance[new + j] = self.noise.lever;
                    }
                }
                self.feet[i].get_or_insert_with(|| add(self.state.p, mat3_vec(self.state.r, h)));
                new += 3;
            } else {
                self.feet[i] = None;
            }
            if active {
                old += 3;
            }
        }
        let mut p = [[0.; MAX]; MAX];
        for i in 0..new {
            for j in 0..new {
                p[i][j] = self.p[index[i]][index[j]];
            }
            p[i][i] += variance[i];
        }
        self.p = p;
    }

    /// Φ has the exact nilpotent group block (g× drives v, v drives p)
    /// and first-order bias columns. Noise is transported by Ad_X before Φ.
    fn propagate_covariance(&mut self, dt: f64, weights: &[f64; 6]) {
        let n = self.dimension();
        let ad = self.adjoint();
        let mut phi = identity(n);
        let gravity = skew([0., 0., -9.80665]);
        block(&mut phi, VELOCITY, 0, gravity, dt);
        block(&mut phi, POSITION, 0, gravity, 0.5 * dt * dt);
        for i in 0..3 {
            phi[POSITION + i][VELOCITY + i] = dt;
        }
        for i in (0..GYRO).chain(BASE..n) {
            for j in 0..3 {
                phi[i][GYRO + j] = -dt * ad[i][j];
                phi[i][ACCEL + j] = -dt * ad[i][VELOCITY + j];
            }
        }
        let q = self.noise;
        let mut noise = [[0.; MAX]; MAX];
        let density = [q.gyro, q.accel, 0., q.gyro_walk, q.accel_walk];
        for i in 0..BASE {
            noise[i][i] = density[i / 3] * dt;
        }
        for i in BASE..n {
            noise[i][i] = weights[i - BASE] * q.contact_walk * dt;
        }
        let mut p = congruence(&ad, &noise, n);
        for (row, prior) in p[..n].iter_mut().zip(&self.p) {
            for (x, y) in row[..n].iter_mut().zip(prior) {
                *x += y;
            }
        }
        self.p = congruence(&phi, &p, n);
    }

    /// One left group exponential. V(w) = J_right(-w) acts on *all*
    /// translation columns, while biases receive an additive correction.
    fn retract(&mut self, dx: [f64; MAX]) -> Result<(), ReplayError> {
        let column = |i: usize| [dx[i], dx[i + 1], dx[i + 2]];
        let w = column(0);
        let rot = exp(w)?;
        let v = rows(So3::dexp(tangent(w.map(|x| -x))).map_err(|_| ReplayError::Divergence)?);
        let update = |p, i| add(mat3_vec(rot, p), mat3_vec(v, column(i)));
        self.state.r = mat3_mul(rot, self.state.r);
        self.state.v = update(self.state.v, VELOCITY);
        self.state.p = update(self.state.p, POSITION);
        for (i, d) in self.feet.iter_mut().flatten().enumerate() {
            *d = update(*d, BASE + 3 * i);
        }
        self.gyro_bias = add(self.gyro_bias, column(GYRO));
        self.accel_bias = add(self.accel_bias, column(ACCEL));
        Ok(())
    }

    // H has just two nonzeros per row, +1 on the landmark and -1 on p.
    // A single solve preserves the shared position/attitude correlations.
    fn correct(&mut self, obs: &mut Innovation, weights: [f64; 6]) -> Result<(), ReplayError> {
        let n = self.dimension();
        let m = obs.dimension;
        if m == 0 {
            return Ok(());
        }
        let noise = weights.map(|w| w * self.noise.lever);
        let mut gain = [[0.; 6]; MAX];
        for (i, row) in gain[..n].iter_mut().enumerate() {
            for (j, x) in row[..m].iter_mut().enumerate() {
                *x = self.p[i][BASE + j] - self.p[i][POSITION + j % 3];
            }
        }
        for i in 0..m {
            for j in 0..=i {
                let s = gain[BASE + i][j] - gain[POSITION + i % 3][j];
                obs.covariance[i][j] = s;
                obs.covariance[j][i] = s;
            }
            obs.covariance[i][i] += noise[i];
        }
        let l = cholesky(&obs.covariance, m)?;
        let dot = |a: [f64; 6]| {
            a[..m]
                .iter()
                .zip(obs.residual)
                .map(|(x, y)| x * y)
                .sum::<f64>()
        };
        obs.nis = dot(solve(&l, obs.residual, m));
        if !obs.nis.is_finite() || obs.nis < 0. {
            return Err(ReplayError::Divergence);
        }
        let mut dx = [0.; MAX];
        let mut a = identity(n);
        for i in 0..n {
            gain[i] = solve(&l, gain[i], m);
            dx[i] = dot(gain[i]);
            for j in 0..m {
                a[i][BASE + j] -= gain[i][j];
                a[i][POSITION + j % 3] += gain[i][j];
            }
        }
        self.retract(dx)?;
        let mut joseph = congruence(&a, &self.p, n);
        for i in 0..n {
            for j in 0..=i {
                let knk = (0..m)
                    .map(|h| gain[i][h] * noise[h] * gain[j][h])
                    .sum::<f64>();
                joseph[i][j] += knk;
                joseph[j][i] = joseph[i][j];
            }
        }
        self.p = joseph;
        Ok(())
    }

    /// All changes, including contact history, commit only after successful
    /// clock, finite-state and positive-definite covariance checks.
    pub fn step(&mut self, row: Observation) -> Result<Innovation, ReplayError> {
        let dt = row.checked_dt(self.previous, self.period)?;
        let mut next = self.clone();
        next.resize(std::array::from_fn(|i| self.levers[i].and(row.stance[i])));
        let omega = sub(row.gyro, self.gyro_bias);
        let a = add(
            mat3_vec(self.state.r, sub(row.accel, self.accel_bias)),
            [0., 0., -9.80665],
        );
        let r = mat3_mul(self.state.r, exp(omega.map(|x| x * dt))?);
        let v = add(self.state.v, a.map(|x| x * dt));
        let p =
            std::array::from_fn(|i| self.state.p[i] + self.state.v[i] * dt + 0.5 * a[i] * dt * dt);
        let mut obs = Innovation {
            dimension: 0,
            residual: [0.; 6],
            covariance: [[0.; 6]; 6],
            nis: 0.,
            speed_mps: [None; 2],
            downweighted: [false; 2],
        };
        let mut weights = [1.; 6];
        for i in 0..2 {
            if let (Some(d), Some(h), Some(old)) = (next.feet[i], row.stance[i], self.levers[i]) {
                let lever = mat3_vec(r, h);
                // Difference in world axes includes the gyro × lever term.
                let delta = sub(lever, mat3_vec(self.state.r, old));
                let velocity = add(v, delta.map(|x| x / dt));
                let speed = velocity.iter().map(|x| x * x).sum::<f64>().sqrt();
                if !speed.is_finite() {
                    return Err(ReplayError::Divergence);
                }
                obs.speed_mps[i] = Some(speed);
                let j = obs.dimension;
                if speed > self.noise.slip_mps {
                    obs.downweighted[i] = true;
                    weights[j..j + 3].fill(self.noise.slip_factor);
                }
                obs.residual[j..j + 3].copy_from_slice(&sub(lever, sub(d, p)));
                obs.dimension += 3;
            }
        }
        next.propagate_covariance(dt, &weights);
        next.state = Se23State { r, v, p };
        next.correct(&mut obs, weights)?;
        next.resize(row.stance);
        next.levers = row.stance;
        next.previous = Some(row.time);
        if !next
            .state
            .r
            .iter()
            .flatten()
            .chain(&next.state.v)
            .chain(&next.state.p)
            .chain(next.feet.iter().flatten().flatten())
            .chain(&next.gyro_bias)
            .chain(&next.accel_bias)
            .all(|x| x.is_finite())
        {
            return Err(ReplayError::Divergence);
        }
        cholesky(&next.p, next.dimension())?;
        *self = next;
        Ok(obs)
    }
}

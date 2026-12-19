//! Sensor-only interface. No trajectory truth is part of either packet.

use frob_core::qty::{Time, Velocity};
use frob_lie::{Mat3, So3, So3Tangent, Vec3};

pub use crate::iekf_se23::landmarks::SensorNoise;

pub const FEET: usize = 4;
pub const MAX_STATE: usize = 15 + 3 * FEET;
pub const MAX_OBS: usize = 3 * FEET;
pub type Vector = [f64; 3];
pub type Matrix<const R: usize, const C: usize> = [[f64; C]; R];
pub type Square<const N: usize> = Matrix<N, N>;
pub type Covariance = Square<MAX_STATE>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorConvention {
    /// World attitude tangent, ordinary world vector errors.
    Additive,
    /// log(X_hat X^-1)
    RightInvariant,
    /// log(X^-1 X_hat)
    LeftInvariant,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub attitude: So3,
    pub velocity: Vector,
    pub position: Vector,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            attitude: So3::identity(),
            velocity: [0.; 3],
            position: [0.; 3],
        }
    }
}

impl Pose {
    pub(super) fn finite(self) -> bool {
        self.position
            .into_iter()
            .chain(self.velocity)
            .all(f64::is_finite)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bias {
    pub gyro: Vector,
    pub accel: Vector,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImuPacket {
    /// Monotone step index, starting at one.
    pub tick: u64,
    pub period: Time,
    pub gyro: Vector,
    pub specific_force: Vector,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootKinematics {
    pub lever: Vector,
    /// J(q) q_dot, relative to the IMU origin in body coordinates.
    pub velocity_body: Vector,
    /// J(q) Cov(q) J(q)^T. None uses the isotropic sensor card variance.
    pub covariance_body: Option<Square<3>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelOdometry {
    pub velocity_body: Vector,
    pub covariance_body: Square<3>,
    pub slip: Velocity,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProprioPacket {
    pub tick: u64,
    /// Stable foot identities. None is an open switch after hysteresis.
    pub contacts: [Option<FootKinematics>; FEET],
    /// Wheel and planted-foot updates are mutually exclusive.
    pub wheels: Option<WheelOdometry>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InnovationRecord {
    /// Leading rows only. A touchdown is an augmentation, never a second measurement.
    pub dimension: usize,
    pub residual: [f64; MAX_OBS],
    pub covariance: Square<MAX_OBS>,
    /// Per-row status, so a slipping foot does not mask other observations.
    pub downweighted: [bool; MAX_OBS],
    pub speed: [Option<Velocity>; FEET],
    pub slipping: [bool; FEET],
}

#[derive(Debug, Clone, Copy)]
pub struct CovarianceView<'a> {
    pub convention: ErrorConvention,
    /// Ordered rotation, velocity, position, contacts by identity, gyro and accel bias.
    pub matrix: &'a Covariance,
    pub dimension: usize,
    /// Covariance of position relative to the first sample after yaw alignment,
    /// expressed in the filter's original world frame, for the two possible
    /// initial heading axes x and y. None at the anchor or for a vertical axis.
    pub relative_position: [Option<Square<3>>; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EstimateError {
    PacketOrder,
    InvalidInput,
    NonPositiveCovariance,
    Arithmetic,
    Window,
    Convention,
}

pub trait Estimator {
    fn propagate(&mut self, imu: &ImuPacket) -> Result<(), EstimateError>;
    fn update(&mut self, packet: &ProprioPacket) -> Result<InnovationRecord, EstimateError>;
    fn pose(&self) -> Pose;
    fn covariance(&self) -> CovarianceView<'_>;
    fn error_convention(&self) -> ErrorConvention;
    fn bias(&self) -> Bias;
}

pub(super) fn tangent(v: Vector) -> So3Tangent {
    So3Tangent::new(Vec3::new(v[0], v[1], v[2]))
}

pub(super) fn matrix(m: Mat3) -> Square<3> {
    std::array::from_fn(|i| std::array::from_fn(|j| m.m[i * 3 + j]))
}

pub(super) fn add(a: Vector, b: Vector) -> Vector {
    std::array::from_fn(|i| a[i] + b[i])
}

pub(super) fn sub(a: Vector, b: Vector) -> Vector {
    std::array::from_fn(|i| a[i] - b[i])
}

pub(super) fn scale(a: Vector, factor: f64) -> Vector {
    a.map(|x| x * factor)
}

pub(super) fn skew([x, y, z]: Vector) -> Square<3> {
    [[0., -z, y], [z, 0., -x], [-y, x, 0.]]
}

pub(super) fn norm(v: Vector) -> f64 {
    dot(v, v).sqrt()
}

pub(super) fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn apply(m: Square<3>, v: Vector) -> Vector {
    m.map(|row| dot(row, v))
}

pub(super) fn transpose<const N: usize>(a: Square<N>) -> Square<N> {
    std::array::from_fn(|i| std::array::from_fn(|j| a[j][i]))
}

pub(super) fn mul(a: Square<3>, b: Square<3>) -> Square<3> {
    let bt = transpose(b);
    a.map(|row| bt.map(|col| dot(row, col)))
}

pub(super) fn diagonal(v: Vector) -> Square<3> {
    [[v[0], 0., 0.], [0., v[1], 0.], [0., 0., v[2]]]
}

pub(super) fn block<const R: usize, const C: usize>(
    dst: &mut Matrix<R, C>,
    row: usize,
    col: usize,
    source: Square<3>,
    gain: f64,
) {
    for (i, values) in source.into_iter().enumerate() {
        for (j, value) in values.into_iter().enumerate() {
            dst[row + i][col + j] = value * gain;
        }
    }
}

pub(super) const ID: Square<3> = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];

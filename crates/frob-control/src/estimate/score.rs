//! Translation and yaw are the only free parameters. The paired runner
//! calls each filter on the recorded packets before supplying any truth.

use super::{
    api::*,
    statistics::{ChiSquare, chi_square_quantile, quadratic},
};
use frob_core::id::{Blake3, hash_blob};
use frob_core::qty::{Angle, Length, Velocity};
use frob_core::refusal::{Refusal, RefusalCode, Repair, RetryPolicy};
use frob_lie::{LieGroup, So3};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Alignment {
    #[default]
    InitialYawTranslation,
    FittedScale,
    FullRotation,
    TimeWarp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScoringError {
    Refused(Box<Refusal>),
    Estimate(EstimateError),
}

impl From<EstimateError> for ScoringError {
    fn from(error: EstimateError) -> Self {
        Self::Estimate(error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gauge {
    pub yaw: Angle,
    pub translation: Vector,
    /// 0 for body x, 1 for body y. Both trajectories use the same axis.
    pub axis: usize,
}

pub(super) fn heading(attitude: So3, axis: usize) -> Option<(f64, Vector)> {
    let r = matrix(attitude.matrix());
    let [x, y, z] = r.map(|row| row[axis]);
    if x.hypot(y) < 1e-3 {
        return None;
    }
    let norm2 = x * x + y * y;
    // d atan2(u_y,u_x) / d(δθ), for u -> Exp(δθ) u.
    Some((y.atan2(x), [-x * z / norm2, -y * z / norm2, 1.]))
}

fn yaw_rotation(yaw: f64) -> Square<3> {
    // Keep sin and cos as distinct libm calls across debug and release so LLVM does
    // not fuse them into __sincos_stret/sincos with a 1-ULP release rounding difference.
    let s = yaw.sin();
    let c = std::hint::black_box(yaw).cos();
    [[c, -s, 0.], [s, c, 0.], [0., 0., 1.]]
}

pub fn gauge_align(truth: Pose, estimate: Pose, rule: Alignment) -> Result<Gauge, ScoringError> {
    if rule != Alignment::InitialYawTranslation {
        return Err(ScoringError::Refused(Box::new(Refusal::new(
            RefusalCode::FrobRef464,
            "An estimator was scored with a fitted scale, or an estimated-state run lacks a sensor the filter needs",
            "/alignment",
            format!("{rule:?}"),
            "one initial translation and yaw",
            "",
            RetryPolicy::AfterChange,
            vec![
                Repair::new("Score with translation and yaw alignment only"),
                Repair::new("Add the sensor, or run privileged and say so"),
            ],
        ))));
    }
    if !truth.finite() || !estimate.finite() {
        return Err(EstimateError::InvalidInput.into());
    }
    // Two almost equal rotations may straddle the projection threshold.
    // Comparing different body axes then charges roll as spurious yaw.
    let (axis, yaw) = (0..2)
        .find_map(|axis| {
            let (t, _) = heading(truth.attitude, axis)?;
            let (e, _) = heading(estimate.attitude, axis)?;
            Some((axis, t - e))
        })
        .ok_or(EstimateError::Convention)?;
    let translation = sub(truth.position, apply(yaw_rotation(yaw), estimate.position));
    if !translation.into_iter().all(f64::is_finite) {
        return Err(EstimateError::Arithmetic.into());
    }
    Ok(Gauge {
        yaw: Angle::new(yaw),
        translation,
        axis,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionScore {
    pub gauge: Gauge,
    pub aligned_drift: Length,
    pub distance: Length,
    pub drift_fraction: Option<f64>,
    pub max_aligned_error: Length,
    pub tilt_error: Angle,
    pub velocity_error: Velocity,
    /// Informational only. No threshold or flag consumes this fit.
    pub aligned_rms: Length,
}

fn body_velocity(pose: Pose) -> Vector {
    apply(transpose(matrix(pose.attitude.matrix())), pose.velocity)
}

// The shortest rotation carrying world gravity into its estimated
// direction removes the arbitrary heading even for a large yaw offset.
fn tilt(truth: Pose, estimate: Pose) -> Vector {
    let gravity = matrix(truth.attitude.matrix())[2];
    let [x, y, z] = apply(matrix(estimate.attitude.matrix()), gravity);
    let horizontal = x.hypot(y);
    if horizontal == 0. {
        return [if z < 0. { std::f64::consts::PI } else { 0. }, 0., 0.];
    }
    let ratio = horizontal.atan2(z) / horizontal;
    [-y * ratio, x * ratio, 0.]
}

pub fn trajectory_score(
    truth: &[Pose],
    estimate: &[Pose],
    rule: Alignment,
) -> Result<MotionScore, ScoringError> {
    if truth.len() != estimate.len() || truth.len() < 2 {
        return Err(EstimateError::Window.into());
    }
    let gauge = gauge_align(truth[0], estimate[0], rule)?;
    let rotation = yaw_rotation(gauge.yaw.value());
    let mut max_aligned_error = 0_f64;
    let mut aligned_drift = 0.;
    let mut distance = 0.;
    let mut t = [0.; 3];
    let mut e = [0.; 3];
    for (i, (&x, &y)) in truth.iter().zip(estimate).enumerate() {
        if !x.finite() || !y.finite() {
            return Err(EstimateError::InvalidInput.into());
        }
        if i > 0 {
            distance += norm(sub(x.position, truth[i - 1].position))
        }
        aligned_drift = norm(sub(
            x.position,
            add(apply(rotation, y.position), gauge.translation),
        ));
        max_aligned_error = max_aligned_error.max(aligned_drift);
        t = add(t, x.position);
        e = add(e, y.position);
    }
    let w = 1. / truth.len() as f64;
    t = scale(t, w);
    e = scale(e, w);
    let centered = || {
        truth
            .iter()
            .zip(estimate)
            .map(|(x, y)| (sub(x.position, t), sub(y.position, e)))
    };
    let mut cross = 0.;
    let mut inner = 0.;
    for (u, v) in centered() {
        cross += v[0] * u[1] - v[1] * u[0];
        inner += v[0] * u[0] + v[1] * u[1];
    }
    let least_squares = yaw_rotation(cross.atan2(inner));
    let aligned_rms = (w * centered()
        .map(|(x, y)| {
            let delta = sub(x, apply(least_squares, y));
            dot(delta, delta)
        })
        .sum::<f64>())
    .sqrt();
    let x = truth[truth.len() - 1];
    let y = estimate[estimate.len() - 1];
    let tilt_error = norm(tilt(x, y));
    let velocity_error = norm(sub(body_velocity(y), body_velocity(x)));
    let drift_fraction = (distance > 0.).then(|| aligned_drift / distance);
    if ![
        distance,
        aligned_drift,
        aligned_rms,
        max_aligned_error,
        tilt_error,
        velocity_error,
        drift_fraction.unwrap_or(0.),
    ]
    .into_iter()
    .all(f64::is_finite)
    {
        return Err(EstimateError::Arithmetic.into());
    }
    Ok(MotionScore {
        gauge,
        aligned_drift: Length::new(aligned_drift),
        distance: Length::new(distance),
        drift_fraction,
        max_aligned_error: Length::new(max_aligned_error),
        tilt_error: Angle::new(tilt_error),
        velocity_error: Velocity::new(velocity_error),
        aligned_rms: Length::new(aligned_rms),
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScoringManifest {
    pub alignment: Alignment,
    pub consistency_level: f64,
    pub coverage_level: f64,
    pub upper_nees_level: f64,
    pub min_coverage: f64,
    pub max_drift: f64,
    pub seed: u64,
    pub packets: u64,
}

impl ScoringManifest {
    pub const fn new(seed: u64, packets: u64) -> Self {
        Self {
            alignment: Alignment::InitialYawTranslation,
            consistency_level: 0.95,
            coverage_level: 0.95,
            upper_nees_level: 0.999,
            min_coverage: 0.8,
            max_drift: 0.02,
            seed,
            packets,
        }
    }

    /// Versioned fixed-width encoding. A packet window starts at tick zero
    /// and ends at the checked tick inclusive.
    pub fn digest(self) -> Blake3 {
        let mut bytes = b"frob.estimator-scoring/1\0".to_vec();
        bytes.push(match self.alignment {
            Alignment::InitialYawTranslation => 0,
            Alignment::FittedScale => 1,
            Alignment::FullRotation => 2,
            Alignment::TimeWarp => 3,
        });
        for x in [
            self.consistency_level,
            self.coverage_level,
            self.upper_nees_level,
            self.min_coverage,
            self.max_drift,
        ] {
            bytes.extend(x.to_le_bytes());
        }
        bytes.extend(self.seed.to_le_bytes());
        bytes.extend(self.packets.to_le_bytes());
        hash_blob(&bytes)
    }
}

/// Jacobian from the declared covariance chart to the five observable
/// coordinates. All position, contact, and bias columns are identically zero.
pub fn observable_nees(
    truth: Pose,
    estimate: Pose,
    view: CovarianceView<'_>,
) -> Result<f64, EstimateError> {
    if view.dimension < 9 || view.dimension > MAX_STATE || !truth.finite() || !estimate.finite() {
        return Err(EstimateError::InvalidInput);
    }
    let mut jac = [[0.; 9]; 5];
    let r = matrix(estimate.attitude.matrix());
    let rt = transpose(r);
    let t = tilt(truth, estimate);
    let mut velocity = sub(body_velocity(estimate), body_velocity(truth));
    jac[0][0] = 1.;
    jac[1][1] = 1.;
    match view.convention {
        ErrorConvention::Additive => {
            block(&mut jac, 2, 0, mul(rt, skew(estimate.velocity)), 1.);
            block(&mut jac, 2, 3, rt, 1.);
        }
        ErrorConvention::LeftInvariant | ErrorConvention::RightInvariant => {
            // For the common minimal-tilt representative, right-log
            // translation is J_l(t)^-1 R_hat (u_hat-u). Its first-order
            // covariance is then expressed in estimated body coordinates.
            let inverse =
                So3::dexp_inv(tangent(scale(t, -1.))).map_err(|_| EstimateError::Arithmetic)?;
            velocity = apply(rt, apply(matrix(inverse), apply(r, velocity)));
            if view.convention == ErrorConvention::LeftInvariant {
                jac[0][..3].copy_from_slice(&r[0]);
                jac[1][..3].copy_from_slice(&r[1]);
                block(&mut jac, 2, 0, skew(body_velocity(estimate)), 1.);
                block(&mut jac, 2, 3, ID, 1.);
            } else {
                block(&mut jac, 2, 3, rt, 1.);
            }
        }
    }
    let mut covariance = [[0.; 5]; 5];
    for (i, a) in jac.iter().enumerate() {
        let mut row = [0.; 9];
        for (k, &v) in a.iter().enumerate() {
            for (entry, c) in row.iter_mut().zip(view.matrix[k]) {
                *entry += v * c;
            }
        }
        for (j, b) in jac.iter().enumerate() {
            covariance[i][j] = row.iter().zip(b).map(|(x, y)| x * y).sum();
        }
    }
    quadratic(
        &covariance,
        [t[0], t[1], velocity[0], velocity[1], velocity[2]],
        5,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TruthSample {
    pub pose: Pose,
    pub planted_bias: Option<Bias>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Consistency {
    pub nis: Option<ChiSquare>,
    pub nees: ChiSquare,
    pub coverage: f64,
    pub relative_coverage: f64,
    pub drifting: bool,
    pub overconfident: bool,
}

/// The two ellipsoids exclude the gauge. Only one terminal NEES enters the
/// chi-square test. The full trajectory supplies empirical coverage.
pub fn consistency(
    manifest: ScoringManifest,
    drift_fraction: Option<f64>,
    nis: &[(f64, usize)],
    observable: &[f64],
    relative_position: &[f64],
) -> Result<Consistency, EstimateError> {
    if observable.len() != relative_position.len() + 1
        || relative_position.is_empty()
        || u64::try_from(relative_position.len()).ok() != Some(manifest.packets)
        || nis.len() > relative_position.len()
        || !(0.0..=1.0).contains(&manifest.min_coverage)
        || !manifest.max_drift.is_finite()
        || manifest.max_drift < 0.
        || drift_fraction.is_some_and(|x| x < 0. || !x.is_finite())
        || observable
            .iter()
            .chain(relative_position)
            .any(|&v| v < 0. || !v.is_finite())
        || nis
            .iter()
            .any(|&(s, k)| s < 0. || !s.is_finite() || k == 0 || k > MAX_OBS)
    {
        return Err(EstimateError::InvalidInput);
    }
    let nis = if nis.is_empty() {
        None
    } else {
        Some(ChiSquare::new(
            nis.iter().map(|x| x.0).sum(),
            nis.len(),
            nis.iter().map(|x| x.1).sum(),
            manifest.consistency_level,
        )?)
    };
    let nees = ChiSquare::new(
        observable[observable.len() - 1],
        1,
        5,
        manifest.consistency_level,
    )?;
    let fraction = |values: &[f64], limit: f64| {
        values.iter().filter(|&&x| x <= limit).count() as f64 / values.len() as f64
    };
    let coverage = fraction(observable, chi_square_quantile(5, manifest.coverage_level)?);
    let relative_coverage = fraction(
        relative_position,
        chi_square_quantile(3, manifest.coverage_level)?,
    );
    let end_threshold = chi_square_quantile(5, manifest.upper_nees_level)?;
    let drift = drift_fraction.unwrap_or(0.);
    let drifting = drift > manifest.max_drift;
    let overconfident = drift > 0.
        && (nees.mean > end_threshold
            || coverage < manifest.min_coverage
            || relative_coverage < manifest.min_coverage);
    Ok(Consistency {
        nis,
        nees,
        coverage,
        relative_coverage,
        drifting,
        overconfident,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Score {
    pub manifest: Blake3,
    pub convention: ErrorConvention,
    pub packets: usize,
    pub motion: MotionScore,
    pub consistency: Consistency,
    pub terminal_bias_error: Option<Bias>,
    pub slip_events: [usize; FEET],
}

pub fn score_stream(
    manifest: ScoringManifest,
    packets: &[(ImuPacket, ProprioPacket)],
    truth: &[TruthSample],
    estimator: &mut dyn Estimator,
) -> Result<Score, ScoringError> {
    if truth.len() != packets.len() + 1
        || packets.is_empty()
        || u64::try_from(packets.len()).ok() != Some(manifest.packets)
    {
        return Err(EstimateError::Window.into());
    }
    let poses: Vec<_> = truth.iter().map(|t| t.pose).collect();
    let mut estimates = vec![estimator.pose()];
    let gauge = gauge_align(poses[0], estimates[0], manifest.alignment)?;
    let align = yaw_rotation(gauge.yaw.value());
    let convention = estimator.error_convention();
    let initial = estimator.covariance();
    if initial.convention != convention || initial.relative_position.iter().any(Option::is_some) {
        return Err(EstimateError::Convention.into());
    }
    let mut observable = vec![observable_nees(poses[0], estimates[0], initial)?];
    let mut relative = Vec::with_capacity(packets.len());
    let mut nis = Vec::with_capacity(packets.len());
    let mut slip_events = [0; FEET];
    for (index, (imu, packet)) in packets.iter().enumerate() {
        if imu.tick != index as u64 + 1 || packet.tick != imu.tick {
            return Err(EstimateError::PacketOrder.into());
        }
        estimator.propagate(imu)?;
        let innovation = estimator.update(packet)?;
        if let Some(value) = innovation.accepted_nis()? {
            nis.push(value);
        }
        for (count, slipping) in slip_events.iter_mut().zip(innovation.slipping) {
            *count += usize::from(slipping)
        }
        let estimate = estimator.pose();
        let actual = poses[index + 1];
        estimates.push(estimate);
        let view = estimator.covariance();
        if view.convention != convention {
            return Err(EstimateError::Convention.into());
        }
        observable.push(observable_nees(actual, estimate, view)?);
        let pos = view.relative_position[gauge.axis].ok_or(EstimateError::Convention)?;
        let error = apply(
            transpose(align),
            sub(
                add(apply(align, estimate.position), gauge.translation),
                actual.position,
            ),
        );
        relative.push(quadratic(&pos, error, 3)?);
    }
    let motion = trajectory_score(&poses, &estimates, manifest.alignment)?;
    let consistency = consistency(
        manifest,
        motion.drift_fraction,
        &nis,
        &observable,
        &relative,
    )?;
    let terminal_bias_error = truth[packets.len()].planted_bias.map(|b| {
        let measured = estimator.bias();
        Bias {
            gyro: sub(measured.gyro, b.gyro),
            accel: sub(measured.accel, b.accel),
        }
    });
    if terminal_bias_error
        .is_some_and(|e| e.gyro.into_iter().chain(e.accel).any(|v| !v.is_finite()))
    {
        return Err(EstimateError::InvalidInput.into());
    }
    Ok(Score {
        manifest: manifest.digest(),
        convention,
        packets: packets.len(),
        motion,
        consistency,
        terminal_bias_error,
        slip_events,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PairedReport {
    pub candidate: Score,
    pub quaternion: Score,
}

pub fn paired_report(
    manifest: ScoringManifest,
    packets: &[(ImuPacket, ProprioPacket)],
    truth: &[TruthSample],
    candidate: &mut dyn Estimator,
    quaternion: &mut super::QuaternionEkf,
) -> Result<PairedReport, ScoringError> {
    let candidate = score_stream(manifest, packets, truth, candidate)?;
    let quaternion = score_stream(manifest, packets, truth, quaternion)?;
    Ok(PairedReport {
        candidate,
        quaternion,
    })
}

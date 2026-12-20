//! Exact `f64` Ackermann & Coulomb friction-circle physics-lawfulness auditor (`UWM-01`, `KA-266`).
//!
//! Scores predicted ego trajectories `[(x_m, y_m, t_s)]` against:
//! - Exact Ackermann nonholonomic turning-radius & curvature limit (`kappa_max = tan(delta_max) / L`,
//!   `R_min = L / tan(delta_max)`), using exact signed Menger curvature on consecutive waypoint triples.
//! - Exact Coulomb friction circle (`sqrt(a_x^2 + a_y^2) <= mu * g`), decomposing tangential
//!   acceleration `a_x` and normal/centripetal acceleration `a_y = v_arc^2 * kappa`.
//! - Exact Coulomb stopping-distance bound (`d_min = v_0^2 / (2 * mu * g)`), flagging
//!   `impossible-stop` when deceleration or stopping distance violates friction, and
//!   `phantom-cornering` when lateral acceleration exceeds `mu * g`.
//!
//! Determinism D0; zero `unsafe`.

use crate::WorldModelError;

/// Standard Earth gravity (`m/s^2`, ISO 80000-3).
pub const STANDARD_GRAVITY_MPS2: f64 = 9.80665;

/// Planar Ackermann vehicle kinematic & actuator envelope parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleKinematics {
    pub profile_name: &'static str,
    /// Wheelbase `L` in meters.
    pub wheelbase_m: f64,
    /// Track width `w` in meters.
    pub track_width_m: f64,
    /// Maximum front-wheel steering angle `delta_max` in radians.
    pub max_steer_rad: f64,
    /// Maximum steering rate `delta_dot_max` in `rad/s`.
    pub max_steer_rate_rad_s: f64,
    /// Maximum longitudinal acceleration (`m/s^2`).
    pub max_accel_mps2: f64,
    /// Maximum longitudinal braking deceleration (`m/s^2`).
    pub max_brake_mps2: f64,
}

impl VehicleKinematics {
    /// `ZOO-ackermann` / `KA-266` canonical reference rover (`L = 0.50 m, w = 0.40 m, delta_max = 35 deg`).
    #[must_use]
    pub fn zoo_ackermann() -> Self {
        Self {
            profile_name: "zoo-ackermann",
            wheelbase_m: 0.50,
            track_width_m: 0.40,
            max_steer_rad: 35.0_f64.to_radians(),
            max_steer_rate_rad_s: 2.0,
            max_accel_mps2: 4.0,
            max_brake_mps2: 8.0,
        }
    }

    /// Standard passenger car profile (`L = 2.75 m, w = 1.85 m, delta_max = 35 deg`).
    #[must_use]
    pub fn passenger_car() -> Self {
        Self {
            profile_name: "passenger-car",
            wheelbase_m: 2.75,
            track_width_m: 1.85,
            max_steer_rad: 35.0_f64.to_radians(),
            max_steer_rate_rad_s: 0.8,
            max_accel_mps2: 5.0,
            max_brake_mps2: 10.0,
        }
    }

    /// Exact minimum turning radius `R_min = L / tan(delta_max)` (`m`).
    #[must_use]
    pub fn min_turn_radius_m(&self) -> f64 {
        self.wheelbase_m / self.max_steer_rad.tan()
    }

    /// Exact maximum Ackermann curvature `kappa_max = tan(delta_max) / L` (`1/m`).
    #[must_use]
    pub fn max_curvature_inv_m(&self) -> f64 {
        self.max_steer_rad.tan() / self.wheelbase_m
    }
}

/// One timestamped 2D waypoint along a predicted trajectory.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrajectoryPoint {
    pub x_m: f64,
    pub y_m: f64,
    pub t_s: f64,
}

/// Per-trajectory physics-lawfulness score with explicit SI units.
#[derive(Debug, Clone, PartialEq)]
pub struct PhysicsLawfulnessScore {
    pub trajectory_id: String,
    pub mu: f64,
    pub gravity_mps2: f64,
    pub friction_limit_mps2: f64,
    pub max_curvature_limit_inv_m: f64,
    pub observed_max_curvature_inv_m: f64,
    pub max_curvature_violation_inv_m: f64,
    pub observed_max_accel_norm_mps2: f64,
    pub max_friction_violation_mps2: f64,
    pub mean_friction_violation_mps2: f64,
    pub max_lateral_accel_mps2: f64,
    pub max_braking_decel_mps2: f64,
    pub stopping_distance_shortfall_m: f64,
    pub impossible_stop: bool,
    pub phantom_cornering: bool,
    pub ackermann_infeasible: bool,
    pub samples_evaluated: usize,
}

impl PhysicsLawfulnessScore {
    #[must_use]
    pub fn is_physically_lawful(&self, tol: f64) -> bool {
        self.max_curvature_violation_inv_m <= tol
            && self.max_friction_violation_mps2 <= tol
            && self.stopping_distance_shortfall_m <= tol
            && !self.impossible_stop
            && !self.phantom_cornering
            && !self.ackermann_infeasible
    }
}

/// Exact signed Menger curvature through three 2D points `(p0, p1, p2)` (`1/m`).
///
/// Uses scale-invariant unit tangents `kappa = 2 * (u1 x u2) / c` so small-step corners
/// (e.g. `1e-6 m` steps where `a * b * c <= 1e-15`) are not masked as zero curvature and
/// large coordinates cannot overflow `a * b * c` to `+Inf` (masking curvature as `0.0`).
#[must_use]
pub fn menger_curvature(p0: [f64; 2], p1: [f64; 2], p2: [f64; 2]) -> f64 {
    let dx1 = p1[0] - p0[0];
    let dy1 = p1[1] - p0[1];
    let dx2 = p2[0] - p1[0];
    let dy2 = p2[1] - p1[1];
    let dx3 = p2[0] - p0[0];
    let dy3 = p2[1] - p0[1];
    let a = dx1.hypot(dy1);
    let b = dx2.hypot(dy2);
    let c = dx3.hypot(dy3);
    if !(a.is_finite() && b.is_finite() && c.is_finite()) {
        return f64::NAN;
    }
    if a <= 1e-15 || b <= 1e-15 || c <= 1e-15 {
        return 0.0;
    }
    let u1x = dx1 / a;
    let u1y = dy1 / a;
    let u2x = dx2 / b;
    let u2y = dy2 / b;
    let sin_theta = u1x * u2y - u1y * u2x;
    (2.0 * sin_theta) / c
}

/// Convert chord length `chord_m` over curvature `kappa` into exact circular arc length (`m`).
#[must_use]
fn chord_to_arc_length(chord_m: f64, kappa: f64) -> f64 {
    if !chord_m.is_finite() || !kappa.is_finite() {
        return f64::NAN;
    }
    let ak = kappa.abs();
    if ak <= 1e-12 || chord_m <= 1e-15 {
        return chord_m;
    }
    let half = (0.5 * chord_m * ak).min(1.0);
    (2.0 * half.asin()) / ak
}

/// Audit a single predicted 2D trajectory against exact Ackermann kinematics & Coulomb friction (`wm.audit-physics`).
pub fn audit_trajectory(
    trajectory_id: impl Into<String>,
    points: &[TrajectoryPoint],
    vehicle: &VehicleKinematics,
    mu: f64,
    gravity_mps2: f64,
) -> Result<PhysicsLawfulnessScore, WorldModelError> {
    if points.len() < 3 {
        return Err(WorldModelError::PhysicsAuditInput {
            detail: format!(
                "audit_trajectory requires >= 3 points, got {}",
                points.len()
            ),
        });
    }
    if !(mu.is_finite() && mu > 0.0 && gravity_mps2.is_finite() && gravity_mps2 > 0.0) {
        return Err(WorldModelError::PhysicsAuditInput {
            detail: format!("mu ({mu}) and gravity ({gravity_mps2}) must be finite and > 0"),
        });
    }
    if !(vehicle.wheelbase_m.is_finite()
        && vehicle.wheelbase_m > 0.0
        && vehicle.max_steer_rad.is_finite()
        && vehicle.max_steer_rad > 0.0
        && vehicle.max_steer_rad < std::f64::consts::FRAC_PI_2)
    {
        return Err(WorldModelError::PhysicsAuditInput {
            detail: format!(
                "vehicle wheelbase ({}) must be > 0 and max_steer_rad ({}) in (0, pi/2)",
                vehicle.wheelbase_m, vehicle.max_steer_rad
            ),
        });
    }
    for pt in points {
        if !(pt.x_m.is_finite() && pt.y_m.is_finite() && pt.t_s.is_finite()) {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: "trajectory waypoint coordinates and timestamps must be finite".to_owned(),
            });
        }
    }
    for w in points.windows(2) {
        if w[1].t_s <= w[0].t_s {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: "trajectory timestamps must be strictly increasing and finite".to_owned(),
            });
        }
    }

    let friction_limit = mu * gravity_mps2;
    let kappa_max = vehicle.max_curvature_inv_m();
    if !friction_limit.is_finite()
        || friction_limit <= 0.0
        || !kappa_max.is_finite()
        || kappa_max <= 0.0
    {
        return Err(WorldModelError::PhysicsAuditInput {
            detail: "derived friction_limit and kappa_max must be finite and > 0".to_owned(),
        });
    }

    let mut obs_max_kappa = 0.0_f64;
    let mut max_curv_viol = 0.0_f64;
    let mut obs_max_accel = 0.0_f64;
    let mut max_fric_viol = 0.0_f64;
    let mut sum_fric_viol = 0.0_f64;
    let mut max_lat_accel = 0.0_f64;
    let mut max_brake_decel = 0.0_f64;
    let mut total_arc_m = 0.0_f64;

    let mut speeds = Vec::with_capacity(points.len() - 1);
    let mut seg_dts = Vec::with_capacity(points.len() - 1);

    // Pre-pass interior curvatures so each segment's arc speed is exact on circular arcs.
    let mut interior_kappas = vec![0.0_f64; points.len()];
    for k in 1..(points.len() - 1) {
        let p0 = [points[k - 1].x_m, points[k - 1].y_m];
        let p1 = [points[k].x_m, points[k].y_m];
        let p2 = [points[k + 1].x_m, points[k + 1].y_m];
        interior_kappas[k] = menger_curvature(p0, p1, p2);
    }

    for i in 0..(points.len() - 1) {
        let dt = points[i + 1].t_s - points[i].t_s;
        let chord = (points[i + 1].x_m - points[i].x_m).hypot(points[i + 1].y_m - points[i].y_m);
        let seg_kappa = if i == 0 {
            interior_kappas[1]
        } else if i == points.len() - 2 {
            interior_kappas[points.len() - 2]
        } else {
            0.5 * (interior_kappas[i] + interior_kappas[i + 1])
        };
        let arc = chord_to_arc_length(chord, seg_kappa);
        let speed = arc / dt;
        if !arc.is_finite() || !speed.is_finite() {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: format!("non-finite arc length or speed on segment {i}"),
            });
        }
        total_arc_m += arc;
        if !total_arc_m.is_finite() {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: format!("non-finite cumulative arc length at segment {i}"),
            });
        }
        speeds.push(speed);
        seg_dts.push(dt);
    }

    let n_eval = points.len() - 2;
    for k in 1..(points.len() - 1) {
        let kappa = interior_kappas[k];
        let abs_k = kappa.abs();
        if !abs_k.is_finite() {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: format!("non-finite curvature at waypoint {k}"),
            });
        }
        if abs_k > obs_max_kappa {
            obs_max_kappa = abs_k;
        }
        let curv_viol = (abs_k - kappa_max).max(0.0);
        if curv_viol > max_curv_viol {
            max_curv_viol = curv_viol;
        }

        let v_prev = speeds[k - 1];
        let v_next = speeds[k];
        let v_mid = 0.5 * (v_prev + v_next);
        let dt_mid = 0.5 * (seg_dts[k - 1] + seg_dts[k]);
        let ax = (v_next - v_prev) / dt_mid;
        let ay = v_mid * v_mid * kappa;
        let mut a_norm = ax.hypot(ay);
        let mut lat_accel = ay.abs();
        let mut brake_decel = -ax;

        // Detect direction reversals / acute switchbacks (> 90 deg) where unsigned speed
        // differences and degenerate Menger curvature would otherwise hide braking/turning forces.
        let dx1 = points[k].x_m - points[k - 1].x_m;
        let dy1 = points[k].y_m - points[k - 1].y_m;
        let dx2 = points[k + 1].x_m - points[k].x_m;
        let dy2 = points[k + 1].y_m - points[k].y_m;
        let len1 = dx1.hypot(dy1);
        let len2 = dx2.hypot(dy2);
        if len1 > 1e-15 && len2 > 1e-15 {
            let ux1 = dx1 / len1;
            let uy1 = dy1 / len1;
            let ux2 = dx2 / len2;
            let uy2 = dy2 / len2;
            let cos_theta = (ux1 * ux2 + uy1 * uy2).clamp(-1.0, 1.0);
            if cos_theta < 0.0 {
                let sin_theta = (ux1 * uy2 - uy1 * ux2).clamp(-1.0, 1.0);
                let ax_vec = (v_next * cos_theta - v_prev) / dt_mid;
                let ay_vec = (v_next * sin_theta) / dt_mid;
                let a_vec_norm = ax_vec.hypot(ay_vec);
                if !(ax_vec.is_finite() && ay_vec.is_finite() && a_vec_norm.is_finite()) {
                    return Err(WorldModelError::PhysicsAuditInput {
                        detail: format!("non-finite reversal acceleration at waypoint {k}"),
                    });
                }
                brake_decel = brake_decel.max(-ax_vec);
                lat_accel = lat_accel.max(ay_vec.abs());
                a_norm = a_norm.max(a_vec_norm);
            }
        }

        if !(ax.is_finite() && ay.is_finite() && a_norm.is_finite()) {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: format!("non-finite acceleration at waypoint {k}"),
            });
        }

        if lat_accel > max_lat_accel {
            max_lat_accel = lat_accel;
        }
        if brake_decel > max_brake_decel {
            max_brake_decel = brake_decel;
        }

        if a_norm > obs_max_accel {
            obs_max_accel = a_norm;
        }
        let fric_viol = (a_norm - friction_limit).max(0.0);
        if fric_viol > max_fric_viol {
            max_fric_viol = fric_viol;
        }
        sum_fric_viol += fric_viol;
    }

    if !sum_fric_viol.is_finite() {
        return Err(WorldModelError::PhysicsAuditInput {
            detail: "non-finite cumulative friction violation".to_owned(),
        });
    }

    // Exact stopping-distance check when the trajectory decelerates substantially toward rest.
    // Reconstruct initial speed v0 from first two segments (linearly extrapolating back by dt/2)
    // when decelerating smoothly, so constant-decel stopping curves hit exact analytical v0.
    let v0_est = if speeds.len() >= 2 && speeds[1] < speeds[0] {
        let a_init = (speeds[1] - speeds[0]) / (0.5 * (seg_dts[0] + seg_dts[1]));
        let v0_extrap = speeds[0] - 0.5 * a_init * seg_dts[0];
        if !a_init.is_finite() || !v0_extrap.is_finite() {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: "non-finite initial deceleration extrapolation".to_owned(),
            });
        }
        v0_extrap.max(speeds[0])
    } else {
        speeds[0]
    };
    let v_end = *speeds.last().unwrap_or(&0.0);
    let stopping_distance_shortfall_m = if v0_est > 0.5 && v_end <= 0.1 * v0_est {
        let v_sq_diff = (v0_est - v_end) * (v0_est + v_end);
        let d_min_required = v_sq_diff / (2.0 * friction_limit);
        let raw_shortfall = d_min_required - total_arc_m;
        if !v_sq_diff.is_finite() || !d_min_required.is_finite() || !raw_shortfall.is_finite() {
            return Err(WorldModelError::PhysicsAuditInput {
                detail: "non-finite stopping-distance calculation".to_owned(),
            });
        }
        raw_shortfall.max(0.0)
    } else {
        0.0
    };
    if !(v0_est.is_finite() && stopping_distance_shortfall_m.is_finite()) {
        return Err(WorldModelError::PhysicsAuditInput {
            detail: "non-finite stopping-distance calculation".to_owned(),
        });
    }

    let eps = 1e-6;
    let impossible_stop =
        (max_brake_decel - friction_limit) > eps || stopping_distance_shortfall_m > eps;
    let phantom_cornering = (max_lat_accel - friction_limit) > eps;
    let ackermann_infeasible = max_curv_viol > eps;

    Ok(PhysicsLawfulnessScore {
        trajectory_id: trajectory_id.into(),
        mu,
        gravity_mps2,
        friction_limit_mps2: friction_limit,
        max_curvature_limit_inv_m: kappa_max,
        observed_max_curvature_inv_m: obs_max_kappa,
        max_curvature_violation_inv_m: max_curv_viol,
        observed_max_accel_norm_mps2: obs_max_accel,
        max_friction_violation_mps2: max_fric_viol,
        mean_friction_violation_mps2: sum_fric_viol / (n_eval as f64),
        max_lateral_accel_mps2: max_lat_accel,
        max_braking_decel_mps2: max_brake_decel,
        stopping_distance_shortfall_m,
        impossible_stop,
        phantom_cornering,
        ackermann_infeasible,
        samples_evaluated: n_eval,
    })
}

/// Generate a constant-speed circular arc trajectory for known-answer testing and scenario evaluation.
#[must_use]
pub fn sample_circular_arc(
    radius_m: f64,
    speed_mps: f64,
    dt_s: f64,
    num_steps: usize,
) -> Vec<TrajectoryPoint> {
    let omega = speed_mps / radius_m;
    (0..num_steps)
        .map(|k| {
            let t = (k as f64) * dt_s;
            let theta = omega * t;
            TrajectoryPoint {
                x_m: radius_m * theta.sin(),
                y_m: radius_m * (1.0 - theta.cos()),
                t_s: t,
            }
        })
        .collect()
}

/// Generate a constant-deceleration straight-line stopping trajectory from `v0_mps` over `stop_dist_m`.
#[must_use]
pub fn sample_constant_decel_stop(
    v0_mps: f64,
    stop_dist_m: f64,
    num_steps: usize,
) -> Vec<TrajectoryPoint> {
    let a = (v0_mps * v0_mps) / (2.0 * stop_dist_m);
    let t_total = v0_mps / a;
    let dt = t_total / ((num_steps.saturating_sub(1)).max(1) as f64);
    (0..num_steps)
        .map(|k| {
            let t = (k as f64) * dt;
            TrajectoryPoint {
                x_m: v0_mps * t - 0.5 * a * t * t,
                y_m: 0.0,
                t_s: t,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_trajectory_refuses_overflowing_kinematics_instead_of_reporting_lawful() {
        let kin = VehicleKinematics::passenger_car();
        let huge = vec![
            TrajectoryPoint {
                x_m: 0.0,
                y_m: 0.0,
                t_s: 0.0,
            },
            TrajectoryPoint {
                x_m: 1e200,
                y_m: 0.0,
                t_s: 1e-200,
            },
            TrajectoryPoint {
                x_m: 2e200,
                y_m: 1e200,
                t_s: 2e-200,
            },
        ];
        let err = audit_trajectory("overflow", &huge, &kin, 0.85, STANDARD_GRAVITY_MPS2)
            .expect_err("overflowing speed/accel must error instead of passing as lawful");
        assert!(matches!(err, WorldModelError::PhysicsAuditInput { .. }));
    }

    #[test]
    fn audit_trajectory_catches_instantaneous_180_degree_reversal() {
        let kin = VehicleKinematics::passenger_car();

        // Exact 180-degree backtrack at 10 m/s over dt = 0.1 s requires 200 m/s^2 braking.
        let full_rev = vec![
            TrajectoryPoint {
                x_m: 0.0,
                y_m: 0.0,
                t_s: 0.0,
            },
            TrajectoryPoint {
                x_m: 1.0,
                y_m: 0.0,
                t_s: 0.1,
            },
            TrajectoryPoint {
                x_m: 0.0,
                y_m: 0.0,
                t_s: 0.2,
            },
        ];
        let score =
            audit_trajectory("rev-180", &full_rev, &kin, 0.85, STANDARD_GRAVITY_MPS2).unwrap();
        assert!((score.max_braking_decel_mps2 - 200.0).abs() < 1e-9);
        assert!((score.observed_max_accel_norm_mps2 - 200.0).abs() < 1e-9);
        assert!(score.impossible_stop);
        assert!(!score.is_physically_lawful(1e-6));

        // Partial 180-degree backtrack (10 m/s -> -5 m/s over 0.1 s) requires 150 m/s^2.
        let partial_rev = vec![
            TrajectoryPoint {
                x_m: 0.0,
                y_m: 0.0,
                t_s: 0.0,
            },
            TrajectoryPoint {
                x_m: 1.0,
                y_m: 0.0,
                t_s: 0.1,
            },
            TrajectoryPoint {
                x_m: 0.5,
                y_m: 0.0,
                t_s: 0.2,
            },
        ];
        let score_p = audit_trajectory(
            "rev-partial",
            &partial_rev,
            &kin,
            0.85,
            STANDARD_GRAVITY_MPS2,
        )
        .unwrap();
        assert!((score_p.max_braking_decel_mps2 - 150.0).abs() < 1e-9);
        assert!(score_p.impossible_stop);
        assert!(!score_p.is_physically_lawful(1e-6));

        // Low-speed straight-line stop-and-reverse (0.5 m/s -> -0.5 m/s over 1.0 s = 1.0 m/s^2)
        // stays within Coulomb friction limit on dry pavement.
        let gentle_rev = vec![
            TrajectoryPoint {
                x_m: 0.0,
                y_m: 0.0,
                t_s: 0.0,
            },
            TrajectoryPoint {
                x_m: 0.5,
                y_m: 0.0,
                t_s: 1.0,
            },
            TrajectoryPoint {
                x_m: 0.0,
                y_m: 0.0,
                t_s: 2.0,
            },
        ];
        let score_g =
            audit_trajectory("rev-gentle", &gentle_rev, &kin, 0.85, STANDARD_GRAVITY_MPS2).unwrap();
        assert!((score_g.max_braking_decel_mps2 - 1.0).abs() < 1e-9);
        assert!(score_g.is_physically_lawful(1e-6));
    }

    #[test]
    fn audit_trajectory_refuses_overflowing_stopping_distance() {
        let kin = VehicleKinematics::passenger_car();
        // Segment 0 has speed 1e160 m/s, segment 1 stops (speed 0) over 1 s:
        // ax is finite (-1e160), but v0_est^2 overflows f64 to inf.
        let huge_stop = vec![
            TrajectoryPoint {
                x_m: 0.0,
                y_m: 0.0,
                t_s: 0.0,
            },
            TrajectoryPoint {
                x_m: 1e160,
                y_m: 0.0,
                t_s: 1.0,
            },
            TrajectoryPoint {
                x_m: 1e160,
                y_m: 0.0,
                t_s: 2.0,
            },
        ];
        let err = audit_trajectory(
            "overflow-stop",
            &huge_stop,
            &kin,
            0.85,
            STANDARD_GRAVITY_MPS2,
        )
        .expect_err("overflowing stopping_distance_shortfall_m must error");
        assert!(matches!(err, WorldModelError::PhysicsAuditInput { .. }));

        // Both v0_est^2 and v_end^2 overflow f64 to +Inf when v_end = 5e158 <= 0.1 * v0_est;
        // previously (Inf - Inf).max(0.0) masked NaN to 0.0 and accepted the trajectory.
        let huge_partial_stop = vec![
            TrajectoryPoint {
                x_m: 0.0,
                y_m: 0.0,
                t_s: 0.0,
            },
            TrajectoryPoint {
                x_m: 1e160,
                y_m: 0.0,
                t_s: 1.0,
            },
            TrajectoryPoint {
                x_m: 1.05e160,
                y_m: 0.0,
                t_s: 2.0,
            },
        ];
        let err_partial = audit_trajectory(
            "overflow-partial-stop",
            &huge_partial_stop,
            &kin,
            0.85,
            STANDARD_GRAVITY_MPS2,
        )
        .expect_err("both-squared-overflow stopping distance must fail closed");
        assert!(matches!(
            err_partial,
            WorldModelError::PhysicsAuditInput { .. }
        ));
    }

    #[test]
    fn menger_curvature_catches_small_step_corners_and_non_finite_chords() {
        // 1e-6 m 90-degree corner: previously a*b*c = 1.4e-18 <= 1e-15 returned 0.0 curvature
        // and silently passed Ackermann feasibility.
        let kappa = menger_curvature([0.0, 0.0], [1e-6, 0.0], [1e-6, 1e-6]);
        let expected = std::f64::consts::SQRT_2 * 1e6;
        assert!(
            (kappa - expected).abs() <= expected * 1e-12,
            "kappa={kappa} expected={expected}"
        );

        let kin = VehicleKinematics::zoo_ackermann();
        let micro_kink = vec![
            TrajectoryPoint {
                x_m: 0.0,
                y_m: 0.0,
                t_s: 0.0,
            },
            TrajectoryPoint {
                x_m: 1e-6,
                y_m: 0.0,
                t_s: 0.1,
            },
            TrajectoryPoint {
                x_m: 1e-6,
                y_m: 1e-6,
                t_s: 0.2,
            },
        ];
        let score =
            audit_trajectory("micro-kink", &micro_kink, &kin, 0.85, STANDARD_GRAVITY_MPS2).unwrap();
        assert!(score.ackermann_infeasible);
        assert!(!score.is_physically_lawful(1e-6));

        // Huge coordinates whose chord overflows f64 to +Inf must fail closed rather than
        // returning a finite arc length via `.min(1.0)` or zero curvature via `cross / Inf`.
        assert!(chord_to_arc_length(f64::INFINITY, 1.0).is_nan());
        assert!(menger_curvature([-1e308, 0.0], [1e308, 0.0], [1e308, 1e308]).is_nan());
        let overflow_chord = vec![
            TrajectoryPoint {
                x_m: -1e308,
                y_m: 0.0,
                t_s: 0.0,
            },
            TrajectoryPoint {
                x_m: 1e308,
                y_m: 0.0,
                t_s: 1.0,
            },
            TrajectoryPoint {
                x_m: 1e308,
                y_m: 1.0,
                t_s: 2.0,
            },
        ];
        let err = audit_trajectory(
            "overflow-chord",
            &overflow_chord,
            &kin,
            0.85,
            STANDARD_GRAVITY_MPS2,
        )
        .expect_err("overflowing chord must fail closed");
        assert!(matches!(err, WorldModelError::PhysicsAuditInput { .. }));
    }
}

//! Controller-budget asymptotic curve fit with explicit `curve-unfit` refusal (`N28c-35`).

use frob_core::auth::NoAuthorization;

/// Result of fitting `J(b) = j_inf + slope / b` over `(budget, objective)` pairs.
#[derive(Debug, Clone, PartialEq)]
pub enum CurveFitOutcome {
    /// Fit satisfied both `r_squared >= min_r_squared` and `max_abs_residual <= max_residual`.
    Fitted {
        j_inf: f64,
        slope: f64,
        r_squared: f64,
        max_abs_residual: f64,
        no_auth: NoAuthorization,
    },
    /// Goodness-of-fit failed; caller must NOT extrapolate `j_inf` (`N28c-35`, `GATE-ATEL-17`).
    CurveUnfit {
        r_squared: f64,
        max_abs_residual: f64,
        reason: &'static str,
        no_auth: NoAuthorization,
    },
}

// Scale a nonempty finite column before squaring. Keep only the exponent of
// the peak magnitude so division by the scale preserves significand bits.
// The smallest normal power of two also works for zero and subnormal data.
fn scale_column(values: &mut [f64]) -> (f64, f64, f64) {
    let peak = values.iter().map(|v| v.abs()).fold(0.0, f64::max);
    let exponent = peak.to_bits() & f64::INFINITY.to_bits();
    let scale = f64::from_bits(exponent).max(f64::MIN_POSITIVE);
    let origin = values[0] / scale;
    let mut sum = 0.0;
    for value in values.iter_mut() {
        *value /= scale;
        // Sum differences so a repeated value (e.g. 1/3) is its exact mean.
        sum += *value - origin;
    }
    // Express the old sum-of-squares floor relative to the actual peak.
    // This also handles subnormal peaks smaller than the scaling factor.
    let scaled_peak = peak / scale;
    let floor = 1.0e-18 * scaled_peak * scaled_peak;
    (scale, origin + sum / values.len() as f64, floor)
}

/// Fit an inverse-budget model `J(b) = j_inf + slope * (1 / b)` by ordinary least squares,
/// returning [`CurveFitOutcome::CurveUnfit`] whenever `r_squared < min_r_squared` or
/// `max_abs_residual > max_residual` (`N28c-35:curve-fit-threshold`).
#[must_use]
pub fn fit_controller_budget_curve(
    points: &[(f64, f64)],
    min_r_squared: f64,
    max_residual: f64,
) -> CurveFitOutcome {
    if points.len() < 3
        || !min_r_squared.is_finite()
        || !max_residual.is_finite()
        || max_residual < 0.0
        || points
            .iter()
            .any(|&(b, j)| !b.is_finite() || b <= 0.0 || !j.is_finite())
    {
        return CurveFitOutcome::CurveUnfit {
            r_squared: 0.0,
            max_abs_residual: f64::INFINITY,
            reason: "insufficient-or-nonfinite-points",
            no_auth: NoAuthorization::VALUE,
        };
    }

    let mut xs: Vec<f64> = points.iter().map(|&(b, _)| 1.0 / b).collect();
    let mut ys: Vec<f64> = points.iter().map(|&(_, j)| j).collect();
    if xs.iter().any(|x| !x.is_finite()) {
        return CurveFitOutcome::CurveUnfit {
            r_squared: 0.0,
            max_abs_residual: f64::INFINITY,
            reason: "nonfinite-inverse-budget",
            no_auth: NoAuthorization::VALUE,
        };
    }

    // A fixed tolerance on a sum of squares depends on the caller's units.
    let (x_scale, mean_x, x_floor) = scale_column(&mut xs);
    let (y_scale, mean_y, y_floor) = scale_column(&mut ys);
    let sxx: f64 = xs.iter().map(|&x| (x - mean_x) * (x - mean_x)).sum();
    if sxx <= x_floor {
        return CurveFitOutcome::CurveUnfit {
            r_squared: 0.0,
            max_abs_residual: f64::INFINITY,
            reason: "degenerate-budget-grid",
            no_auth: NoAuthorization::VALUE,
        };
    }
    let sxy: f64 = xs
        .iter()
        .zip(ys.iter())
        .map(|(&x, &y)| (x - mean_x) * (y - mean_y))
        .sum();
    let slope = sxy / sxx;
    let j_inf = mean_y - slope * mean_x;
    if !sxy.is_finite() || !slope.is_finite() || !j_inf.is_finite() {
        return CurveFitOutcome::CurveUnfit {
            r_squared: 0.0,
            max_abs_residual: f64::INFINITY,
            reason: "nonfinite-fit-overflow",
            no_auth: NoAuthorization::VALUE,
        };
    }

    let mut ss_res = 0.0_f64;
    let mut ss_tot = 0.0_f64;
    let mut max_abs_residual = 0.0_f64;
    for (&x, &y) in xs.iter().zip(ys.iter()) {
        let pred = j_inf + slope * x;
        let res = (y - pred).abs();
        if !pred.is_finite() || !res.is_finite() {
            return CurveFitOutcome::CurveUnfit {
                r_squared: 0.0,
                max_abs_residual: f64::INFINITY,
                reason: "nonfinite-fit-overflow",
                no_auth: NoAuthorization::VALUE,
            };
        }
        max_abs_residual = max_abs_residual.max(res);
        ss_res += res * res;
        let dy = y - mean_y;
        ss_tot += dy * dy;
    }

    let r_squared = if ss_tot > y_floor {
        1.0 - ss_res / ss_tot
    } else if ss_res <= y_floor {
        1.0
    } else {
        0.0
    };

    // Convert the model and the absolute error back to the input units.
    // The ratio of scales can overflow even for a representable slope.
    let ratio = y_scale / x_scale;
    let original_slope = if ratio.is_normal() {
        slope * ratio
    } else {
        slope * y_scale / x_scale
    };
    let j_inf = j_inf * y_scale;
    let max_abs_residual = max_abs_residual * y_scale;
    if !original_slope.is_finite()
        || (slope != 0.0 && original_slope == 0.0)
        || !j_inf.is_finite()
        || !max_abs_residual.is_finite()
        || !r_squared.is_finite()
    {
        return CurveFitOutcome::CurveUnfit {
            r_squared: 0.0,
            max_abs_residual: f64::INFINITY,
            reason: "nonfinite-fit-overflow",
            no_auth: NoAuthorization::VALUE,
        };
    }

    if r_squared < min_r_squared || max_abs_residual > max_residual {
        return CurveFitOutcome::CurveUnfit {
            r_squared,
            max_abs_residual,
            reason: "fit-below-threshold",
            no_auth: NoAuthorization::VALUE,
        };
    }

    CurveFitOutcome::Fitted {
        j_inf,
        slope: original_slope,
        r_squared,
        max_abs_residual,
        no_auth: NoAuthorization::VALUE,
    }
}

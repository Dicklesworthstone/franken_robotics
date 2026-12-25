//! Two wrong planar drives that `INT-FSIM-05` must catch (`BD-033`). Never linked into a product.

use fs_math::det;

use super::planar_chord::{Run, twist_of_wheels};

/// The logic reported in `fs-mbd` at commit 483d09c682f2: a threshold on the yaw rate decides
/// between a straight step and a difference of sines. When ω·Δt is too small to change the heading,
/// both differences are zero and the base does not move.
#[must_use]
pub fn threshold_branch_drive(run: &Run) -> [f64; 2] {
    let (speed, yaw_rate) = twist_of_wheels(run.left, run.right, run.track);
    let (v, omega, dt) = (speed.value(), yaw_rate.value(), run.dt.value());
    let (mut x, mut y, mut heading) = (0.0, 0.0, run.heading.value());
    for _ in 0..run.steps {
        if omega.abs() <= 1.0e-12 {
            x += v * dt * det::cos(heading);
            y += v * dt * det::sin(heading);
        } else {
            let next = heading + omega * dt;
            x += v / omega * (det::sin(next) - det::sin(heading));
            y -= v / omega * (det::cos(next) - det::cos(heading));
            heading = next;
        }
    }
    [x, y]
}

/// The chord formula with sinc replaced by 1: the length of the arc along the mean heading.
#[must_use]
pub fn no_sinc_drive(run: &Run) -> [f64; 2] {
    let (speed, yaw_rate) = twist_of_wheels(run.left, run.right, run.track);
    let duration = run.dt.value() * f64::from(run.steps);
    let middle = run.heading.value() + 0.5 * yaw_rate.value() * duration;
    let length = speed.value() * duration;
    [length * det::cos(middle), length * det::sin(middle)]
}

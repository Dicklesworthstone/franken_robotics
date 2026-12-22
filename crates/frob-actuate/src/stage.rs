//! Held current command and linear shaft dynamics in deviation coordinates (§24.10).

use frob_core::qty::{
    AngularDamping, AngularVelocity, Current, Inductance, MomentOfInertia, Resistance, Time,
    TorqueConstant,
};

/// Parameters of the closed inner loop. The effective gain includes any
/// resistance feedforward applied to the target instead of measured current.
#[derive(Clone, Copy, Debug)]
pub struct CurrentLoop {
    pub gain: Resistance,
    pub inductance: Inductance,
    pub inertia: MomentOfInertia,
    pub damping: AngularDamping,
    pub torque_constant: TorqueConstant,
}

/// Advance one substep with a fixed current target. The outer loop samples
/// speed once per hold, so its caller supplies the same target on every substep.
/// Invalid or non-finite coefficients and non-finite results return `None`.
#[must_use]
pub fn integrate(
    model: &CurrentLoop,
    omega: AngularVelocity,
    current: Current,
    target: Current,
    step: Time,
) -> Option<(AngularVelocity, Current)> {
    let h = step.value();
    let j = model.inertia.value();
    let l = model.inductance.value();
    let gain = model.gain.value();
    let damping = model.damping.value();
    if [h, j, l, gain].iter().any(|x| !x.is_finite() || *x <= 0.0)
        || !damping.is_finite()
        || damping < 0.0
    {
        return None;
    }
    let a = gain / l;
    let c = damping / j;
    let k = model.torque_constant.value() / j;
    let (w, i, u) = (omega.value(), current.value(), target.value());

    let (w_next, i_next) = if frob_core::planted!(crate::planted::CATALOG, "cx-262") {
        // NC-0412: Euler with the newly computed current driving the shaft.
        let next = i + h * a * (u - i);
        (w + h * (k * next - c * w), next)
    } else {
        // Integrate i(t) = u + (i-u) exp(-at) against the shaft response.
        // Factoring out the slower decay avoids overflow and cancellation
        // when the two poles coincide. Zero damping is the same limit.
        let integral = |rate: f64| {
            if rate == 0.0 {
                h
            } else {
                -(-rate * h).exp_m1() / rate
            }
        };
        let transient = (-a.min(c) * h).exp() * integral((a - c).abs());
        let drive = u * integral(c) + (i - u) * transient;
        (
            w * (-c * h).exp() + k * drive,
            i + (u - i) * -(-a * h).exp_m1(),
        )
    };
    (w_next.is_finite() && i_next.is_finite())
        .then(|| (AngularVelocity::new(w_next), Current::new(i_next)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_current_covers_coincident_poles_and_undamped_shaft() {
        let mut model = CurrentLoop {
            gain: Resistance::new(1.0),
            inductance: Inductance::new(1.0),
            inertia: MomentOfInertia::new(1.0),
            damping: AngularDamping::new(1.0),
            torque_constant: TorqueConstant::new(1.0),
        };
        let advance = |model: &CurrentLoop, h| {
            integrate(
                model,
                AngularVelocity::new(0.0),
                Current::new(1.0),
                Current::new(0.0),
                Time::new(h),
            )
        };
        let h = 0.125_f64;
        let decay = (-h).exp();
        let (w, i) = advance(&model, h).expect("equal current and shaft decay rates");
        assert!((i.value() - decay).abs() < 1e-14);
        assert!((w.value() - h * decay).abs() < 1e-14);
        model.damping = AngularDamping::new(0.0);
        let (w, _) = advance(&model, h).expect("undamped shaft");
        assert!((w.value() - (1.0 - decay)).abs() < 1e-14);
        assert!(advance(&model, 0.0).is_none());
        model.inductance = Inductance::new(0.0);
        assert!(advance(&model, h).is_none());
    }
}

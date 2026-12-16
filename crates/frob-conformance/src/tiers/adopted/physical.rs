//! Host-only physical checks for the corrected §38.17 rows. These are
//! closed-form calculations. A simulated referee result needs its own entry.

use super::{Ctx, Measured, Outcome};
use crate::compendium::d4::{
    ThermalNodeParams, ThermalRegime, copper_loss, thermal_node_closed_form,
    thermal_runaway_analysis,
};
use crate::compendium::rat::{Rat, r, ri};
use frob_core::evidence::DetClass;

const CARD: ThermalNodeParams = ThermalNodeParams {
    c_th: 140.0,
    g_th: 1.0 / 2.2,
    r_0: 0.54,
    alpha: 0.00393,
    t_0: 20.0,
    t_amb: 25.0,
};
const CURRENT: f64 = 25.4;
const LIMIT: f64 = 120.0;

// Invert the affine temperature solution about ambient. ln_1p also
// handles the stable, nearly critical 22:1 card without cancellation.
fn crossing(card: &ThermalNodeParams, current: f64) -> f64 {
    let rate = (current * current * card.r_0 * card.alpha - card.g_th) / card.c_th;
    let linear = (LIMIT - card.t_amb) * card.c_th / copper_loss(card, current, card.t_amb);
    if rate == 0.0 {
        linear
    } else {
        (linear * rate).ln_1p() / rate
    }
}

fn observed(name: &str, value: String, unit: &str, threshold: &str) -> Outcome {
    Outcome::Pass {
        measured: Some(Measured::exact(name, value, unit, threshold)),
        determinism: Some(DetClass::D0Exact),
        synthetic: true,
    }
}

// The numerical solver proposes a decimal. A host result may only report
// it if the exact value is strictly between the two rounding boundaries.
fn rounding_cell(value: f64, digits: usize) -> Option<(Rat, Rat)> {
    let n = format!("{value:.digits$}")
        .replace('.', "")
        .parse::<i64>()
        .ok()?;
    let twice = n.checked_mul(2)?;
    let den = 2 * 10_i64.pow(u32::try_from(digits).ok()?);
    Some((r(twice.checked_sub(1)?, den), r(twice.checked_add(1)?, den)))
}

struct Heating {
    p20: Rat,
    slope: Rat,
    ambient: Rat,
    rate: Rat,
}

impl Heating {
    fn geared(ratio: i64) -> Self {
        let p20 = (r(254, 10) * r(12, ratio)).powu(2) * r(54, 100);
        let slope = &p20 * &r(393, 100_000);
        let ambient = &p20 + &(&slope * &ri(5));
        let rate = (&slope - &r(5, 11)) / ri(140);
        Self {
            p20,
            slope,
            ambient,
            rate,
        }
    }

    // T = 25 + (P_amb t / C) sum z^k/(k+1)!, z = λt. For |z| ≤ 1/4,
    // the tail from k=8 is ≤ 2/(4^8·9!) < 10^-10. All bounds are rational.
    fn temperature(&self, t: &Rat) -> Option<(Rat, Rat)> {
        let z = &self.rate * t;
        if t.is_neg() || z.abs() > r(1, 4) {
            return None;
        }
        let mut sum = ri(1);
        for k in (2..=8).rev() {
            sum = ri(1) + (&z * &sum) / ri(k);
        }
        let scale = (&self.ambient * t) / ri(140);
        let center = ri(25) + &scale * &sum;
        let radius = scale / ri(10_000_000_000);
        Some((&center - &radius, center + radius))
    }

    // T'(t) = P_amb exp(λt)/C > 0, so a straddle proves a unique crossing.
    fn crosses_in(&self, value: f64, digits: usize) -> bool {
        rounding_cell(value, digits).is_some_and(|(lo, hi)| {
            self.temperature(&lo)
                .is_some_and(|(_, upper)| upper < ri(120))
                && self
                    .temperature(&hi)
                    .is_some_and(|(lower, _)| lower > ri(120))
        })
    }
}

pub fn thermal(_: &mut Ctx) -> Outcome {
    let i16 = CURRENT * 12.0 / 16.0;
    let i22 = CURRENT * 12.0 / 22.0;
    let [base, mid, high] = [CURRENT, i16, i22].map(|i| thermal_runaway_analysis(&CARD, i));
    let (
        ThermalRegime::Runaway { growth_rate: a },
        ThermalRegime::Runaway { growth_rate: b },
        ThermalRegime::Stable { t_eq, .. },
    ) = (base.regime, mid.regime, high.regime)
    else {
        return Outcome::fail("expected runaway at 12 and 16, stable at 22");
    };
    let after = thermal_node_closed_form(&CARD, i22, CARD.t_amb, 45.0);
    let t12 = crossing(&CARD, CURRENT);
    let t22 = crossing(&CARD, i22);
    let rise = t_eq - CARD.t_amb;
    let ambient = copper_loss(&CARD, CURRENT, CARD.t_amb);
    let p20 = copper_loss(&CARD, CURRENT, CARD.t_0);
    let p120 = copper_loss(&CARD, CURRENT, LIMIT);
    let loss_drop = 100.0 * (1.0 - copper_loss(&CARD, i16, CARD.t_0) / p20);
    let [low, middle, top] = [12, 16, 22].map(Heating::geared);
    let equilibrium_rise = &top.ambient / &(r(5, 11) - top.slope.clone());
    // Check the raw rise before rounding it to whole kelvins.
    if (rise - equilibrium_rise.to_f64()).abs() > 0.1 {
        return Outcome::fail(format!("equilibrium rise {rise} vs {equilibrium_rise}"));
    }
    for (value, digits, exact) in [
        (p20, 1, low.p20.clone()),
        (p120, 1, &low.p20 + &(&low.slope * &ri(100))),
        (base.s, 3, low.slope.clone()),
        (ambient, 1, low.ambient.clone()),
        (CARD.g_th, 4, r(5, 11)),
        (a, 6, low.rate.clone()),
        (loss_drop, 2, ri(100) * (ri(1) - &middle.p20 / &low.p20)),
        (mid.s, 3, middle.slope),
        (b, 6, middle.rate),
        (high.s, 3, top.slope.clone()),
        (after.a, 6, top.rate.clone()),
        (rise, 0, equilibrium_rise),
    ] {
        if !rounding_cell(value, digits).is_some_and(|(lo, hi)| lo < exact && exact < hi) {
            return Outcome::fail(format!(
                "rounding {value} to {digits} digits disagrees with {exact}"
            ));
        }
    }
    if !low.crosses_in(t12, 2) || !top.crosses_in(t22, 1) {
        return Outcome::fail(format!("unverified crossing times {t12} and {t22}"));
    }
    if !rounding_cell(after.t_w, 1)
        .zip(top.temperature(&ri(45)))
        .is_some_and(|((lo, hi), (min, max))| lo < min && max < hi)
    {
        return Outcome::fail(format!("unverified T(45 s) = {}", after.t_w));
    }
    for (i, t) in [(CURRENT, t12), (i22, t22)] {
        let at = thermal_node_closed_form(&CARD, i, CARD.t_amb, t);
        if !at.t_w.is_finite()
            || (at.t_w - LIMIT).abs() > 0.1
            || !at.dt_dt.is_finite()
            || at.dt_dt <= 0.0
        {
            return Outcome::fail(format!("invalid crossing at {t} s: {at:?}"));
        }
    }
    let mut equilibrium = format!("{rise:.0}");
    if equilibrium.len() > 3 {
        equilibrium.insert(equilibrium.len() - 3, ',');
    }
    let value = format!(
        "Loss {p20:.1} W at 20 °C, {p120:.1} W at 120 °C; s = {:.3} W/K, P_amb = {ambient:.1} W, G = {:.4} W/K, λ = {a:.6} s⁻¹, t_lim = {t12:.2} s; ratio 12→16 cuts loss {loss_drop:.2}%, s = {:.3} W/K, λ = {b:.6} s⁻¹; ratio 22 gives s = {:.3} W/K, λ = {:.6} s⁻¹, θ_eq = {equilibrium} K, T(45 s) = {:.1} °C, t_lim = {t22:.1} s",
        base.s, CARD.g_th, mid.s, high.s, after.a, after.t_w
    ).replace('-', "−");
    observed(
        "thermal-runaway-card2",
        value,
        "W,K,s",
        "0.1 W, K and s, rates as printed",
    )
}

pub(super) fn thermal_shortcuts() -> Option<String> {
    let right = crossing(&CARD, CURRENT);
    let wrong_reference = crossing(
        &ThermalNodeParams {
            t_0: CARD.t_amb,
            ..CARD
        },
        CURRENT,
    );
    let frozen = crossing(
        &ThermalNodeParams {
            r_0: CARD.r_0 * (1.0 + CARD.alpha * (CARD.t_amb - CARD.t_0)),
            alpha: 0.0,
            ..CARD
        },
        CURRENT,
    );
    let card = Heating::geared(12);
    let shifted = Heating {
        ambient: card.p20.clone(),
        ..Heating::geared(12)
    };
    let constant = Heating {
        rate: -r(5, 11) / ri(140),
        slope: ri(0),
        ..Heating::geared(12)
    };
    (card.crosses_in(right, 2)
        && shifted.crosses_in(wrong_reference, 2)
        && constant.crosses_in(frozen, 2)
        && [wrong_reference, frozen]
            .iter()
            .all(|&t| t.is_finite() && (t - right).abs() > 0.1))
    .then(|| {
        format!("reference at 25 °C {wrong_reference:.2} s, frozen {frozen:.2} s vs {right:.2} s")
    })
}

#[derive(Clone, Copy)]
struct Lip {
    radius_mm: i64,
    a_squared: i64,
    b: i64,
}
impl Lip {
    fn new(radius_mm: i64) -> Self {
        let h = 12;
        Self {
            radius_mm,
            a_squared: h * (2 * radius_mm - h),
            b: radius_mm - h,
        }
    }
    fn within_torque(self, cap_mnm: i64, direction: i64) -> bool {
        // W·a in N·mm = mN·m. A mirrored drive reverses the moment.
        (direction * 25).pow(2) * self.a_squared <= cap_mnm.pow(2)
    }
    fn admits(self, mu_percent: i64, cap_mnm: i64, direction: i64) -> bool {
        self.b > 0
            && mu_percent >= 0
            && cap_mnm >= 0
            && direction.abs() == 1
            && self.within_torque(cap_mnm, direction)
            && 10_000 * self.a_squared <= (mu_percent * self.b).pow(2)
    }
    fn describe(self) -> String {
        // Round sqrt(n)/d once by comparing to the exact half step.
        let nearest = |n: i64, d: i64| {
            let k = n.isqrt() / d;
            k + i64::from(4 * n >= ((2 * k + 1) * d).pow(2))
        };
        let a = nearest(self.a_squared * 10_000, 1);
        let arm = if a % 100 == 0 {
            (a / 100).to_string()
        } else {
            format!("{}.{:02}", a / 100, a % 100)
        };
        let m = nearest(625 * self.a_squared, 1);
        let mu = nearest(100_000_000 * self.a_squared, self.b);
        format!(
            "r = {} mm: a = {arm} mm, b = {} mm, M = {}.{:03} N·m, μ ≥ {}.{:04}",
            self.radius_mm,
            self.b,
            m / 1000,
            m % 1000,
            mu / 10_000,
            mu % 10_000
        )
    }
}

pub fn wheel(_: &mut Ctx) -> Outcome {
    let wheels = [Lip::new(60), Lip::new(75)];
    let mut winners = Vec::new();
    for (mu, cap) in [(70, 1200), (80, 950)] {
        let admitted = wheels.map(|w| w.admits(mu, cap, 1));
        if admitted != wheels.map(|w| w.admits(mu, cap, -1)) {
            return Outcome::fail(format!("mirror changed wheel admission at {mu}, {cap}"));
        }
        let i = match admitted {
            [true, false] => 0,
            [false, true] => 1,
            _ => {
                return Outcome::fail(format!(
                    "expected one wheel at {mu}, {cap}, got {admitted:?}"
                ));
            }
        };
        winners.push(wheels[i].radius_mm);
    }
    observed(
        "wheel-sharp-lip",
        format!(
            "{}; {}; with μ = 0.70 and 1.2 N·m cap only {} mm admitted; with μ = 0.80 and 0.95 N·m cap only {} mm admitted",
            wheels[0].describe(),
            wheels[1].describe(),
            winners[0],
            winners[1]
        ),
        "mm,N·m",
        "printed digits and exact mirrored admissions",
    )
}

pub(super) fn torque_shortcut() -> Option<String> {
    let wheels = [Lip::new(60), Lip::new(75)];
    let torque = wheels.map(|w| w.within_torque(1200, 1));
    let coupled = wheels.map(|w| w.admits(70, 1200, 1));
    (torque == [true, true] && coupled == [false, true])
        .then(|| format!("60/75 mm: torque only {torque:?} vs coupled {coupled:?}"))
}

#[cfg(test)]
mod tests {
    use super::{Heating, Lip, ri};

    #[test]
    fn wheel_admits_equality_in_both_directions() {
        let wheel = Lip::new(60);
        for direction in [-1, 1] {
            assert!(wheel.admits(75, 900, direction));
            assert!(!wheel.admits(74, 900, direction));
            assert!(!wheel.admits(75, 899, direction));
        }
    }

    #[test]
    fn crossing_requires_the_unique_decimal_and_valid_exp_domain() {
        let low = Heating::geared(12);
        assert!(low.crosses_in(33.49, 2));
        for t in [33.48, 33.50, f64::NAN, f64::INFINITY] {
            assert!(!low.crosses_in(t, 2));
        }
        assert!(low.temperature(&ri(45)).is_none());
        let high = Heating::geared(22);
        assert!(high.crosses_in(128.6, 1));
        assert!(!high.crosses_in(128.5, 1));
    }
}

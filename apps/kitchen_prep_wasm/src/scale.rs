//! A digital portion scale (`NSF-PORTION-SCALE-DIGI`): the platform on its load cell, the reading's
//! filter, its division and its motion detection.
//!
//! The platform and what sits on it are one mass on the load cell's spring, with the cell's structural
//! damping; something set down from a height lands with its momentum (an inelastic catch). The
//! electronics low-pass the cell's force and show it in whole divisions; the reading is stable once it
//! has stayed within one division for half a second.
//!
//! **Estimates, named.** Capacity 12 kg (about 25 lb) in 2 g divisions (6000 d, inside NIST Handbook
//! 44's class III limit); platform and pan 0.9 kg; cell deflection at capacity 0.3 mm; damping ratio
//! 0.05 with the platform alone; filter time constant 0.25 s; electronics 0.6 W (the fixture's 20 W is
//! its adapter's rating).

use core::f64::consts::PI;

const G: f64 = 9.806_65;
pub const CAPACITY_KG: f64 = 12.0;
pub const DIVISION_KG: f64 = 0.002;
const PLATFORM_KG: f64 = 0.9;
const STIFFNESS_N_M: f64 = CAPACITY_KG * G / 3.0e-4;
const DAMPING_RATIO: f64 = 0.05;
const FILTER_S: f64 = 0.25;
const STABLE_S: f64 = 0.5;
const ELECTRONICS_W: f64 = 0.6;

/// One scale.
pub struct Scale {
    load_kg: f64,
    /// Deflection below the empty platform's rest [m] and its rate.
    x_m: f64,
    v_m_s: f64,
    filtered_kg: f64,
    tare_kg: f64,
    shown_kg: f64,
    /// The reading the motion window started from.
    window_kg: f64,
    stable_for_s: f64,
}

/// The scale's state after a step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScaleStep {
    /// What the display shows, tared, in whole divisions [kg].
    pub shown_kg: f64,
    /// The mass on the platform [kg].
    pub true_kg: f64,
    /// The filtered cell reading, tared [kg].
    pub filtered_kg: f64,
    pub stable: bool,
    pub overload: bool,
    pub deflection_mm: f64,
    pub electric_w: f64,
}

impl Default for Scale {
    fn default() -> Self {
        Self::new()
    }
}

impl Scale {
    /// An empty scale at rest.
    #[must_use]
    pub fn new() -> Self {
        Self {
            load_kg: 0.0,
            x_m: 0.0,
            v_m_s: 0.0,
            filtered_kg: 0.0,
            tare_kg: 0.0,
            shown_kg: 0.0,
            window_kg: 0.0,
            stable_for_s: 0.0,
        }
    }

    /// Set `mass_kg` down on the platform from `drop_m` above it.
    ///
    /// # Errors
    /// A negative or non-finite mass or height.
    pub fn place(&mut self, mass_kg: f64, drop_m: f64) -> Result<(), String> {
        if !(mass_kg.is_finite() && mass_kg > 0.0 && drop_m.is_finite() && drop_m >= 0.0) {
            return Err(format!("{mass_kg} kg from {drop_m} m is not a placement"));
        }
        let m0 = PLATFORM_KG + self.load_kg;
        let landing = (2.0 * G * drop_m).sqrt();
        // The catch conserves momentum: platform and item move on together.
        self.v_m_s = (m0 * self.v_m_s + mass_kg * landing) / (m0 + mass_kg);
        self.load_kg += mass_kg;
        Ok(())
    }

    /// Lift `mass_kg` off the platform.
    ///
    /// # Errors
    /// More than is on it.
    pub fn remove(&mut self, mass_kg: f64) -> Result<(), String> {
        if !(mass_kg.is_finite() && mass_kg > 0.0 && mass_kg <= self.load_kg + 1e-12) {
            return Err(format!("{mass_kg} kg is not on the platform"));
        }
        self.load_kg = (self.load_kg - mass_kg).max(0.0);
        Ok(())
    }

    /// Zero the display on what is on the platform now.
    pub fn tare(&mut self) {
        self.tare_kg += self.filtered_kg;
        self.filtered_kg = 0.0;
        self.shown_kg = 0.0;
        self.window_kg = 0.0;
        self.stable_for_s = 0.0;
    }

    /// Advance `dt_s`.
    ///
    /// # Errors
    /// A bad step.
    pub fn step(&mut self, dt_s: f64) -> Result<ScaleStep, String> {
        if !(dt_s.is_finite() && dt_s > 0.0 && dt_s <= 5.0) {
            return Err(format!("scale step must lie in (0, 5] s, got {dt_s}"));
        }
        let m = PLATFORM_KG + self.load_kg;
        let omega_n = (STIFFNESS_N_M / m).sqrt();
        let c = 2.0 * DAMPING_RATIO * (STIFFNESS_N_M * PLATFORM_KG).sqrt();
        // Semi-implicit Euler, 40 steps per natural period.
        let n = (dt_s * omega_n / (2.0 * PI) * 40.0).ceil().max(1.0);
        let h = dt_s / n;
        let alpha = 1.0 - (-h / FILTER_S).exp();
        for _ in 0..n as usize {
            // Deflection is measured from the empty platform's rest, so gravity on the load alone drives it.
            let a = (self.load_kg * G - STIFFNESS_N_M * self.x_m - c * self.v_m_s) / m;
            self.v_m_s += a * h;
            self.x_m += self.v_m_s * h;
            let cell_kg = STIFFNESS_N_M * self.x_m / G;
            self.filtered_kg += alpha * (cell_kg - self.tare_kg - self.filtered_kg);
        }
        let shown = (self.filtered_kg / DIVISION_KG).round() * DIVISION_KG;
        // Motion detection: stable once the reading stays within one division of where its window began.
        if (shown - self.window_kg).abs() <= DIVISION_KG + 1e-12 {
            self.stable_for_s += dt_s;
        } else {
            self.window_kg = shown;
            self.stable_for_s = 0.0;
        }
        self.shown_kg = shown;
        let overload = self.load_kg > CAPACITY_KG + 9.0 * DIVISION_KG;
        Ok(ScaleStep {
            shown_kg: if overload { f64::NAN } else { shown },
            true_kg: self.load_kg,
            filtered_kg: self.filtered_kg,
            stable: self.stable_for_s >= STABLE_S && !overload,
            overload,
            deflection_mm: self.x_m * 1e3,
            electric_w: ELECTRONICS_W,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2.4 kg of hotel pan set down from 5 cm: the platform rings, the reading settles to the true
    /// mass in whole divisions within about two seconds, and tare zeroes it.
    #[test]
    fn a_dropped_pan_settles_to_its_mass() {
        let mut s = Scale::new();
        s.place(2.4, 0.05).expect("place");
        let mut first_stable = None;
        let mut last = s.step(0.01).expect("step");
        for i in 1..400 {
            last = s.step(0.01).expect("step");
            if last.stable && first_stable.is_none() {
                first_stable = Some(i as f64 * 0.01);
            }
        }
        assert!((last.shown_kg - 2.4).abs() <= DIVISION_KG / 2.0 + 1e-12, "{} kg", last.shown_kg);
        let t = first_stable.expect("stable");
        // A 0.25 s filter brings 2.4 kg within a division in about 1.7 s; the window adds half a second.
        assert!(t > 1.0 && t < 3.0, "stable after {t} s");
        assert!((last.deflection_mm - 2.4 * G / STIFFNESS_N_M * 1e3).abs() < 1e-3);
        s.tare();
        for _ in 0..100 {
            last = s.step(0.01).expect("step");
        }
        assert!(last.shown_kg.abs() <= DIVISION_KG / 2.0 + 1e-12, "{} kg after tare", last.shown_kg);
        s.place(0.25, 0.0).expect("portion");
        for _ in 0..200 {
            last = s.step(0.01).expect("step");
        }
        assert!((last.shown_kg - 0.25).abs() <= DIVISION_KG / 2.0 + 1e-12, "{} kg portion", last.shown_kg);
    }

    #[test]
    fn overload_blanks_the_display() {
        let mut s = Scale::new();
        s.place(13.0, 0.0).expect("place");
        let last = s.step(0.5).expect("step");
        assert!(last.overload && last.shown_kg.is_nan());
        assert!(s.remove(14.0).is_err());
    }
}

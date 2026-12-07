//! An S-blade bowl food processor (`NSF-PROCESSOR-SBLADE`, 1100 W): its motor driving the blade
//! directly, and the batch cut by FrankenSim's population-balance comminution (`fs-solid` cutting:
//! `ComminutionBatchComponent`, Austin selection and breakage on binned sizes with exact mass closure,
//! fracture work `G_c dA` and viscous/impeller shear heating of the batch), fed each step with the shaft
//! speed and power the motor actually delivers.
//!
//! **Estimates, named.**
//! - Motor: 1 hp class, 770 W output at 1725 rpm, its 70 % efficiency giving the fixture's 1100 W input;
//!   power factor 0.70 (a capacitor-start motor's; 0.80 has no equivalent circuit with that efficiency
//!   and breakdown torque); breakdown 2.3 x rated; friction and windage 2 %; rotor 4.0e-3 kg m^2; 11 kg.
//!   Fed from a 120 V single-phase line; see `motor` for the balanced representation.
//! - Blade and hub 3.0e-4 kg m^2; seal and bearing drag 0.15 N m.
//! - Size bins, Austin selection (0.35 1/s at 16 mm, exponent 1.2), breakage (phi 0.55, gamma 0.85,
//!   beta 2.6) and the 78 % share of shaft power dissipated in the bowl are FrankenSim's own S-blade test
//!   parameters (`fs-solid/tests/cutting_and_comminution.rs`), borrowed for every food.
//! - The bowl's drag on the blade grows with the batch's mass and the square of blade speed, mildly with
//!   piece size (d32 to the 0.25): `T = k m w^2 (d32 / 16 mm)^0.25`. `k` is fitted so a 1.5 kg batch of
//!   25 mm carrot pieces, FrankenSim's test batch, draws the motor's rated output at rated speed.

use core::f64::consts::PI;

use crate::cutting::{ComminutionBatchComponent, ComminutionBatchConfig, ComminutionBatchState, FoodCuttingParams};
use crate::foods::{self, Food};
use crate::motor::{Motor, Nameplate, Supply};

const BLADE_INERTIA_KG_M2: f64 = 3.0e-4;
const SEAL_DRAG_NM: f64 = 0.15;
const D_REF_M: f64 = 0.016;
pub const SUPPLY_V: f64 = 120.0;
const BINS_M: [f64; 8] = [0.00025, 0.0005, 0.001, 0.002, 0.004, 0.008, 0.016, 0.032];

/// The processor's motor.
#[must_use]
pub fn nameplate() -> Nameplate {
    Nameplate {
        rated_output_w: 770.0,
        line_voltage_v: 230.0,
        frequency_hz: 60.0,
        pole_pairs: 2,
        rated_speed_rpm: 1_725.0,
        efficiency: 770.0 / 1_100.0,
        power_factor: 0.70,
        breakdown_torque_ratio: 2.3,
        friction_windage_fraction: 0.02,
        rotor_inertia_kg_m2: 4.0e-3,
        mass_kg: 11.0,
    }
}

fn config(rpm: f64, power_w: f64) -> ComminutionBatchConfig {
    ComminutionBatchConfig {
        bin_diameters_m: BINS_M.to_vec(),
        selection_rate_ref_inv_s: 0.35,
        selection_ref_diameter_m: 0.016,
        selection_exponent: 1.2,
        breakage_phi: 0.55,
        breakage_gamma: 0.85,
        breakage_beta: 2.6,
        shaft_rpm: rpm,
        shaft_power_w: power_w,
        mechanical_efficiency: 0.78,
        thermal_degradation_limit_k: 313.15,
    }
}

/// The drag coefficient `k` [N m s^2 / (kg rad^2)] fitted as the module note says.
fn drag_coefficient() -> f64 {
    let p = nameplate();
    let w = p.rated_speed_rpm * 2.0 * PI / 60.0;
    let rated_torque = p.rated_output_w / w;
    // 25 mm pieces: a batch in the 32 mm bin with d32 = 32 mm; the fit takes the d32 it starts with.
    let d32 = 0.032;
    (rated_torque - SEAL_DRAG_NM) / (1.5 * w * w * (d32 / D_REF_M).powf(0.25))
}

/// The batch in the bowl.
struct Batch {
    food: Food,
    params: FoodCuttingParams,
    state: ComminutionBatchState,
    fracture_j: f64,
}

/// One processor.
pub struct Processor {
    motor: Motor,
    batch: Option<Batch>,
    on: bool,
    k_drag: f64,
}

/// The processor's state after a step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProcessorStep {
    pub blade_rpm: f64,
    pub blade_angle_rad: f64,
    pub electric_w: f64,
    pub line_current_a: f64,
    pub motor_c: f64,
    pub shaft_w: f64,
    pub batch_kg: f64,
    pub batch_c: f64,
    pub d50_mm: f64,
    pub d32_mm: f64,
    /// Approximate piece count from the binned sizes (spheres of each bin's diameter).
    pub pieces: f64,
    pub fracture_j: f64,
    /// The batch is past FrankenSim's thermal degradation limit (40 C: emulsions break, herbs brown).
    pub overheated: bool,
    pub tripped: bool,
    pub stalled: bool,
}

impl Processor {
    /// A processor at rest, its bowl empty, in a room at `room_c`.
    ///
    /// # Errors
    /// The motor does not build.
    pub fn new(room_c: f64) -> Result<Self, String> {
        Ok(Self {
            motor: Motor::new(nameplate(), BLADE_INERTIA_KG_M2, room_c)?,
            batch: None,
            on: false,
            k_drag: drag_coefficient(),
        })
    }

    /// Switch the motor on or off (a pulse is a short on).
    pub fn switch(&mut self, on: bool) {
        self.on = on;
    }

    /// Put `mass_kg` of `food` in pieces of about `piece_m` at `temp_c` into the bowl.
    ///
    /// # Errors
    /// A batch already in, a food without a cutting card, or a bad amount.
    pub fn load(&mut self, food: Food, mass_kg: f64, piece_m: f64, temp_c: f64) -> Result<(), String> {
        if self.batch.is_some() {
            return Err("the bowl already holds a batch".to_owned());
        }
        if !(mass_kg > 0.0 && mass_kg <= 3.0 && piece_m > BINS_M[0]) {
            return Err(format!("{mass_kg} kg of {piece_m} m pieces does not fit the bowl"));
        }
        let t_k = temp_c + 273.15;
        let params = foods::cutting(food, t_k)?;
        // The size bin nearest the pieces on a logarithmic scale.
        let bin = (0..BINS_M.len())
            .min_by(|&a, &b| (BINS_M[a] / piece_m).ln().abs().total_cmp(&(BINS_M[b] / piece_m).ln().abs()))
            .unwrap_or(0);
        let mut masses = vec![0.0; BINS_M.len()];
        masses[bin] = mass_kg;
        let state = ComminutionBatchState::new(masses, t_k).map_err(|e| e.to_string())?;
        self.batch = Some(Batch { food, params, state, fracture_j: 0.0 });
        Ok(())
    }

    /// Empty the bowl: the batch's food, mass [kg] and temperature [C].
    pub fn unload(&mut self) -> Option<(Food, f64, f64)> {
        self.batch.take().map(|b| (b.food, b.state.total_mass_kg(), b.state.temperature_k - 273.15))
    }

    /// Advance `dt_s`.
    ///
    /// # Errors
    /// FrankenSim refusing the motor's or the batch's step.
    pub fn step(&mut self, dt_s: f64) -> Result<ProcessorStep, String> {
        let (m, d32) = match &self.batch {
            Some(b) => {
                let comp = ComminutionBatchComponent::new(config(1_725.0, 1.0), b.params)
                    .map_err(|e| e.to_string())?;
                (b.state.total_mass_kg(), comp.metrics(&b.state).map_err(|e| e.to_string())?.d32_m)
            }
            None => (0.0, D_REF_M),
        };
        let k = self.k_drag * m * (d32 / D_REF_M).powf(0.25);
        let mut load = |w: f64| if w > 0.0 { SEAL_DRAG_NM + k * w * w } else { 0.0 };
        let supply = Supply { on: self.on, frequency_hz: 60.0, line_voltage_v: 230.0 };
        let s = self.motor.step(dt_s, supply, &mut load)?;
        let omega = self.motor.speed_rad_s();
        // The blade's work on the batch: what the shaft delivered beyond the seal's drag.
        let shaft_w = s.load_work_j / dt_s;
        let batch_w = (shaft_w - SEAL_DRAG_NM * omega).max(0.0);
        let mut out = ProcessorStep {
            blade_rpm: omega * 60.0 / (2.0 * PI),
            blade_angle_rad: self.motor.shaft_angle_rad(),
            electric_w: s.electric_j / dt_s,
            line_current_a: s.apparent_va / SUPPLY_V,
            motor_c: self.motor.winding_c(),
            shaft_w,
            batch_kg: 0.0,
            batch_c: f64::NAN,
            d50_mm: f64::NAN,
            d32_mm: f64::NAN,
            pieces: 0.0,
            fracture_j: 0.0,
            overheated: false,
            tripped: self.motor.tripped(),
            stalled: self.motor.stalled(),
        };
        if let Some(b) = &mut self.batch {
            let rpm = omega * 60.0 / (2.0 * PI);
            let comp = ComminutionBatchComponent::new(config(rpm.max(1.0), batch_w.max(1e-9)), b.params)
                .map_err(|e| e.to_string())?;
            if rpm > 1.0 && batch_w > 0.0 {
                let o = comp.step(&mut b.state, dt_s).map_err(|e| e.to_string())?;
                b.fracture_j += o.fracture_work_j;
                out.overheated = o.thermal_degradation_exceeded;
            }
            let metrics = comp.metrics(&b.state).map_err(|e| e.to_string())?;
            out.batch_kg = metrics.total_mass_kg;
            out.batch_c = b.state.temperature_k - 273.15;
            out.d50_mm = metrics.d50_m * 1e3;
            out.d32_mm = metrics.d32_m * 1e3;
            out.pieces = b
                .state
                .bin_masses_kg
                .iter()
                .zip(BINS_M)
                .map(|(m, d)| m / (b.params.density_kg_m3 * PI * d * d * d / 6.0))
                .sum();
            out.fracture_j = b.fracture_j;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FrankenSim's test batch draws the motor's rating at speed, fines out, and warms by the share
    /// of shaft work the bowl takes, the books closed against the comminution's own temperature rise.
    #[test]
    fn a_carrot_batch_chops_down_and_warms() {
        let mut p = Processor::new(22.0).expect("processor");
        p.load(Food::RawCarrot, 1.5, 0.025, 4.0).expect("load");
        p.switch(true);
        let mut first = None;
        let mut last = None;
        let mut shaft_j = 0.0;
        let (mut peak_shaft_w, mut peak_electric_w) = (0.0_f64, 0.0_f64);
        for i in 0..(30 * 30) {
            let s = p.step(1.0 / 30.0).expect("step");
            shaft_j += (s.shaft_w - SEAL_DRAG_NM * s.blade_rpm * 2.0 * PI / 60.0).max(0.0) / 30.0;
            if i == 0 {
                first = Some(s);
            }
            if i >= 15 {
                // Past the start's inrush.
                peak_shaft_w = peak_shaft_w.max(s.shaft_w);
                peak_electric_w = peak_electric_w.max(s.electric_w);
            }
            last = Some(s);
        }
        let (a, z) = (first.expect("first"), last.expect("last"));
        let rated = nameplate().rated_output_w;
        // The coarse batch loads the blade near the rating; it eases as the pieces fine out.
        assert!(peak_shaft_w > 0.7 * rated && peak_shaft_w < 1.15 * rated, "{peak_shaft_w} W peak at the shaft");
        assert!(peak_electric_w < 1.2 * 1_100.0, "{peak_electric_w} W peak in");
        assert!(z.d50_mm < 0.5 * a.d50_mm, "{} mm -> {} mm", a.d50_mm, z.d50_mm);
        assert!((z.batch_kg - 1.5).abs() < 1e-9, "mass {}", z.batch_kg);
        let cp = foods::cutting(Food::RawCarrot, 277.15).expect("card").specific_heat_j_kg_k;
        let expected_rise = (0.78 * shaft_j - z.fracture_j) / (1.5 * cp);
        assert!((z.batch_c - 4.0 - expected_rise).abs() < 0.05, "{} C after a rise of {expected_rise} K", z.batch_c);
        assert!(z.batch_c > 4.5, "half a minute of chopping warms the batch: {} C", z.batch_c);
    }

    /// Empty and running, the blade spins near synchronous speed on a light load.
    #[test]
    fn an_empty_bowl_spins_free() {
        let mut p = Processor::new(22.0).expect("processor");
        p.switch(true);
        let mut s = p.step(1.0 / 30.0).expect("step");
        for _ in 0..90 {
            s = p.step(1.0 / 30.0).expect("step");
        }
        assert!(s.blade_rpm > 1_740.0 && s.blade_rpm < 1_800.0, "{} rpm", s.blade_rpm);
        assert!(s.electric_w < 400.0, "{} W", s.electric_w);
    }
}

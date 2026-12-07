//! A 20 qt planetary stand mixer: its induction motor (FrankenSim's machine, see `motor`) running from
//! the line, a three-speed gearbox and planetary head to the dough hook, and the dough it works.
//!
//! **The dough.** Its density and heat capacity come from FrankenSim's food card (lean bread dough at
//! 60 or 70 % hydration, pizza dough at 62 %) by Choi–Okos. Its consistency follows a power law,
//! `tau = K gamma^n`, and the hook's power the Metzner–Otto laminar mixing law with the effective
//! shear rate `k_s N`: `P = C K (k_s N)^(n-1) N^2 V` (`N` hook rev/s, `V` batch volume). `K` falls
//! with temperature and follows the dough's development: it rises to a peak at the development energy
//! and breaks down past it (the shape of a farinograph curve). All the hook's work is viscous heat in
//! the dough, less what the bowl loses to the room.
//!
//! **Estimates, named.**
//! - Motor: 1/2 hp 4-pole, 1725 rpm, 72 % efficiency, power factor 0.72, breakdown 2.5 x rated,
//!   friction and windage 1.5 %, rotor 1.8e-3 kg m^2, 7 kg, on a 120 V single-phase line (see `motor`
//!   for the balanced representation). Its thermal protector is the overload.
//! - Gearbox: hook speeds 94, 174 and 317 rpm on speeds 1-3 (ratios 18.4, 9.9 and 5.4 from 1725 rpm)
//!   at 80 %; it shifts only with the hook stopped, as gear-driven mixers require. The hook orbits the
//!   bowl once for every 1.8 turns about its own axis.
//! - Dough: `n = 0.4`; `K` at 25 C and full development 8000 (60 %), 3500 (70 %) and 6500 (62 %)
//!   Pa s^n, the order of published wheat-dough power-law consistencies; `K` falls 3 % per kelvin;
//!   development `K / K_peak = 0.6 + 0.4 (e / e_d) exp(1 - e / e_d)` with `e_d` = 15 kJ/kg of
//!   specific mixing work; `k_s = 11`.
//! - `C` is fitted so a full 11.3 kg batch of 60 % bread dough at 25 C, developed, draws 85 % of the
//!   motor's rated output at the motor shaft on speed 1. Speed 2 then asks about twice the rating and
//!   the protector opens, as mixers' capacity charts warn for stiff dough.
//! - Bowl to room: 3 W/K.

use core::f64::consts::PI;

use crate::foods::{self, Food};
use crate::motor::{Motor, Nameplate, Supply};

const GEAR_EFFICIENCY: f64 = 0.80;
const HOOK_RPM: [f64; 3] = [94.0, 174.0, 317.0];
const ORBIT_PER_SPIN: f64 = 1.0 / 1.8;
const HOOK_INERTIA_KG_M2: f64 = 0.01;
const FLOW_INDEX: f64 = 0.4;
const SHEAR_CONSTANT: f64 = 11.0;
const DEVELOPMENT_J_KG: f64 = 15_000.0;
const BOWL_LOSS_W_K: f64 = 3.0;
pub const SUPPLY_V: f64 = 120.0;
/// The 20 qt bowl's bread-dough capacity [kg].
pub const CAPACITY_KG: f64 = 11.3;

/// The mixer's motor.
#[must_use]
pub fn nameplate() -> Nameplate {
    Nameplate {
        rated_output_w: 373.0,
        line_voltage_v: 230.0,
        frequency_hz: 60.0,
        pole_pairs: 2,
        rated_speed_rpm: 1_725.0,
        efficiency: 0.72,
        power_factor: 0.72,
        breakdown_torque_ratio: 2.5,
        friction_windage_fraction: 0.015,
        rotor_inertia_kg_m2: 1.8e-3,
        mass_kg: 7.0,
    }
}

/// Gear ratio from the motor to the hook on `speed` (1-3).
fn gear_ratio(speed: u8) -> f64 {
    1_725.0 / HOOK_RPM[usize::from(speed.clamp(1, 3) - 1)]
}

/// Consistency at 25 C and full development [Pa s^n].
fn k_peak(food: Food) -> Result<f64, String> {
    Ok(match food {
        Food::BreadDough60 => 8_000.0,
        Food::BreadDough70 => 3_500.0,
        Food::PizzaDough62 => 6_500.0,
        other => return Err(format!("{other:?} is not a dough")),
    })
}

/// Development share of the peak consistency at specific mixing work `e` [J/kg].
fn development(e_j_kg: f64) -> f64 {
    let x = e_j_kg / DEVELOPMENT_J_KG;
    0.6 + 0.4 * x * (1.0 - x).exp()
}

/// Hook power [W] for consistency `k`, hook speed `n_rev_s` and batch volume `v_m3`, without `C`.
fn mixing_power_shape(k: f64, n_rev_s: f64, v_m3: f64) -> f64 {
    if n_rev_s <= 0.0 {
        return 0.0;
    }
    k * (SHEAR_CONSTANT * n_rev_s).powf(FLOW_INDEX - 1.0) * n_rev_s * n_rev_s * v_m3
}

/// `C`, fitted as the module note says.
fn power_constant() -> Result<f64, String> {
    let p = nameplate();
    let rho = foods::bulk(Food::BreadDough60, 298.15)?.density_kg_m3;
    let shape = mixing_power_shape(k_peak(Food::BreadDough60)?, HOOK_RPM[0] / 60.0, CAPACITY_KG / rho);
    Ok(0.85 * p.rated_output_w * GEAR_EFFICIENCY / shape)
}


struct Dough {
    food: Food,
    mass_kg: f64,
    temp_c: f64,
    start_c: f64,
    work_j: f64,
}

/// The mixer's controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Controls {
    pub on: bool,
    /// Speed 1-3 (the gearbox's position).
    pub speed: u8,
    pub guard_closed: bool,
    pub bowl_up: bool,
}

/// One mixer.
pub struct Mixer {
    motor: Motor,
    dough: Option<Dough>,
    controls: Controls,
    room_c: f64,
    c_mix: f64,
}

/// The mixer's state after a step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixerStep {
    pub hook_rpm: f64,
    pub hook_angle_rad: f64,
    pub orbit_angle_rad: f64,
    pub motor_rpm: f64,
    pub motor_torque_nm: f64,
    pub hook_w: f64,
    /// Power from the line [W].
    pub electric_w: f64,
    /// Line current from the 120 V supply [A].
    pub line_current_a: f64,
    pub motor_c: f64,
    pub dough_kg: f64,
    pub dough_c: f64,
    /// Dough temperature rise since it went in [K] (the baker's friction factor).
    pub dough_rise_k: f64,
    pub specific_work_kj_kg: f64,
    /// Consistency now as a share of its developed peak.
    pub development: f64,
    pub consistency_pa_sn: f64,
    pub tripped: bool,
    pub stalled: bool,
    /// Running is refused: the guard is open or the bowl is down.
    pub interlocked: bool,
}

impl Mixer {
    /// A mixer at rest on speed 1, its bowl empty, in a room at `room_c`.
    ///
    /// # Errors
    /// The motor does not build or the fit fails.
    pub fn new(room_c: f64) -> Result<Self, String> {
        let ratio = gear_ratio(1);
        Ok(Self {
            motor: Motor::new(nameplate(), HOOK_INERTIA_KG_M2 / (ratio * ratio), room_c)?,
            dough: None,
            controls: Controls { on: false, speed: 1, guard_closed: true, bowl_up: true },
            room_c,
            c_mix: power_constant()?,
        })
    }

    /// Set the controls.
    ///
    /// # Errors
    /// A speed outside 1-3, or a shift while the hook turns (a gear-driven mixer shifts stopped).
    pub fn set(&mut self, controls: Controls) -> Result<(), String> {
        if !(1..=3).contains(&controls.speed) {
            return Err(format!("speed {} is not 1-3", controls.speed));
        }
        if controls.speed != self.controls.speed && self.motor.speed_rad_s() > 1.0 {
            return Err("stop the mixer before shifting".to_owned());
        }
        self.controls = controls;
        Ok(())
    }

    /// Put `mass_kg` of dough at `temp_c` into the bowl.
    ///
    /// # Errors
    /// Not a dough, a bowl already full, or more than twice its capacity.
    pub fn load(&mut self, food: Food, mass_kg: f64, temp_c: f64) -> Result<(), String> {
        k_peak(food)?;
        if self.dough.is_some() {
            return Err("the bowl already holds dough".to_owned());
        }
        if !(mass_kg > 0.0 && mass_kg <= 2.0 * CAPACITY_KG) {
            return Err(format!("{mass_kg} kg does not fit a 20 qt bowl"));
        }
        self.dough = Some(Dough { food, mass_kg, temp_c, start_c: temp_c, work_j: 0.0 });
        Ok(())
    }

    /// Take the dough out: its food, mass [kg] and temperature [C].
    pub fn unload(&mut self) -> Option<(Food, f64, f64)> {
        self.dough.take().map(|d| (d.food, d.mass_kg, d.temp_c))
    }

    /// Advance `dt_s`.
    ///
    /// # Errors
    /// FrankenSim refusing the motor's step or the dough's properties.
    pub fn step(&mut self, dt_s: f64) -> Result<MixerStep, String> {
        let interlocked = !(self.controls.guard_closed && self.controls.bowl_up);
        let run = self.controls.on && !interlocked;
        let ratio = gear_ratio(self.controls.speed);
        let (k, v) = match &self.dough {
            Some(d) => {
                let b = foods::bulk(d.food, d.temp_c + 273.15)?;
                let k = k_peak(d.food)? * (-0.03 * (d.temp_c - 25.0)).exp() * development(d.work_j / d.mass_kg);
                (k, d.mass_kg / b.density_kg_m3)
            }
            None => (0.0, 0.0),
        };
        let c_mix = self.c_mix;
        let mut load = |w_motor: f64| {
            let n = (w_motor / ratio).max(0.0) / (2.0 * PI);
            let hook_w = c_mix * mixing_power_shape(k, n, v);
            if w_motor > 1e-6 { hook_w / (w_motor * GEAR_EFFICIENCY) } else { 0.0 }
        };
        let supply = Supply { on: run, frequency_hz: 60.0, line_voltage_v: 230.0 };
        let s = self.motor.step(dt_s, supply, &mut load)?;
        let hook_j = s.load_work_j * GEAR_EFFICIENCY;
        let mut out = MixerStep {
            hook_rpm: self.motor.speed_rad_s() / ratio * 60.0 / (2.0 * PI),
            hook_angle_rad: self.motor.shaft_angle_rad() / ratio,
            orbit_angle_rad: self.motor.shaft_angle_rad() / ratio * ORBIT_PER_SPIN,
            motor_rpm: self.motor.speed_rad_s() * 60.0 / (2.0 * PI),
            motor_torque_nm: s.torque_nm,
            hook_w: hook_j / dt_s,
            electric_w: s.electric_j / dt_s,
            line_current_a: s.apparent_va / SUPPLY_V,
            motor_c: self.motor.winding_c(),
            dough_kg: 0.0,
            dough_c: f64::NAN,
            dough_rise_k: 0.0,
            specific_work_kj_kg: 0.0,
            development: 0.0,
            consistency_pa_sn: 0.0,
            tripped: self.motor.tripped(),
            stalled: self.motor.stalled(),
            interlocked,
        };
        if let Some(d) = &mut self.dough {
            let cp = foods::bulk(d.food, d.temp_c + 273.15)?.cp_j_kg_k;
            let loss_j = BOWL_LOSS_W_K * (d.temp_c - self.room_c) * dt_s;
            d.temp_c += (hook_j - loss_j) / (d.mass_kg * cp);
            d.work_j += hook_j;
            out.dough_kg = d.mass_kg;
            out.dough_c = d.temp_c;
            out.dough_rise_k = d.temp_c - d.start_c;
            out.specific_work_kj_kg = d.work_j / d.mass_kg / 1e3;
            out.development = development(d.work_j / d.mass_kg);
            out.consistency_pa_sn = k;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `seconds`; returns the last step and whether the protector ever opened.
    fn run(mixer: &mut Mixer, seconds: f64) -> (MixerStep, bool) {
        let mut last = mixer.step(0.1).expect("step");
        let mut tripped = last.tripped;
        for _ in 1..(seconds * 10.0) as usize {
            last = mixer.step(0.1).expect("step");
            tripped |= last.tripped;
        }
        (last, tripped)
    }

    /// A full batch of bread dough on speed 1 for ten minutes: the hook near 94 rpm, the motor inside
    /// its rating, the dough developed and warmed by a few kelvin, as bakers' friction factors run.
    #[test]
    fn ten_minutes_of_bread_dough_on_speed_one() {
        let mut m = Mixer::new(22.0).expect("mixer");
        m.load(Food::BreadDough60, CAPACITY_KG, 24.0).expect("load");
        m.set(Controls { on: true, speed: 1, guard_closed: true, bowl_up: true }).expect("set");
        let (s, tripped) = run(&mut m, 600.0);
        assert!((s.hook_rpm - 94.0).abs() < 6.0, "{} rpm", s.hook_rpm);
        assert!(!tripped, "{s:?}");
        assert!(s.hook_w > 100.0 && s.hook_w < 373.0, "{} W at the hook", s.hook_w);
        assert!(s.specific_work_kj_kg > 0.5 * DEVELOPMENT_J_KG / 1e3, "{} kJ/kg", s.specific_work_kj_kg);
        assert!(s.dough_rise_k > 2.0 && s.dough_rise_k < 15.0, "{} K friction rise", s.dough_rise_k);
        assert!(s.electric_w > s.hook_w, "{} W in for {} W at the hook", s.electric_w, s.hook_w);
        println!("speed 1, 10 min: {s:?}");
    }

    /// Stiff dough on speed 2 overloads the motor while the dough develops: against the same batch on
    /// speed 1, either the winding's protector opens, or the winding runs far hotter and the dough
    /// overheats past the 32 C bakers keep under (the load eases as warm, over-mixed dough breaks down).
    #[test]
    fn stiff_dough_on_speed_two_overloads_the_motor_or_cooks_the_dough() {
        let batch = |speed: u8| {
            let mut m = Mixer::new(22.0).expect("mixer");
            m.load(Food::BreadDough60, CAPACITY_KG, 24.0).expect("load");
            m.set(Controls { on: true, speed, guard_closed: true, bowl_up: true }).expect("set");
            let mut hottest = 0.0_f64;
            let mut last = m.step(0.1).expect("step");
            let mut tripped = false;
            for _ in 1..12_000 {
                last = m.step(0.1).expect("step");
                hottest = hottest.max(last.motor_c);
                tripped |= last.tripped;
            }
            (last, hottest, tripped)
        };
        let (one, hot_one, trip_one) = batch(1);
        let (two, hot_two, trip_two) = batch(2);
        println!("20 min speed 1: winding peak {hot_one:.1} C, dough {:.1} C; speed 2: winding peak {hot_two:.1} C, dough {:.1} C, tripped {trip_two}", one.dough_c, two.dough_c);
        assert!(!trip_one);
        assert!(trip_two || (hot_two > hot_one + 10.0 && two.dough_c > 32.0), "{two:?}");
    }

    /// An open guard stops the hook; the gearbox shifts only stopped.
    #[test]
    fn the_guard_interlock_and_the_gearbox() {
        let mut m = Mixer::new(22.0).expect("mixer");
        m.load(Food::BreadDough70, 6.0, 24.0).expect("load");
        m.set(Controls { on: true, speed: 1, guard_closed: false, bowl_up: true }).expect("set");
        let (s, _) = run(&mut m, 5.0);
        assert!(s.interlocked && s.hook_rpm < 1.0, "{s:?}");
        m.set(Controls { on: true, speed: 1, guard_closed: true, bowl_up: true }).expect("close");
        run(&mut m, 3.0);
        assert!(m.set(Controls { on: true, speed: 2, guard_closed: true, bowl_up: true }).is_err());
        assert!(m.load(Food::RawCarrot, 1.0, 20.0).is_err());
    }

    #[test]
    fn development_peaks_at_its_energy_and_breaks_down_after() {
        assert!((development(DEVELOPMENT_J_KG) - 1.0).abs() < 1e-12);
        assert!(development(0.0) < development(0.5 * DEVELOPMENT_J_KG));
        assert!(development(3.0 * DEVELOPMENT_J_KG) < development(DEVELOPMENT_J_KG));
    }
}

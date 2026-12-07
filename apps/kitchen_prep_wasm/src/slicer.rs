//! A gravity-feed rotary slicer (`NSF-SLICER-ROTARY`, 420 W): its knife motor, the belt to a 12 in
//! knife, and each carriage pass cut by FrankenSim's rotary slicer (`fs-solid` cutting:
//! `BladeCuttingComponent::execute_rotary_slice`, Atkins slice-push mechanics with Archard edge wear,
//! bruising and fat smearing) on the food's card.
//!
//! **Estimates, named.**
//! - Knife motor: 1/3 hp (249 W) 4-pole, 1725 rpm, its 59 % efficiency giving the fixture's 420 W
//!   input; power factor 0.65; breakdown 2.2 x rated; friction and windage 3 %; rotor 1.2e-3 kg m^2;
//!   5 kg. Fed from a 120 V single-phase line; see `motor` for the balanced representation.
//! - Belt 4:1 at 95 %, so the knife turns at about 430 rpm (FrankenSim's range is 250-450 rpm).
//! - Knife: 12 in (radius 0.152 m), 1.4 kg disc, 0.016 kg m^2; knife bearings and belt 0.25 N m.
//! - FrankenSim's component takes the slicing velocity at the knife rim; its slicing force therefore
//!   acts at the rim, which keeps the knife's work and the cut's books the same.
//! - A pass lasts the product's width over the carriage speed; the knife carries the slicing force for
//!   that time. The operator's hand does the push work.
//! - The edge starts sharpened to FrankenSim's reference 5 um radius.

use core::f64::consts::PI;

use crate::cutting::{BladeCuttingComponent, BladeCuttingState, BladeGeometry, RotarySlicerConfig};
use crate::foods::{self, Food};
use crate::motor::{Motor, Nameplate, Supply};

pub const KNIFE_RADIUS_M: f64 = 0.152;
const BELT_RATIO: f64 = 4.0;
const BELT_EFFICIENCY: f64 = 0.95;
const KNIFE_INERTIA_KG_M2: f64 = 0.016;
const KNIFE_FRICTION_NM: f64 = 0.25;
/// The line the slicer plugs into [V rms].
pub const SUPPLY_V: f64 = 120.0;

/// The slicer's knife motor.
#[must_use]
pub fn nameplate() -> Nameplate {
    Nameplate {
        rated_output_w: 249.0,
        line_voltage_v: 230.0,
        frequency_hz: 60.0,
        pole_pairs: 2,
        rated_speed_rpm: 1_725.0,
        efficiency: 249.0 / 420.0,
        power_factor: 0.65,
        breakdown_torque_ratio: 2.2,
        friction_windage_fraction: 0.03,
        rotor_inertia_kg_m2: 1.2e-3,
        mass_kg: 5.0,
    }
}

fn blade_geometry() -> BladeGeometry {
    // FrankenSim's kitchen engine's knife: a 10 degree half wedge, 5 um edge, 5 mm chord; three
    // quarters of ruptured cells' water released at the cut face.
    BladeGeometry {
        half_wedge_angle_rad: 10.0 * PI / 180.0,
        initial_edge_radius_m: 5.0e-6,
        blade_chord_m: 0.005,
        bruising_release_fraction: 0.75,
    }
}

/// The pass in progress.
#[derive(Debug, Clone, Copy)]
struct Pass {
    duration_s: f64,
    elapsed_s: f64,
    knife_torque_nm: f64,
}

/// What the last finished cut produced.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SliceResult {
    pub slab_mass_kg: f64,
    pub slab_thickness_m: f64,
    /// Heat of the cut taken up by the slab [K].
    pub slab_warming_k: f64,
    pub push_force_n: f64,
    pub slice_force_n: f64,
    pub cut_work_j: f64,
    pub fat_smearing: bool,
    pub blunt_crushing: bool,
    pub bruised_moisture_kg: f64,
}

/// One slicer.
pub struct Slicer {
    motor: Motor,
    blade: BladeCuttingState,
    pass: Option<Pass>,
    on: bool,
    pub slabs: u64,
    pub sliced_kg: f64,
    pub last: SliceResult,
}

/// The slicer's state after a step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlicerStep {
    pub motor_rpm: f64,
    pub knife_rpm: f64,
    pub knife_angle_rad: f64,
    pub electric_w: f64,
    /// Line current from the 120 V supply [A].
    pub line_current_a: f64,
    pub motor_c: f64,
    /// Carriage progress through the pass, 0 at rest.
    pub carriage: f64,
    pub cutting: bool,
    pub edge_radius_um: f64,
    pub tripped: bool,
    pub stalled: bool,
    pub copper_heat_w: f64,
    pub knife_work_w: f64,
}

impl Slicer {
    /// A slicer at rest in a room at `room_c`.
    ///
    /// # Errors
    /// The motor does not build.
    pub fn new(room_c: f64) -> Result<Self, String> {
        let reflected = KNIFE_INERTIA_KG_M2 / (BELT_RATIO * BELT_RATIO);
        Ok(Self {
            motor: Motor::new(nameplate(), reflected, room_c)?,
            blade: BladeCuttingState::fresh(5.0e-6).map_err(|e| e.to_string())?,
            pass: None,
            on: false,
            slabs: 0,
            sliced_kg: 0.0,
            last: SliceResult::default(),
        })
    }

    /// Switch the knife on or off.
    pub fn switch(&mut self, on: bool) {
        self.on = on;
    }

    /// Knife speed [rad/s].
    #[must_use]
    pub fn knife_rad_s(&self) -> f64 {
        self.motor.speed_rad_s() / BELT_RATIO
    }

    /// Push the carriage through one pass: a product of `food` at `temp_c`, its face `width_m` (along
    /// the carriage) by `height_m`, the gauge set to `thickness_m`, the carriage moving at
    /// `carriage_m_s`. FrankenSim's rotary slice is evaluated at the knife's present speed.
    ///
    /// # Errors
    /// A pass already running, a knife not up to speed, or FrankenSim refusing the cut.
    pub fn start_pass(
        &mut self,
        food: Food,
        temp_c: f64,
        width_m: f64,
        height_m: f64,
        thickness_m: f64,
        carriage_m_s: f64,
    ) -> Result<SliceResult, String> {
        if self.pass.is_some() {
            return Err("the carriage is mid-pass".to_owned());
        }
        let knife_rpm = self.knife_rad_s() * 60.0 / (2.0 * PI);
        if knife_rpm < 0.5 * 1_725.0 / BELT_RATIO {
            return Err(format!("the knife turns at {knife_rpm:.0} rpm; start it first"));
        }
        if !(width_m > 0.0 && height_m > 0.0 && height_m < KNIFE_RADIUS_M && carriage_m_s > 0.0) {
            return Err(format!("a {width_m} m by {height_m} m face at {carriage_m_s} m/s is not a pass"));
        }
        let t_k = temp_c + 273.15;
        let params = foods::cutting(food, t_k)?;
        let cp = params.specific_heat_j_kg_k;
        let component = BladeCuttingComponent::new(blade_geometry(), params).map_err(|e| e.to_string())?;
        let cfg = RotarySlicerConfig {
            blade_radius_m: KNIFE_RADIUS_M,
            blade_rpm: knife_rpm,
            carriage_velocity_m_s: carriage_m_s,
            dial_thickness_m: thickness_m,
            product_width_m: width_m,
            product_height_m: height_m,
            food_temp_k: t_k,
        };
        let out = component.execute_rotary_slice(&mut self.blade, &cfg).map_err(|e| e.to_string())?;
        let duration_s = width_m / carriage_m_s;
        let e = out.cut.energy;
        let result = SliceResult {
            slab_mass_kg: out.slab_mass_kg,
            slab_thickness_m: out.slab_thickness_m,
            slab_warming_k: e.thermal_enthalpy_deposit_j / (out.slab_mass_kg * cp),
            push_force_n: out.cut.push_force_n,
            slice_force_n: out.cut.slice_force_n,
            cut_work_j: e.total_mechanical_work_j,
            fat_smearing: out.fat_smearing_predicted,
            blunt_crushing: e.blunt_crushing_regime,
            bruised_moisture_kg: out.cut.bruised_moisture_kg,
        };
        self.pass = Some(Pass {
            duration_s,
            elapsed_s: 0.0,
            knife_torque_nm: out.cut.slice_force_n * KNIFE_RADIUS_M,
        });
        self.last = result;
        Ok(result)
    }

    /// Advance `dt_s`.
    ///
    /// # Errors
    /// FrankenSim refusing the motor's step.
    pub fn step(&mut self, dt_s: f64) -> Result<SlicerStep, String> {
        let cutting = self.pass.is_some();
        let knife_torque = self.pass.map_or(0.0, |p| p.knife_torque_nm);
        let mut load = |w_motor: f64| {
            let friction = if w_motor > 0.0 { KNIFE_FRICTION_NM } else { 0.0 };
            (friction + knife_torque) / (BELT_RATIO * BELT_EFFICIENCY)
        };
        let supply = Supply { on: self.on, frequency_hz: 60.0, line_voltage_v: 230.0 };
        let s = self.motor.step(dt_s, supply, &mut load)?;
        let mut carriage = 0.0;
        if let Some(p) = &mut self.pass {
            p.elapsed_s += dt_s;
            carriage = (p.elapsed_s / p.duration_s).min(1.0);
            if p.elapsed_s >= p.duration_s {
                self.pass = None;
                self.slabs += 1;
                self.sliced_kg += self.last.slab_mass_kg;
            }
        }
        Ok(SlicerStep {
            motor_rpm: self.motor.speed_rad_s() * 60.0 / (2.0 * PI),
            knife_rpm: self.knife_rad_s() * 60.0 / (2.0 * PI),
            knife_angle_rad: self.motor.shaft_angle_rad() / BELT_RATIO,
            electric_w: s.electric_j / dt_s,
            line_current_a: s.apparent_va / SUPPLY_V,
            motor_c: self.motor.winding_c(),
            carriage,
            cutting,
            edge_radius_um: self.blade.edge_radius_m * 1e6,
            tripped: self.motor.tripped(),
            stalled: self.motor.stalled(),
            copper_heat_w: s.copper_heat_j / dt_s,
            knife_work_w: s.load_work_j / dt_s,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running() -> Slicer {
        let mut s = Slicer::new(22.0).expect("slicer");
        s.switch(true);
        for _ in 0..60 {
            s.step(1.0 / 30.0).expect("step");
        }
        s
    }

    /// Idling, the knife turns near 430 rpm and the motor draws well under its 420 W rating.
    #[test]
    fn the_knife_comes_up_to_speed() {
        let mut s = running();
        let st = s.step(1.0 / 30.0).expect("step");
        assert!((st.knife_rpm - 1_725.0 / BELT_RATIO).abs() < 20.0, "{} rpm", st.knife_rpm);
        assert!(st.electric_w > 20.0 && st.electric_w < 300.0, "{} W idling", st.electric_w);
    }

    /// Chilled cheddar at 2 mm: FrankenSim's slab, a clean high slice-push ratio cut, the knife
    /// loaded while the carriage crosses, one slab counted when it has.
    #[test]
    fn a_pass_cuts_one_slab_and_loads_the_knife() {
        let mut s = running();
        let idle = s.step(1.0 / 30.0).expect("idle").electric_w;
        let r = s.start_pass(Food::AgedCheddar, 4.0, 0.10, 0.08, 0.002, 0.15).expect("pass");
        assert!((r.slab_thickness_m - 0.002).abs() < 1e-12);
        let expected_mass = 0.002 * 0.10 * 0.08 * foods::bulk(Food::AgedCheddar, 277.15).expect("bulk").density_kg_m3;
        assert!((r.slab_mass_kg - expected_mass).abs() < 1e-9, "{} kg", r.slab_mass_kg);
        assert!(!r.fat_smearing, "chilled cheese slices clean");
        let mid = s.step(0.2).expect("mid pass");
        assert!(mid.cutting && mid.electric_w > idle, "{} W cutting vs {idle} W idle", mid.electric_w);
        for _ in 0..20 {
            s.step(0.1).expect("step");
        }
        assert_eq!(s.slabs, 1);
        assert!((s.sliced_kg - r.slab_mass_kg).abs() < 1e-15);
    }

    /// Warm cheese smears; hundreds of passes dull the edge (Archard wear).
    #[test]
    fn warm_fat_smears_and_the_edge_wears() {
        let mut s = running();
        let r0 = s.edge_radius();
        let warm = s.start_pass(Food::AgedCheddar, 34.0, 0.10, 0.08, 0.002, 0.15).expect("warm pass");
        assert!(warm.fat_smearing, "cheddar above its fat's melting point smears");
        for _ in 0..30 {
            s.step(0.1).expect("step");
        }
        for _ in 0..200 {
            s.start_pass(Food::RawCarrot, 4.0, 0.03, 0.03, 0.002, 0.3).expect("pass");
            s.step(0.2).expect("step");
        }
        assert!(s.edge_radius() > r0, "edge {} um after {} um", s.edge_radius() * 1e6, r0 * 1e6);
    }

    /// Off, the knife cannot cut.
    #[test]
    fn a_stopped_knife_refuses_a_pass() {
        let mut s = Slicer::new(22.0).expect("slicer");
        assert!(s.start_pass(Food::RawCarrot, 4.0, 0.03, 0.03, 0.002, 0.2).is_err());
    }

    impl Slicer {
        fn edge_radius(&self) -> f64 {
            self.blade.edge_radius_m
        }
    }
}

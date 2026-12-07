//! The commissary's conveyor dishwasher (`dishwasher-conveyor-1`, 26 kW) and its rinse booster
//! (`booster-36kw-comm`, 36 kW).
//!
//! FrankenSim has no warewashing model; this one is built from its parts. The wash tank and the
//! booster's tank are well-mixed bodies of IF97 liquid water. The wash tank is held at NSF/ANSI 3's
//! 160 F conveyor wash minimum by its element and thermostat; the booster holds the final rinse at
//! NSF/ANSI 3's 180 F. While racks pass, the booster's rinse lands in the wash tank (which overflows to
//! drain at its own temperature) and is replaced at the booster by building hot water; the ware takes
//! the wash's heat; the sprays humidify the air the exhaust draws through. Idle, the curtained tank
//! loses heat through its free surface (FrankenSim's horizontal-surface convection and, by the
//! Chilton-Colburn analogy, evaporation) and its walls.
//!
//! Known: 26 kW machine, 36 kW booster (the assembly); 160 F wash and 180 F rinse (NSF/ANSI 3).
//! Estimated, and named in [`DishSpec::commissary`]: tank and booster volumes, the motors, the rinse per
//! rack, the ware per rack, the exhaust, the wall conductances, the inlet water.

use fs_porous::solver1d::saturation_vapor_pressure_water_pa;

use crate::kitchen_appliance::{ApplianceResult, f_to_k, lid_loss_w, water_liquid};
use crate::kitchen_food::{R_VAPOR_J_KG_K, chilton_colburn_h_m};
use crate::vessel::latent_j_kg;

/// The machine, as the model needs it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DishSpec {
    pub tank_heater_w: f64,
    pub wash_pump_w: f64,
    pub conveyor_w: f64,
    pub tank_water_kg: f64,
    pub tank_area_m2: f64,
    pub tank_ua_w_k: f64,
    pub wash_set_k: f64,
    pub booster_w: f64,
    pub booster_water_kg: f64,
    pub booster_ua_w_k: f64,
    pub rinse_set_k: f64,
    pub differential_k: f64,
    pub inlet_k: f64,
    pub rinse_kg_per_rack: f64,
    pub ware_kg_per_rack: f64,
    pub ware_cp_j_kg_k: f64,
    pub exhaust_m3_s: f64,
    /// The exhausted air leaves saturated at this temperature [K].
    pub exhaust_out_k: f64,
}

impl DishSpec {
    /// The commissary's machine. Estimates, each named:
    /// - wash pump 1.5 kW (2 hp) and conveyor drive 0.37 kW (1/2 hp); the tank element is the rest of
    ///   the 26 kW rating, 24.13 kW;
    /// - wash tank 20 gal (75.7 kg), free surface 0.45 m^2, walls 10 W/K;
    /// - booster tank 6 gal (22.7 kg), 3 W/K; building hot water in at 140 F;
    /// - final rinse 0.5 gal (1.89 kg) per rack (between today's certified conveyors at about 0.3 and
    ///   older single-tank machines at 0.7); 6 kg of ceramic ware per rack at 900 J/(kg K);
    /// - exhaust 200 cfm (0.0944 m^3/s) of room air drawn across the sprays, leaving saturated at 35 C
    ///   (the hood's mixed air, far below the 71 C wash);
    /// - thermostat differentials 2 K.
    #[must_use]
    pub fn commissary(machine_w: f64, booster_w: f64) -> Self {
        let wash_pump_w = 1_500.0;
        let conveyor_w = 370.0;
        Self {
            tank_heater_w: machine_w - wash_pump_w - conveyor_w,
            wash_pump_w,
            conveyor_w,
            tank_water_kg: 75.7,
            tank_area_m2: 0.45,
            tank_ua_w_k: 10.0,
            wash_set_k: f_to_k(160.0),
            booster_w,
            booster_water_kg: 22.7,
            booster_ua_w_k: 3.0,
            rinse_set_k: f_to_k(180.0),
            differential_k: 2.0,
            inlet_k: f_to_k(140.0),
            rinse_kg_per_rack: 1.89,
            ware_kg_per_rack: 6.0,
            ware_cp_j_kg_k: 900.0,
            exhaust_m3_s: 0.0944,
            exhaust_out_k: 308.15,
        }
    }
}

/// What one step did, as mean rates over the step.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DishStep {
    pub tank_k: f64,
    pub booster_k: f64,
    pub tank_heater_w: f64,
    pub booster_heater_w: f64,
    pub motors_w: f64,
    /// Fresh hot water drawn into the booster [kg/s].
    pub water_kg_s: f64,
    /// Water leaving as vapour [kg/s].
    pub vapour_kg_s: f64,
    /// Heat into the ware [W].
    pub ware_w: f64,
    /// Heat to the room and its exhaust, sensible and latent [W].
    pub room_w: f64,
}

/// The dishwasher twin.
pub struct Dishwasher {
    pub spec: DishSpec,
    tank_k: f64,
    booster_k: f64,
    tank_heating: bool,
    booster_heating: bool,
    p_pa: f64,
}

fn h_liquid(p_pa: f64, t_k: f64) -> ApplianceResult<f64> {
    Ok(water_liquid(p_pa, t_k)?.specific_enthalpy().value())
}

/// Liquid water's specific heat at `t_k` [J/(kg K)] (IF97, centred difference).
fn cp_liquid(p_pa: f64, t_k: f64) -> ApplianceResult<f64> {
    Ok(h_liquid(p_pa, t_k + 0.5)? - h_liquid(p_pa, t_k - 0.5)?)
}

impl Dishwasher {
    /// The machine filled from the hot-water supply, its tanks at the supply's temperature.
    #[must_use]
    pub fn new(spec: DishSpec, p_pa: f64) -> Self {
        Self {
            tank_k: spec.inlet_k,
            booster_k: spec.inlet_k,
            tank_heating: false,
            booster_heating: false,
            spec,
            p_pa,
        }
    }

    /// One step of `dt_s` at `racks_per_hour` (0: idle, pump and conveyor off), ware coming in at
    /// `ware_in_k`, in room air at `room_k`, `room_rh`.
    ///
    /// # Errors
    /// A bad step or rate, a correlation or IF97 refuses.
    pub fn step(&mut self, dt_s: f64, racks_per_hour: f64, ware_in_k: f64, room_k: f64, room_rh: f64) -> ApplianceResult<DishStep> {
        let s = self.spec;
        if !(dt_s.is_finite() && dt_s > 0.0 && dt_s <= 60.0 && racks_per_hour.is_finite() && racks_per_hour >= 0.0) {
            return Err(format!("dishwasher step {dt_s} s at {racks_per_hour} racks/h refused"));
        }
        let running = racks_per_hour > 0.0;
        let p = self.p_pa;
        // Thermostats.
        if self.tank_k <= s.wash_set_k - s.differential_k {
            self.tank_heating = true;
        } else if self.tank_k >= s.wash_set_k {
            self.tank_heating = false;
        }
        if self.booster_k <= s.rinse_set_k - s.differential_k {
            self.booster_heating = true;
        } else if self.booster_k >= s.rinse_set_k {
            self.booster_heating = false;
        }
        let tank_heater_w = if self.tank_heating { s.tank_heater_w } else { 0.0 };
        let booster_heater_w = if self.booster_heating { s.booster_w } else { 0.0 };
        let motors_w = if running { s.wash_pump_w + s.conveyor_w } else { 0.0 };
        let racks_s = racks_per_hour / 3_600.0;
        let rinse_kg_s = s.rinse_kg_per_rack * racks_s;
        // Booster: hot water in at the inlet, rinse out at its own temperature.
        let h_b = h_liquid(p, self.booster_k)?;
        let booster_net_w = booster_heater_w
            - rinse_kg_s * (h_b - h_liquid(p, s.inlet_k)?)
            - s.booster_ua_w_k * (self.booster_k - room_k);
        // Wash tank: the rinse lands in it and it overflows at its own temperature; the ware takes heat;
        // the walls lose to the room; running, the exhaust draws saturated air off the sprays; idle, the
        // free surface convects and evaporates.
        let h_t = h_liquid(p, self.tank_k)?;
        let rinse_in_w = rinse_kg_s * (h_b - h_t);
        let ware_w = racks_s * s.ware_kg_per_rack * s.ware_cp_j_kg_k * (self.tank_k - ware_in_k).max(0.0);
        let walls_w = s.tank_ua_w_k * (self.tank_k - room_k);
        let (surface_w, vapour_kg_s) = if running {
            // Moist-air enthalpy over dry air [J/kg] at t_k with humidity ratio w (cp 1006 dry air,
            // 1860 vapour, 2.501 MJ/kg latent at 0 C).
            let moist = |t_k: f64, w: f64| 1_006.0 * (t_k - 273.15) + w * (2.501e6 + 1_860.0 * (t_k - 273.15));
            let ratio = |p_v: f64| 0.622 * p_v / (p - p_v);
            let t_out = s.exhaust_out_k.max(room_k);
            let w_out = ratio(saturation_vapor_pressure_water_pa(t_out));
            let w_in = ratio(room_rh * saturation_vapor_pressure_water_pa(room_k));
            let rho_air = p / (287.05 * room_k);
            let m_air = rho_air * s.exhaust_m3_s;
            (m_air * (moist(t_out, w_out) - moist(room_k, w_in)), m_air * (w_out - w_in).max(0.0))
        } else {
            let d_m = (4.0 * s.tank_area_m2 / std::f64::consts::PI).sqrt();
            let mut below = 0usize;
            let convective_w = lid_loss_w(self.tank_k, room_k, d_m, 1.0e-9, p, &mut below)?;
            let h_conv = convective_w / (s.tank_area_m2 * (self.tank_k - room_k).max(1e-6));
            let h_m = chilton_colburn_h_m(h_conv, 0.5 * (self.tank_k + room_k), p)?;
            let rho_s = saturation_vapor_pressure_water_pa(self.tank_k) / (R_VAPOR_J_KG_K * self.tank_k);
            let rho_r = room_rh * saturation_vapor_pressure_water_pa(room_k) / (R_VAPOR_J_KG_K * room_k);
            let evap = (h_m * s.tank_area_m2 * (rho_s - rho_r)).max(0.0);
            (convective_w + evap * latent_j_kg(self.tank_k)?, evap)
        };
        let tank_net_w = tank_heater_w + rinse_in_w - ware_w - walls_w - surface_w;
        self.booster_k += dt_s * booster_net_w / (s.booster_water_kg * cp_liquid(p, self.booster_k)?);
        self.tank_k += dt_s * tank_net_w / (s.tank_water_kg * cp_liquid(p, self.tank_k)?);
        Ok(DishStep {
            tank_k: self.tank_k,
            booster_k: self.booster_k,
            tank_heater_w,
            booster_heater_w,
            motors_w,
            water_kg_s: rinse_kg_s,
            vapour_kg_s,
            ware_w,
            room_w: walls_w + surface_w + s.booster_ua_w_k * (self.booster_k - room_k),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From a fill of building hot water both tanks reach their NSF temperatures; idle, the machine
    /// draws about what a certified conveyor's idle rate is (1-2.5 kW).
    #[test]
    fn heats_up_and_idles() {
        let mut d = Dishwasher::new(DishSpec::commissary(26_000.0, 36_000.0), 101_325.0);
        let mut t = 0;
        while (d.tank_k < d.spec.wash_set_k - 2.0 || d.booster_k < d.spec.rinse_set_k - 2.0) && t < 3_600 {
            d.step(1.0, 0.0, 295.15, 295.15, 0.48).expect("heat");
            t += 1;
        }
        println!("dishwasher ready from a 140 F fill: {t} s");
        assert!(t < 3_600);
        let mut energy = 0.0;
        for _ in 0..3_600 {
            let s = d.step(1.0, 0.0, 295.15, 295.15, 0.48).expect("idle");
            energy += s.tank_heater_w + s.booster_heater_w;
        }
        let idle_kw = energy / 3_600.0 / 1_000.0;
        println!("dishwasher idle: {idle_kw:.2} kW");
        assert!(idle_kw > 1.0 && idle_kw < 2.5, "{idle_kw} kW");
    }

    /// At 200 racks an hour the booster holds its 180 F rinse and the tank its 160 F wash; the booster's
    /// recovery is the rinse's mass times IF97's enthalpy rise.
    #[test]
    fn holds_temperature_in_service() {
        let mut d = Dishwasher::new(DishSpec::commissary(26_000.0, 36_000.0), 101_325.0);
        for _ in 0..3_600 {
            d.step(1.0, 0.0, 295.15, 295.15, 0.48).expect("heat");
        }
        let (mut low_tank, mut low_rinse, mut booster_j, mut water) = (f64::INFINITY, f64::INFINITY, 0.0, 0.0);
        for _ in 0..1_800 {
            let s = d.step(1.0, 200.0, 295.15, 295.15, 0.48).expect("service");
            low_tank = low_tank.min(s.tank_k);
            low_rinse = low_rinse.min(s.booster_k);
            booster_j += s.booster_heater_w;
            water += s.water_kg_s;
        }
        println!("in service: tank low {:.1} C, rinse low {:.1} C, {:.1} L of rinse in 30 min", low_tank - 273.15, low_rinse - 273.15, water);
        assert!(low_rinse > f_to_k(180.0) - 4.0 && low_tank > f_to_k(160.0) - 6.0);
        let rise = h_liquid(101_325.0, f_to_k(180.0)).unwrap() - h_liquid(101_325.0, f_to_k(140.0)).unwrap();
        assert!((booster_j - water * rise).abs() < 0.1 * booster_j, "{booster_j} J against {} J", water * rise);
    }
}

//! A tilting braising pan (the commissary's `tilt-skillet-40gal-1`: 40 gal, 18 kW electric).
//!
//! Its pan bottom is a thermostatic electric plate: FrankenSim's `Griddle` (the plate in cells, one
//! element and thermostat per zone, the F1275 grade's fitted chassis and attached capacity per area).
//! What it holds is a lumped body of IF97 water and food ([`crate::vessel::step_liquid`]) open or
//! lidded at the top, taking each zone's heat through a liquid film on the plate's cooking surface.
//!
//! Known: 40 gal (151.4 L), 18 kW (the assembly). Estimated, and named in [`TiltSkillet::new`]: the
//! pan's 36 x 24 in bottom, its 3/4 in steel plate, three 6 kW zones, the liquid films.

use crate::griddle::{CLASS, plate_spec, reference};
use crate::hob::PotState;
use crate::kitchen_appliance::{ApplianceResult, Griddle, GriddleStep, INCH_M};
use crate::vessel::{LiquidStep, Top, step_liquid};

/// Zones of the installed skillet's bottom.
pub const SKILLET_ZONES: usize = 3;
/// Liquid on the plate: unstirred below the boil and nucleate boiling [W/(m^2 K)] (mid-range
/// textbook values for water on a heated horizontal plate).
pub const LIQUID_H_W_M2_K: f64 = 1_200.0;
pub const BOILING_H_W_M2_K: f64 = 10_000.0;

/// What one skillet step did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkilletStep {
    pub plate: GriddleStep,
    /// Heat from the plate into the contents [W].
    pub contents_w: f64,
    pub top: LiquidStep,
}

/// The skillet twin.
pub struct TiltSkillet {
    plate: Griddle,
    zone_area_m2: f64,
    pan_area_m2: f64,
    p_pa: f64,
}

impl TiltSkillet {
    /// The installed skillet cold. Estimated: a 36 x 24 in pan bottom of 3/4 in steel (the trade's
    /// 40 gal pans; clad bottoms run 5/8-1 in), three zones of a third of the rating each, the F1275
    /// record's thermostat differential and surface emissivity, its fitted class.
    ///
    /// # Errors
    /// The F1275 record, the steel card or FrankenSim's plate refuses.
    pub fn new(rated_w: f64, room_k: f64, p_pa: f64) -> ApplianceResult<Self> {
        let r = reference()?;
        let plate_m = [36.0 * INCH_M, 24.0 * INCH_M];
        let spec = plate_spec(plate_m, 0.75 * INCH_M, r.emissivity, SKILLET_ZONES, rated_w / SKILLET_ZONES as f64, r.differential_k, CLASS)?;
        let pan_area_m2 = plate_m[0] * plate_m[1];
        Ok(Self {
            plate: Griddle::new(&spec, room_k, p_pa)?,
            zone_area_m2: pan_area_m2 / SKILLET_ZONES as f64,
            pan_area_m2,
            p_pa,
        })
    }

    /// Cooking-surface temperature at the centre of zone `z` [K].
    #[must_use]
    pub fn zone_surface_k(&self, z: usize) -> f64 {
        self.plate.zone_surface_k(z)
    }

    /// One step of `dt_s`, the dial at `setpoint_k`, holding `contents` (the kitchen owns them) under a
    /// lid or open. Empty contents (no water, no food) leave the plate bare.
    ///
    /// # Errors
    /// A bad step or state, FrankenSim's plate, a correlation or IF97 refuses.
    pub fn step(
        &mut self,
        dt_s: f64,
        setpoint_k: f64,
        contents: &mut PotState,
        lidded: bool,
        room_k: f64,
        room_rh: f64,
    ) -> ApplianceResult<SkilletStep> {
        let wet = contents.water_kg > 0.0 || contents.solids_j_k > 0.0;
        let mut food_w = [0.0; SKILLET_ZONES];
        let mut covered = [0.0; SKILLET_ZONES];
        if wet {
            let t_boil = fs_thermochem::water::if97::If97SaturationPair::at_pressure(fs_qty::Pressure::new(self.p_pa))
                .map_err(|e| format!("IF97 saturation: {e:?}"))?
                .temperature()
                .value();
            for z in 0..SKILLET_ZONES {
                let surface = self.plate.zone_surface_k(z);
                let h = if contents.water_kg > 0.0 && contents.temp_k >= t_boil - 0.5 && surface > contents.temp_k {
                    BOILING_H_W_M2_K
                } else {
                    LIQUID_H_W_M2_K
                };
                food_w[z] = h * self.zone_area_m2 * (surface - contents.temp_k);
                covered[z] = 0.999;
            }
        }
        let plate = self.plate.step(dt_s, setpoint_k, room_k, &food_w, &covered, false)?;
        let contents_w = plate.food_j / dt_s;
        let top = if wet {
            step_liquid(
                contents,
                contents_w,
                Top { area_m2: self.pan_area_m2, lidded, lid_emissivity: 0.3 },
                room_k,
                room_rh,
                self.p_pa,
                dt_s,
            )?
        } else {
            LiquidStep::default()
        };
        Ok(SkilletStep { plate, contents_w, top })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The skillet brings 20 L of stock to the boil through its plate, and its plate holds its dial
    /// when it is empty.
    #[test]
    fn brings_stock_to_the_boil() {
        let mut sk = TiltSkillet::new(18_000.0, 295.15, 101_325.0).expect("skillet");
        let mut stock = PotState { temp_k: 288.15, water_kg: 20.0, solids_j_k: 2.0 * 3_600.0 };
        let mut t = 0;
        while stock.temp_k < 372.0 && t < 7_200 {
            sk.step(1.0, 450.0, &mut stock, true, 295.15, 0.48).expect("step");
            t += 1;
        }
        println!("tilt skillet: 20 L stock 15 C -> boil in {} min", t / 60);
        assert!(stock.temp_k >= 372.0);
        let mut empty = PotState { temp_k: 295.15, water_kg: 0.0, solids_j_k: 0.0 };
        let mut dry = TiltSkillet::new(18_000.0, 295.15, 101_325.0).expect("skillet");
        for _ in 0..3_600 {
            dry.step(1.0, 450.0, &mut empty, false, 295.15, 0.48).expect("dry");
        }
        let centre = dry.zone_surface_k(1);
        assert!((centre - 450.0).abs() < 15.0, "{centre} K");
    }
}

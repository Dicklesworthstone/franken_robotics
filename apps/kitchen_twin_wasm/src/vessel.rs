//! A body of water and food heated through its floor or wall (a kettle's jacket, a skillet's plate),
//! open or lidded at the top.

use fs_porous::solver1d::saturation_vapor_pressure_water_pa;
use fs_qty::{Pressure, Temperature};
use fs_thermochem::water::if97::If97SaturationPair;

use crate::hob::PotState;
use crate::kitchen_appliance::{ApplianceResult, PotLoad, lid_loss_w};
use crate::kitchen_food::{R_VAPOR_J_KG_K, chilton_colburn_h_m};

/// Stefan-Boltzmann constant [W/(m^2 K^4)] (CODATA 2018).
pub const SIGMA: f64 = 5.670_374_419e-8;
/// Emissivity of a water surface (0.95-0.96 in the thermal infrared).
pub const WATER_EMISSIVITY: f64 = 0.95;

/// The top of the contents.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Top {
    /// Free-surface area [m^2].
    pub area_m2: f64,
    /// A lid on it: FrankenSim's lid loss (natural convection and grey radiation from the lid) and no
    /// evaporation. Off: the free surface convects, radiates and evaporates.
    pub lidded: bool,
    /// The lid's emissivity, when lidded.
    pub lid_emissivity: f64,
}

/// What one step of the contents did.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LiquidStep {
    /// Heat through the top to the room, sensible (convection and radiation) [W].
    pub top_w: f64,
    /// Water evaporated from an open surface below the boil [kg].
    pub evaporated_kg: f64,
    /// Water boiled off at the boil [kg].
    pub boiled_kg: f64,
    /// Steam and vapour leaving [kg/s].
    pub vapour_kg_s: f64,
    /// All heat given to the kitchen by the top: sensible, and the latent heat of what left [W].
    pub room_w: f64,
    /// Boiling point at the site pressure [K].
    pub boiling_k: f64,
}

/// Latent heat of water at `t_k` [J/kg] (IF97 saturation at that temperature).
pub fn latent_j_kg(t_k: f64) -> ApplianceResult<f64> {
    let sat = If97SaturationPair::at_temperature(Temperature::new(t_k))
        .map_err(|e| format!("IF97 saturation at {t_k} K: {e:?}"))?;
    Ok(sat.vapor().specific_enthalpy().value() - sat.liquid().specific_enthalpy().value())
}

/// One step of `dt_s` of the contents `state` taking `heat_in_w` through the floor or wall.
///
/// The top loses heat as [`Top`] says. An open surface below the boil evaporates by the
/// Chilton-Colburn analogy (FrankenSim's `chilton_colburn_h_m`) from the convective coefficient of
/// FrankenSim's horizontal-surface loss (`lid_loss_w` at negligible emissivity, so it is convection
/// alone), driven by the saturation vapour density at the surface against the room's; the water it
/// takes leaves with its latent heat. The enthalpy step is the F1521 lumped pot's on IF97 water, as
/// [`crate::hob::step_pot`]'s: heat past the boil leaves as steam, and a pot that boils dry within
/// the step carries the rest into its steel and food.
///
/// # Errors
/// A bad step, state or top, a correlation's refusal, or IF97.
pub fn step_liquid(
    state: &mut PotState,
    heat_in_w: f64,
    top: Top,
    room_k: f64,
    room_rh: f64,
    p_pa: f64,
    dt_s: f64,
) -> ApplianceResult<LiquidStep> {
    if !(dt_s.is_finite() && dt_s > 0.0 && dt_s <= 60.0) {
        return Err(format!("liquid step must lie in (0, 60] s, got {dt_s} s"));
    }
    if !(heat_in_w.is_finite() && top.area_m2.is_finite() && top.area_m2 > 0.0 && (0.0..=1.0).contains(&room_rh)) {
        return Err(format!("liquid step heat {heat_in_w} W, top {top:?}, room RH {room_rh} refused"));
    }
    if !(state.temp_k.is_finite() && state.water_kg >= 0.0 && state.solids_j_k >= 0.0)
        || (state.water_kg == 0.0 && state.solids_j_k == 0.0)
    {
        return Err(format!("liquid state {state:?} is not a load"));
    }
    let sat = If97SaturationPair::at_pressure(Pressure::new(p_pa)).map_err(|e| format!("IF97 saturation: {e:?}"))?;
    let t_boil_k = sat.temperature().value();
    let h_fg_boil = sat.vapor().specific_enthalpy().value() - sat.liquid().specific_enthalpy().value();
    // The top surface as a disc of the same area: L = A/P of FrankenSim's plate cards.
    let d_m = (4.0 * top.area_m2 / std::f64::consts::PI).sqrt();
    let mut below = 0usize;
    let (top_w, evaporated_kg, latent_w) = if top.lidded {
        (lid_loss_w(state.temp_k, room_k, d_m, top.lid_emissivity, p_pa, &mut below)?, 0.0, 0.0)
    } else {
        let convective_w = lid_loss_w(state.temp_k, room_k, d_m, 1.0e-9, p_pa, &mut below)?;
        let radiant_w = WATER_EMISSIVITY * SIGMA * top.area_m2 * (state.temp_k.powi(4) - room_k.powi(4));
        let mut evaporated = 0.0;
        let mut latent = 0.0;
        if state.water_kg > 0.0 && state.temp_k < t_boil_k && state.temp_k > room_k {
            let h_conv = convective_w / (top.area_m2 * (state.temp_k - room_k));
            let film_k = 0.5 * (state.temp_k + room_k);
            let h_m = chilton_colburn_h_m(h_conv, film_k, p_pa)?;
            let rho_v_surface = saturation_vapor_pressure_water_pa(state.temp_k) / (R_VAPOR_J_KG_K * state.temp_k);
            let rho_v_room = room_rh * saturation_vapor_pressure_water_pa(room_k) / (R_VAPOR_J_KG_K * room_k);
            evaporated = (h_m * top.area_m2 * (rho_v_surface - rho_v_room) * dt_s).clamp(0.0, state.water_kg);
            latent = evaporated * latent_j_kg(state.temp_k)? / dt_s;
        }
        (convective_w + radiant_w, evaporated, latent)
    };
    // The evaporated water leaves as liquid at the contents' temperature, taking its latent heat.
    state.water_kg -= evaporated_kg;
    let dh = dt_s * (heat_in_w - top_w - latent_w);
    let mut boiled_kg = 0.0;
    if state.water_kg > 0.0 {
        let mut load = PotLoad::new(p_pa, state.water_kg, 1.0, state.solids_j_k, state.temp_k.min(t_boil_k))?;
        let h_boil = load.enthalpy_j(t_boil_k)?;
        if dh > h_boil {
            let past_boil_j = dh - h_boil;
            let all_water_j = load.water_kg * h_fg_boil;
            if past_boil_j > all_water_j && state.solids_j_k > 0.0 {
                boiled_kg = load.water_kg;
                load.water_kg = 0.0;
                state.temp_k = t_boil_k + (past_boil_j - all_water_j) / state.solids_j_k;
            } else {
                boiled_kg = (past_boil_j / h_fg_boil).min(load.water_kg);
                load.water_kg -= boiled_kg;
                state.temp_k = t_boil_k;
            }
        } else {
            state.temp_k = load.temperature_k(dh, state.temp_k.min(t_boil_k))?;
        }
        state.water_kg = load.water_kg;
    } else if state.solids_j_k > 0.0 {
        state.temp_k += dh / state.solids_j_k;
    }
    let room_w = top_w + latent_w + boiled_kg * h_fg_boil / dt_s;
    Ok(LiquidStep {
        top_w,
        evaporated_kg,
        boiled_kg,
        vapour_kg_s: (evaporated_kg + boiled_kg) / dt_s,
        room_w,
        boiling_k: t_boil_k,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An open pan of hot water evaporates and cools; a lid stops the evaporation.
    #[test]
    fn an_open_surface_evaporates_and_a_lid_stops_it() {
        let top = Top { area_m2: 0.5, lidded: false, lid_emissivity: 0.3 };
        let mut open = PotState { temp_k: 353.15, water_kg: 50.0, solids_j_k: 20_000.0 };
        let s = step_liquid(&mut open, 0.0, top, 295.15, 0.48, 101_325.0, 1.0).expect("open");
        assert!(s.evaporated_kg > 0.0 && open.temp_k < 353.15);
        // An 80 C, 0.5 m^2 open surface loses a few kW, most of it as evaporation.
        assert!(s.room_w > 1_000.0 && s.room_w < 10_000.0, "{} W", s.room_w);
        let mut lidded = PotState { temp_k: 353.15, water_kg: 50.0, solids_j_k: 20_000.0 };
        let l = step_liquid(&mut lidded, 0.0, Top { lidded: true, ..top }, 295.15, 0.48, 101_325.0, 1.0).expect("lidded");
        assert_eq!(l.evaporated_kg, 0.0);
        assert!(l.room_w < s.room_w);
    }

    /// The step's books close: heat in = sensible rise + latent heat of what left + top loss.
    #[test]
    fn the_books_close() {
        let top = Top { area_m2: 0.3, lidded: false, lid_emissivity: 0.3 };
        let mut st = PotState { temp_k: 330.0, water_kg: 20.0, solids_j_k: 5_000.0 };
        let t0 = st.temp_k;
        let heat = 15_000.0;
        let s = step_liquid(&mut st, heat, top, 295.15, 0.5, 101_325.0, 1.0).expect("step");
        let water_left = st.water_kg;
        let before = PotLoad::new(101_325.0, water_left, 1.0, 5_000.0, t0).expect("load");
        let sensible = before.enthalpy_j(st.temp_k).expect("h");
        let latent = s.evaporated_kg * latent_j_kg(t0).expect("latent");
        let residual = heat - s.top_w - latent - sensible;
        assert!(residual.abs() < 1e-6 * heat, "residual {residual} J");
    }
}

//! Boundary fluxes for the actual open doors in the commissary.

use fs_airflow::opening::{DoorwaySpec, MoistAirState, solve_gosney_olama_infiltration};

/// Return air density inside the room (kg/m³), exchange mass flow (kg/s),
/// sensible heat, latent heat, frost-fusion load (W), and incoming moisture (kg/s).
/// Positive terms enter the enclosure. An invalid boundary condition is an error.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
#[allow(clippy::too_many_arguments)]
pub fn kitchen_door_exchange(
    width_m: f64,
    height_m: f64,
    open_fraction: f64,
    curtain_transmission: f64,
    pressure_pa: f64,
    ambient_k: f64,
    ambient_rh: f64,
    enclosure_k: f64,
    enclosure_rh: f64,
) -> Result<Vec<f64>, String> {
    let door = DoorwaySpec::gosney_olama(width_m, height_m)
        .with_open_fraction(open_fraction)
        .with_curtain_transmission(curtain_transmission)
        .with_barometric_pressure_pa(pressure_pa);
    let flux = solve_gosney_olama_infiltration(
        door,
        MoistAirState::new(ambient_k, ambient_rh),
        MoistAirState::new(enclosure_k, enclosure_rh),
    )
    .map_err(|error| error.to_string())?;
    Ok(vec![
        flux.enclosure.density_kg_m3,
        flux.mass_flow_in_kg_s,
        flux.sensible_infiltration_power_w,
        flux.latent_infiltration_power_w,
        flux.frost_fusion_power_w,
        flux.moisture_infiltration_kg_s,
    ])
}

#[cfg(test)]
mod tests {
    use super::kitchen_door_exchange;

    #[test]
    fn door_flux_tracks_clear_area_temperature_and_ice_phase() {
        let exchange = |open, temp| {
            kitchen_door_exchange(1.067, 2.08, open, 0.15, 101325.0, 295.15, 0.48, temp, 0.85)
        };
        let shut = exchange(0.0, 255.15).unwrap();
        let half = exchange(0.5, 255.15).unwrap();
        let full = exchange(1.0, 255.15).unwrap();
        assert!(shut[0] > 1.0);
        assert_eq!(&shut[1..], &[0.0; 5]);
        for index in 1..full.len() {
            assert!(full[index] > 0.0);
            assert!((half[index] - 0.5 * full[index]).abs() < 1e-8);
        }
        assert_eq!(exchange(1.0, 276.15).unwrap()[4], 0.0);
        assert!(exchange(1.0, 325.15).unwrap()[2] < 0.0);
        assert!(exchange(f64::NAN, 255.15).is_err());
    }
}

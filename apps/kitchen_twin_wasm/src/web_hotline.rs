//! The browser's handle on the hot-line twins: holding cabinets, the gas griddle, the tilt skillet,
//! the kettle, the gas fryer, the dishwasher and the microwave. Each `add_*` returns an index; each
//! `step_*` returns a flat array whose fields its doc names, in order.

use wasm_bindgen::prelude::*;

use crate::cabinet::{Cabinet, placed_cabinet_spec};
use crate::dish::{DishSpec, Dishwasher};
use crate::fryer::GasFryer;
use crate::griddle::{GAS_GRIDDLE_ZONES, GasGriddle};
use crate::hob::PotState;
use crate::kettle::{Kettle, KettleSpec};
use crate::microwave::Microwave;
use crate::skillet::{SKILLET_ZONES, TiltSkillet};
use crate::web::KitchenTwin;

fn js(e: String) -> JsError {
    JsError::new(&e)
}

fn pick<'a, T>(v: &'a mut [T], i: u32, what: &str) -> Result<&'a mut T, JsError> {
    v.get_mut(i as usize).ok_or_else(|| JsError::new(&format!("no {what} {i}")))
}

#[wasm_bindgen]
impl KitchenTwin {
    /// An installed holding cabinet of exterior `w x d x h` [m] and element `rated_w`, cold.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    #[allow(clippy::too_many_arguments)]
    pub fn add_cabinet(&mut self, rated_w: f64, w_m: f64, d_m: f64, h_m: f64, setpoint_k: f64, room_k: f64, room_rh: f64, p_pa: f64) -> Result<usize, JsError> {
        let spec = placed_cabinet_spec([w_m, d_m, h_m], rated_w, setpoint_k).map_err(js)?;
        self.cabinets.push(Cabinet::new(&spec, room_k, room_rh, p_pa).map_err(js)?);
        Ok(self.cabinets.len() - 1)
    }

    /// Step cabinet `i`, its door open by `door_open` (0..1). Returns `[inside_k, element_w,
    /// envelope_w, door_w, skin_k, rh]`.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn step_cabinet(&mut self, i: u32, dt_s: f64, setpoint_k: f64, room_k: f64, room_rh: f64, door_open: f64) -> Result<Vec<f64>, JsError> {
        let c = pick(&mut self.cabinets, i, "cabinet")?;
        let s = c.step(dt_s, setpoint_k, room_k, room_rh, door_open).map_err(js)?;
        Ok(vec![s.inside_k, s.element_w, s.envelope_w, s.door_w, s.skin_k, s.rh])
    }

    /// The installed gas griddle, cold, its four burners solved at plate temperature `setpoint_k`.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn add_gas_griddle(&mut self, rated_w: f64, setpoint_k: f64, room_k: f64, p_pa: f64) -> Result<usize, JsError> {
        self.griddles.push(GasGriddle::new(rated_w, setpoint_k, room_k, p_pa).map_err(js)?);
        Ok(self.griddles.len() - 1)
    }

    /// Step griddle `i` with `food_w` (heat into food) and `covered` (fraction food covers) for each of
    /// its four zones. Returns `[surface_k zone 0..3, zones_firing, gas_w, plate_w, flue_w, food_w,
    /// surface_loss_w]`.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn step_gas_griddle(&mut self, i: u32, dt_s: f64, setpoint_k: f64, room_k: f64, food_w: &[f64], covered: &[f64]) -> Result<Vec<f64>, JsError> {
        let g = pick(&mut self.griddles, i, "griddle")?;
        let s = g.step(dt_s, setpoint_k, room_k, food_w, covered).map_err(js)?;
        let mut out: Vec<f64> = (0..GAS_GRIDDLE_ZONES).map(|z| g.zone_surface_k(z)).collect();
        out.extend([s.zones_firing, s.gas_w, s.plate_w, s.flue_w, s.plate.food_j / dt_s, s.plate.surface_j / dt_s]);
        Ok(out)
    }

    /// The installed tilt skillet, cold.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn add_tilt_skillet(&mut self, rated_w: f64, room_k: f64, p_pa: f64) -> Result<usize, JsError> {
        self.skillets.push(TiltSkillet::new(rated_w, room_k, p_pa).map_err(js)?);
        Ok(self.skillets.len() - 1)
    }

    /// Step skillet `i` holding contents of `water_kg` and solids of `solids_j_k` at `temp_k`.
    /// Returns `[temp_k, water_kg, contents_w, element_w, surface_k zone 0..2, evaporated_kg,
    /// boiled_kg, top_room_w]`.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    #[allow(clippy::too_many_arguments)]
    pub fn step_tilt_skillet(&mut self, i: u32, dt_s: f64, setpoint_k: f64, temp_k: f64, water_kg: f64, solids_j_k: f64, lidded: bool, room_k: f64, room_rh: f64) -> Result<Vec<f64>, JsError> {
        let sk = pick(&mut self.skillets, i, "skillet")?;
        let mut c = PotState { temp_k, water_kg, solids_j_k };
        let s = sk.step(dt_s, setpoint_k, &mut c, lidded, room_k, room_rh).map_err(js)?;
        let mut out = vec![c.temp_k, c.water_kg, s.contents_w, s.plate.element_j / dt_s];
        out.extend((0..SKILLET_ZONES).map(|z| sk.zone_surface_k(z)));
        out.extend([s.top.evaporated_kg, s.top.boiled_kg, s.top.room_w]);
        Ok(out)
    }

    /// The installed steam-jacketed kettle of `element_w` and capacity `capacity_m3`, cold.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn add_kettle(&mut self, element_w: f64, capacity_m3: f64, room_k: f64, p_pa: f64) -> Result<usize, JsError> {
        self.kettles.push(Kettle::new(KettleSpec::forty_gallon(element_w, capacity_m3), room_k, p_pa).map_err(js)?);
        Ok(self.kettles.len() - 1)
    }

    /// Step kettle `i`, its dial holding the jacket at `jacket_set_k`, holding a product of `water_kg`
    /// and solids of `solids_j_k` at `temp_k`. Returns `[temp_k, water_kg, jacket_k, jacket_gauge_pa,
    /// element_w, product_w, jacket_loss_w, evaporated_kg, boiled_kg, cutoff (1/0)]`.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    #[allow(clippy::too_many_arguments)]
    pub fn step_kettle(&mut self, i: u32, dt_s: f64, jacket_set_k: f64, temp_k: f64, water_kg: f64, solids_j_k: f64, lidded: bool, room_k: f64, room_rh: f64) -> Result<Vec<f64>, JsError> {
        let k = pick(&mut self.kettles, i, "kettle")?;
        let mut p = PotState { temp_k, water_kg, solids_j_k };
        let s = k.step(dt_s, jacket_set_k, &mut p, lidded, room_k, room_rh).map_err(js)?;
        Ok(vec![
            p.temp_k,
            p.water_kg,
            s.jacket_k,
            s.jacket_gauge_pa,
            s.element_w,
            s.product_w,
            s.jacket_loss_w,
            s.top.evaporated_kg,
            s.top.boiled_kg,
            if s.cutoff { 1.0 } else { 0.0 },
        ])
    }

    /// The installed twin-vat gas fryer, both vats cold and on.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn add_gas_fryer(&mut self, rated_w: f64, setpoint_k: f64, room_k: f64, p_pa: f64) -> Result<usize, JsError> {
        self.fryers.push(GasFryer::new(rated_w, setpoint_k, room_k, p_pa).map_err(js)?);
        Ok(self.fryers.len() - 1)
    }

    /// `[flame_k, efficiency_hhv]` of fryer `i`'s burners.
    ///
    /// # Errors
    /// No such fryer.
    pub fn fryer_gas_side(&mut self, i: u32) -> Result<Vec<f64>, JsError> {
        let f = pick(&mut self.fryers, i, "fryer")?;
        Ok(vec![f.gas.flame_k, f.gas.efficiency_hhv])
    }

    /// Drop `mass_kg` of frozen fries into basket `basket` of vat `vat` of fryer `i`.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn fryer_drop_fries(&mut self, i: u32, vat: u32, basket: u32, mass_kg: f64) -> Result<(), JsError> {
        pick(&mut self.fryers, i, "fryer")?.drop_fries(vat as usize, basket as usize, mass_kg).map_err(js)
    }

    /// Switch vat `vat` of fryer `i` on or off.
    ///
    /// # Errors
    /// No such fryer.
    pub fn fryer_switch(&mut self, i: u32, vat: u32, on: bool) -> Result<(), JsError> {
        pick(&mut self.fryers, i, "fryer")?.switch(vat as usize, on);
        Ok(())
    }

    /// Step fryer `i`. Returns `[oil_k vat 0, oil_k vat 1, gas_w, oil_w, flue_w, tripped 0, tripped 1,
    /// lifted, lifted_core_k, lifted_water_loss]`.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn step_gas_fryer(&mut self, i: u32, dt_s: f64, setpoint_k: f64) -> Result<Vec<f64>, JsError> {
        let s = pick(&mut self.fryers, i, "fryer")?.step(dt_s, setpoint_k).map_err(js)?;
        let b = |x: bool| if x { 1.0 } else { 0.0 };
        Ok(vec![
            s.oil_k[0],
            s.oil_k[1],
            s.gas_w,
            s.oil_w,
            s.flue_w,
            b(s.tripped[0]),
            b(s.tripped[1]),
            s.lifted as f64,
            s.lifted_core_k,
            s.lifted_water_loss,
        ])
    }

    /// The installed conveyor dishwasher of `machine_w` with its `booster_w` rinse booster, filled from
    /// the hot-water supply.
    pub fn add_dishwasher(&mut self, machine_w: f64, booster_w: f64, p_pa: f64) -> usize {
        self.dishwashers.push(Dishwasher::new(DishSpec::commissary(machine_w, booster_w), p_pa));
        self.dishwashers.len() - 1
    }

    /// Step dishwasher `i` at `racks_per_hour` (0 idle). Returns `[tank_k, booster_k, tank_heater_w,
    /// booster_heater_w, motors_w, water_kg_s, vapour_kg_s, ware_w, room_w]`.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn step_dishwasher(&mut self, i: u32, dt_s: f64, racks_per_hour: f64, ware_in_k: f64, room_k: f64, room_rh: f64) -> Result<Vec<f64>, JsError> {
        let s = pick(&mut self.dishwashers, i, "dishwasher")?.step(dt_s, racks_per_hour, ware_in_k, room_k, room_rh).map_err(js)?;
        Ok(vec![s.tank_k, s.booster_k, s.tank_heater_w, s.booster_heater_w, s.motors_w, s.water_kg_s, s.vapour_kg_s, s.ware_w, s.room_w])
    }

    /// A microwave holding a dish of `mass_kg` of `food` (a FrankenSim food card id) at `t0_k` on a
    /// `dish_l_m x dish_w_m` dish.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    #[allow(clippy::too_many_arguments)]
    pub fn add_microwave(&mut self, food: &str, mass_kg: f64, t0_k: f64, dish_l_m: f64, dish_w_m: f64, p_pa: f64) -> Result<usize, JsError> {
        self.microwaves.push(Microwave::new(food, mass_kg, t0_k, dish_l_m, dish_w_m, p_pa).map_err(js)?);
        Ok(self.microwaves.len() - 1)
    }

    /// Step microwave `i` at power `level` (0..1), its door open or shut. Returns `[mean_k, coldest_k,
    /// hottest_k, surface_k, absorbed_w, electric_w, reflected, penetration_m, edge_refusal (1/0),
    /// water_kg]`.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn step_microwave(&mut self, i: u32, dt_s: f64, level: f64, door_open: bool, room_k: f64, room_rh: f64) -> Result<Vec<f64>, JsError> {
        let s = pick(&mut self.microwaves, i, "microwave")?.step(dt_s, level, door_open, room_k, room_rh).map_err(js)?;
        Ok(vec![
            s.mean_k,
            s.coldest_k,
            s.hottest_k,
            s.surface_k,
            s.absorbed_w,
            s.electric_w,
            s.reflected,
            s.penetration_m,
            if s.edge_refusal { 1.0 } else { 0.0 },
            s.water_kg,
        ])
    }
}

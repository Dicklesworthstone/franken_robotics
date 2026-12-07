//! The browser's handle on the twins.

use wasm_bindgen::prelude::*;

use crate::combi::{Combi, measured_combi_spec, placed_combi_spec};
use crate::hob::{Burner, PotShape, PotState, step_pot};

/// Values [`KitchenTwin::step_pot`] returns, in order.
pub const POT_FIELDS: [&str; 11] = [
    "temp_k",
    "water_kg",
    "gas_w",
    "pot_w",
    "loss_w",
    "room_w",
    "radiant_w",
    "plume_w",
    "vapour_kg_s",
    "boiled_kg",
    "boiling_k",
];

/// Values [`KitchenTwin::step_combi`] returns, in order.
pub const COMBI_FIELDS: [&str; 12] = [
    "cavity_k",
    "saturation_k",
    "electric_w",
    "wall_w",
    "food_w",
    "pans_w",
    "door_w",
    "steam_out_w",
    "water_in_kg",
    "vented_kg",
    "leaked_kg",
    "drained_kg",
];

/// The kitchen's appliance twins. Burners are built once per placed burner; pots are stepped
/// statelessly, because the kitchen owns what is in them. Each combination oven keeps its own state.
#[wasm_bindgen]
pub struct KitchenTwin {
    burners: Vec<Burner>,
    combis: Vec<Combi>,
    pub(crate) cabinets: Vec<crate::cabinet::Cabinet>,
    pub(crate) griddles: Vec<crate::griddle::GasGriddle>,
    pub(crate) skillets: Vec<crate::skillet::TiltSkillet>,
    pub(crate) kettles: Vec<crate::kettle::Kettle>,
    pub(crate) fryers: Vec<crate::fryer::GasFryer>,
    pub(crate) dishwashers: Vec<crate::dish::Dishwasher>,
    pub(crate) microwaves: Vec<crate::microwave::Microwave>,
}

#[wasm_bindgen]
impl KitchenTwin {
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new() -> Self {
        Self {
            burners: Vec::new(),
            combis: Vec::new(),
            cabinets: Vec::new(),
            griddles: Vec::new(),
            skillets: Vec::new(),
            kettles: Vec::new(),
            fryers: Vec::new(),
            dishwashers: Vec::new(),
            microwaves: Vec::new(),
        }
    }

    /// The field names of [`Self::step_pot`]'s result, in order.
    #[must_use]
    pub fn pot_fields() -> Vec<String> {
        POT_FIELDS.iter().map(|s| (*s).to_owned()).collect()
    }

    /// One open-top gas burner of full input `input_hhv_w` (higher heating value) and standing pilot
    /// `pilot_hhv_w`, sized for a pot of diameter `pot_diameter_m`, in a room at `room_k` and site
    /// pressure `p_pa`. Returns the burner's index.
    ///
    /// # Errors
    /// FrankenSim's refusal of the burner, as the message.
    pub fn add_burner(
        &mut self,
        input_hhv_w: f64,
        pilot_hhv_w: f64,
        pot_diameter_m: f64,
        room_k: f64,
        p_pa: f64,
    ) -> Result<usize, JsError> {
        let b = Burner::new(input_hhv_w, pilot_hhv_w, pot_diameter_m, room_k, p_pa)
            .map_err(|e| JsError::new(&e))?;
        self.burners.push(b);
        Ok(self.burners.len() - 1)
    }

    /// One step of `dt_s` (at most 60 s) of a lidded pot holding `water_kg` of water and solids
    /// (steel and food) of heat capacity `solids_j_k`, at `temp_k`, in a room at `room_k`. With
    /// `burner` given it sits on that burner at `setting` (0 off .. 1 full); without, it only loses
    /// heat. Returns [`POT_FIELDS`]: the new temperature and water, and the step's mean rates.
    ///
    /// # Errors
    /// FrankenSim's refusal (a bad step, setting, state or shape, the burner's operating point, or
    /// IF97), as the message.
    #[allow(clippy::too_many_arguments)]
    pub fn step_pot(
        &self,
        burner: Option<u32>,
        setting: f64,
        dt_s: f64,
        temp_k: f64,
        water_kg: f64,
        solids_j_k: f64,
        diameter_m: f64,
        height_m: f64,
        emissivity: f64,
        room_k: f64,
        p_pa: f64,
    ) -> Result<Vec<f64>, JsError> {
        let on = match burner {
            Some(i) => Some((
                self.burners
                    .get(i as usize)
                    .ok_or_else(|| JsError::new(&format!("no burner {i}")))?,
                setting,
            )),
            None => None,
        };
        let mut state = PotState {
            temp_k,
            water_kg,
            solids_j_k,
        };
        let shape = PotShape {
            diameter_m,
            height_m,
            emissivity,
        };
        let s = step_pot(on, shape, &mut state, room_k, p_pa, dt_s).map_err(|e| JsError::new(&e))?;
        Ok(vec![
            state.temp_k,
            state.water_kg,
            s.gas_w,
            s.pot_w,
            s.loss_w,
            s.room_w,
            s.radiant_w,
            s.plume_w,
            s.vapour_kg_s,
            s.boiled_kg,
            s.boiling_k,
        ])
    }

    /// The field names of [`Self::step_combi`]'s result, in order.
    #[must_use]
    pub fn combi_fields() -> Vec<String> {
        COMBI_FIELDS.iter().map(|s| (*s).to_owned()).collect()
    }

    /// A combination oven, cold, at room temperature `room_k` and site pressure `p_pa`: FrankenSim's
    /// oven model fitted to the measured ASTM F2861 22.4 kW twelve-pan combi, its steam generator fed
    /// with supply water at `water_in_k`. Returns the oven's index.
    ///
    /// # Errors
    /// FrankenSim's refusal of the fit, room or pressure, as the message.
    pub fn add_combi(&mut self, water_in_k: f64, room_k: f64, p_pa: f64) -> Result<usize, JsError> {
        let spec = measured_combi_spec(water_in_k).map_err(|e| JsError::new(&e))?;
        self.combis.push(Combi::new(&spec, room_k, p_pa).map_err(|e| JsError::new(&e))?);
        Ok(self.combis.len() - 1)
    }

    /// An installed combination oven of total rating `rated_w` and cavity `cavity_*_m`, cold, scaled
    /// from the measured F2861 combi as `combi::placed_combi_spec` documents (the rating and cavity
    /// known; the element and generator shares, wall, cavity capacity and steam leak estimated).
    /// Returns the oven's index.
    ///
    /// # Errors
    /// FrankenSim's refusal of the fit, rating, cavity, room or pressure, as the message.
    #[allow(clippy::too_many_arguments)]
    pub fn add_placed_combi(
        &mut self,
        rated_w: f64,
        cavity_w_m: f64,
        cavity_d_m: f64,
        cavity_h_m: f64,
        water_in_k: f64,
        room_k: f64,
        p_pa: f64,
    ) -> Result<usize, JsError> {
        let spec = placed_combi_spec(rated_w, [cavity_w_m, cavity_d_m, cavity_h_m], water_in_k)
            .map_err(|e| JsError::new(&e))?;
        self.combis.push(Combi::new(&spec, room_k, p_pa).map_err(|e| JsError::new(&e))?);
        Ok(self.combis.len() - 1)
    }

    /// `[food_h_w_m2_k, cavity width, depth, height (m), element_w]` of combi `i`, for the food's heat.
    ///
    /// # Errors
    /// No such oven.
    pub fn combi_spec(&self, i: u32) -> Result<Vec<f64>, JsError> {
        let c = self.combis.get(i as usize).ok_or_else(|| JsError::new(&format!("no combi {i}")))?;
        let s = c.spec();
        Ok(vec![s.food_h_w_m2_k, s.cavity_m[0], s.cavity_m[1], s.cavity_m[2], s.element_w])
    }

    /// Step combi `i` by `dt_s` (at most 60 s) in steam (`steam`) or convection mode at `setpoint_k`.
    /// The kitchen gives the heat the cavity gave the food over the step and the steam that condensed
    /// on it, the heat into the pans, and the heat that left through the open door. While `door_open`
    /// the interlock holds the elements and generator off. Returns [`COMBI_FIELDS`]: the cavity
    /// temperature after the step, and the step's mean rates and masses.
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    #[allow(clippy::too_many_arguments)]
    pub fn step_combi(
        &mut self,
        i: u32,
        steam: bool,
        dt_s: f64,
        setpoint_k: f64,
        room_k: f64,
        food_heat_j: f64,
        food_condensed_kg: f64,
        pans_j: f64,
        door_j: f64,
        door_open: bool,
    ) -> Result<Vec<f64>, JsError> {
        let c = self.combis.get_mut(i as usize).ok_or_else(|| JsError::new(&format!("no combi {i}")))?;
        let s = c
            .step(steam, dt_s, setpoint_k, room_k, food_heat_j, food_condensed_kg, pans_j, door_j, door_open)
            .map_err(|e| JsError::new(&e))?;
        let o = s.oven;
        Ok(vec![
            c.cavity_k(),
            c.saturation_k(),
            o.electric_j / dt_s,
            o.wall_j / dt_s,
            o.food_j / dt_s,
            o.pans_j / dt_s,
            s.door_j / dt_s,
            o.steam_out_j / dt_s,
            o.water_in_kg,
            o.vented_kg,
            o.leaked_kg,
            o.drained_kg,
        ])
    }

    /// Full input of burner `i`, higher heating value [W].
    ///
    /// # Errors
    /// No such burner.
    pub fn burner_input_w(&self, i: u32) -> Result<f64, JsError> {
        self.burners
            .get(i as usize)
            .map(Burner::input_hhv_w)
            .ok_or_else(|| JsError::new(&format!("no burner {i}")))
    }
}

impl Default for KitchenTwin {
    fn default() -> Self {
        Self::new()
    }
}

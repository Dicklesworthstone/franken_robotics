//! The browser's handle on the twins.

use wasm_bindgen::prelude::*;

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

/// The kitchen's appliance twins. Burners are built once per placed burner; pots are stepped
/// statelessly, because the kitchen owns what is in them.
#[wasm_bindgen]
pub struct KitchenTwin {
    burners: Vec<Burner>,
}

#[wasm_bindgen]
impl KitchenTwin {
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new() -> Self {
        Self { burners: Vec::new() }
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

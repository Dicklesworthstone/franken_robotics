//! The browser's handle on the cold-chain twins.

use wasm_bindgen::prelude::*;

use crate::chiller::{BlastChiller, coil_20pan, commissary_15pan};
use crate::ice::{IceMachine, commissary_cuber};
use crate::rooms::{ColdInputs, ColdRoom, commissary_rooms, resolve};

/// Values [`ColdTwin::step_room`] returns, in order.
pub const ROOM_FIELDS: [&str; 18] = [
    "air_k", "stock_core_min_k", "stock_core_max_k", "evaporator_w", "capacity_w", "compressor_on",
    "electric_w", "door_sensible_w", "door_latent_w", "door_frost_w", "envelope_w", "stock_w",
    "frost_kg", "defrost", "warm_alarm", "door_alarm", "time_of_day_s", "door_w",
];
/// Values [`ColdTwin::room_books`] returns, in order.
pub const BOOK_FIELDS: [&str; 7] =
    ["gained_j", "removed_j", "to_stock_j", "stock_matter_j", "electric_j", "closure", "air0_k"];
/// Values [`ColdTwin::step_ice`] returns, in order.
pub const ICE_FIELDS: [&str; 9] = [
    "harvest_kg_s", "ice_kg", "running", "compressor_w", "electric_w", "rejected_w", "water_kg_s",
    "melt_kg_s", "bin_full",
];
/// Values [`ColdTwin::step_chiller`] returns, in order.
pub const CHILLER_FIELDS: [&str; 7] = ["air_k", "coil_w", "capacity_w", "cop", "electric_w", "door_w", "clamped"];

fn b(x: bool) -> f64 {
    if x { 1.0 } else { 0.0 }
}
fn opt(x: f64) -> Option<f64> {
    x.is_finite().then_some(x)
}

/// The kitchen's cold chain: the walk-in cooler and freezer, a reach-in refrigerator and freezer,
/// the ice machine and the blast chiller.
#[wasm_bindgen]
pub struct ColdTwin {
    rooms: Vec<ColdRoom>,
    ice: IceMachine,
    chiller: BlastChiller,
}

#[wasm_bindgen]
impl ColdTwin {
    /// Every cold fixture at its set point at `time_of_day_s`, the rooms' stock in them when
    /// `with_stock`, `ice_kg` in the ice bin.
    ///
    /// # Errors
    /// FrankenSim's refusal of a room, cycle or food body, as the message.
    #[wasm_bindgen(constructor)]
    pub fn new(with_stock: bool, time_of_day_s: f64, ice_kg: f64) -> Result<ColdTwin, JsError> {
        let resolved = resolve(commissary_rooms()).map_err(|e| JsError::new(&e))?;
        let kitchen = resolved.first().map(|r| r.kitchen).ok_or_else(|| JsError::new("no rooms"))?;
        let rooms = resolved
            .into_iter()
            .map(|r| ColdRoom::new(r, with_stock, time_of_day_s))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| JsError::new(&e))?;
        Ok(Self {
            rooms,
            ice: IceMachine::new(commissary_cuber(), ice_kg).map_err(|e| JsError::new(&e))?,
            chiller: BlastChiller::new(commissary_15pan(), coil_20pan().map_err(|e| JsError::new(&e))?, kitchen),
        })
    }

    #[must_use]
    pub fn room_fields() -> Vec<String> {
        ROOM_FIELDS.iter().map(|s| (*s).to_owned()).collect()
    }
    #[must_use]
    pub fn ice_fields() -> Vec<String> {
        ICE_FIELDS.iter().map(|s| (*s).to_owned()).collect()
    }
    #[must_use]
    pub fn book_fields() -> Vec<String> {
        BOOK_FIELDS.iter().map(|s| (*s).to_owned()).collect()
    }
    #[must_use]
    pub fn chiller_fields() -> Vec<String> {
        CHILLER_FIELDS.iter().map(|s| (*s).to_owned()).collect()
    }

    /// The rooms' fixture ids, in index order.
    #[must_use]
    pub fn room_fixtures(&self) -> Vec<String> {
        self.rooms.iter().map(|r| r.spec.fixture_id.to_owned()).collect()
    }

    /// `[setpoint_k, hold_limit_k, band_k, door_leaves, door_width_m, door_height_m, c_j_k,
    /// ua_kitchen_w_k, ua_slab_w_k]` of room `i`.
    ///
    /// # Errors
    /// No such room.
    pub fn room_spec(&self, i: u32) -> Result<Vec<f64>, JsError> {
        let r = self.rooms.get(i as usize).ok_or_else(|| JsError::new(&format!("no cold room {i}")))?;
        let p = r.physics();
        let d = r.spec.door;
        Ok(vec![p.setpoint_k, p.hold_limit_k, p.band_k, d.leaves, d.width_m, d.height_m, p.c_j_k, p.ua_kitchen_w_k, p.ua_slab_w_k])
    }

    /// Step room `i` by `dt_s` (at most 60 s). `door_fraction`: 0 shut .. 1 one leaf open (up to its
    /// leaves); `food_w`: heat the crew's food puts into the air; `condenser_k`, `setpoint_k`: NaN for
    /// the kitchen air and the room's own; `defrost`: -1 the schedule, 0 forced off, 1 forced on.
    /// Returns [`ROOM_FIELDS`].
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    #[allow(clippy::too_many_arguments)]
    pub fn step_room(
        &mut self,
        i: u32,
        dt_s: f64,
        door_fraction: f64,
        food_w: f64,
        condenser_k: f64,
        setpoint_k: f64,
        compressor_enabled: bool,
        defrost: i32,
    ) -> Result<Vec<f64>, JsError> {
        let r = self.rooms.get_mut(i as usize).ok_or_else(|| JsError::new(&format!("no cold room {i}")))?;
        let s = r
            .step(ColdInputs {
                dt_s,
                door_fraction,
                food_w,
                condenser_k: opt(condenser_k),
                setpoint_k: opt(setpoint_k),
                compressor_enabled,
                defrost: match defrost {
                    0 => Some(false),
                    1 => Some(true),
                    _ => None,
                },
            })
            .map_err(|e| JsError::new(&e))?;
        Ok(vec![
            s.air_k, s.stock_core_min_k, s.stock_core_max_k, s.evaporator_w, s.capacity_w, s.compressor_on,
            s.electric_w, s.door_sensible_w, s.door_latent_w, s.door_frost_w, s.envelope_w, s.stock_w,
            s.frost_kg, b(s.defrost), b(s.warm_alarm), b(s.door_alarm), r.time_of_day_s, s.door_w,
        ])
    }

    /// Room `i`'s books since it was built, [`BOOK_FIELDS`]: heat the air gained from outside (envelope,
    /// door, fans, defrost heat and the crew's food) and the evaporator removed, heat given to the
    /// stock and the stock's moisture enthalpy [J], electricity [J], the first-law closure (relative)
    /// and the air's starting temperature [K].
    ///
    /// # Errors
    /// No such room.
    pub fn room_books(&self, i: u32) -> Result<Vec<f64>, JsError> {
        let r = self.rooms.get(i as usize).ok_or_else(|| JsError::new(&format!("no cold room {i}")))?;
        Ok(vec![r.gained_j, r.removed_j, r.to_stock_j, r.stock_matter_j, r.electric_j, r.closure(), r.air0_k()])
    }

    /// Step the ice machine by `dt_s` at condenser air `air_k` and inlet water `water_k`, the crew
    /// scooping `scoop_kg`, switched `on`. Returns [`ICE_FIELDS`].
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn step_ice(&mut self, dt_s: f64, air_k: f64, water_k: f64, scoop_kg: f64, on: bool) -> Result<Vec<f64>, JsError> {
        let s = self.ice.step(dt_s, air_k, water_k, scoop_kg, on).map_err(|e| JsError::new(&e))?;
        Ok(vec![s.harvest_kg_s, s.ice_kg, b(s.running), s.compressor_w, s.electric_w, s.rejected_w, s.water_kg_s, s.melt_kg_s, b(s.bin_full)])
    }

    /// Step the blast chiller by `dt_s` (at most 60 s), the door at `door_fraction`, the food giving
    /// `food_w` to the air, at `setpoint_k` (NaN: hard chill), the coil `on`. Returns
    /// [`CHILLER_FIELDS`].
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn step_chiller(&mut self, dt_s: f64, door_fraction: f64, food_w: f64, setpoint_k: f64, on: bool) -> Result<Vec<f64>, JsError> {
        let s = self.chiller.step(dt_s, door_fraction, food_w, opt(setpoint_k), on).map_err(|e| JsError::new(&e))?;
        Ok(vec![s.air_k, s.coil_w, s.capacity_w, s.cop, s.electric_w, s.door_w, b(s.clamped)])
    }
}

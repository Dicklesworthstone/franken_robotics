//! The browser's handle on the prep twins.

use wasm_bindgen::prelude::*;

use crate::foods::Food;
use crate::mixer::{Controls, Mixer};
use crate::processor::Processor;
use crate::scale::Scale;
use crate::slicer::Slicer;

fn js(e: String) -> JsError {
    JsError::new(&e)
}

fn flag(b: bool) -> f64 {
    if b { 1.0 } else { 0.0 }
}

/// Values [`PrepTwin::step_slicer`] returns, in order.
pub const SLICER_FIELDS: [&str; 22] = [
    "motor_rpm", "knife_rpm", "knife_angle_rad", "electric_w", "line_current_a", "motor_c", "carriage",
    "cutting", "edge_radius_um", "tripped", "stalled", "copper_heat_w", "knife_work_w", "slabs", "sliced_kg",
    "slab_mass_kg", "slab_warming_k", "push_force_n", "slice_force_n", "fat_smearing", "blunt_crushing",
    "bruised_moisture_kg",
];
/// Values [`PrepTwin::step_processor`] returns, in order.
pub const PROCESSOR_FIELDS: [&str; 16] = [
    "blade_rpm", "blade_angle_rad", "electric_w", "line_current_a", "motor_c", "shaft_w", "batch_kg", "batch_c",
    "d50_mm", "d32_mm", "pieces", "fracture_j", "overheated", "tripped", "stalled", "loaded",
];
/// Values [`PrepTwin::step_mixer`] returns, in order.
pub const MIXER_FIELDS: [&str; 18] = [
    "hook_rpm", "hook_angle_rad", "orbit_angle_rad", "motor_rpm", "motor_torque_nm", "hook_w", "electric_w",
    "line_current_a", "motor_c", "dough_kg", "dough_c", "dough_rise_k", "specific_work_kj_kg", "development",
    "consistency_pa_sn", "tripped", "stalled", "interlocked",
];
/// Values [`PrepTwin::step_scale`] returns, in order.
pub const SCALE_FIELDS: [&str; 7] =
    ["shown_kg", "true_kg", "filtered_kg", "stable", "overload", "deflection_mm", "electric_w"];

fn names(fields: &[&str]) -> Vec<String> {
    fields.iter().map(|s| (*s).to_owned()).collect()
}

/// The kitchen's prep equipment twins, each created once for a placed fixture and stepped as the kitchen
/// runs.
#[wasm_bindgen]
pub struct PrepTwin {
    slicers: Vec<Slicer>,
    processors: Vec<Processor>,
    mixers: Vec<Mixer>,
    scales: Vec<Scale>,
}

#[wasm_bindgen]
impl PrepTwin {
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new() -> Self {
        Self { slicers: Vec::new(), processors: Vec::new(), mixers: Vec::new(), scales: Vec::new() }
    }

    #[must_use]
    pub fn slicer_fields() -> Vec<String> {
        names(&SLICER_FIELDS)
    }
    #[must_use]
    pub fn processor_fields() -> Vec<String> {
        names(&PROCESSOR_FIELDS)
    }
    #[must_use]
    pub fn mixer_fields() -> Vec<String> {
        names(&MIXER_FIELDS)
    }
    #[must_use]
    pub fn scale_fields() -> Vec<String> {
        names(&SCALE_FIELDS)
    }

    /// A rotary slicer at rest in a room at `room_c`. Returns its index.
    ///
    /// # Errors
    /// The motor does not build.
    pub fn add_slicer(&mut self, room_c: f64) -> Result<usize, JsError> {
        self.slicers.push(Slicer::new(room_c).map_err(js)?);
        Ok(self.slicers.len() - 1)
    }

    /// Switch slicer `i`'s knife.
    ///
    /// # Errors
    /// No such slicer.
    pub fn slicer_switch(&mut self, i: usize, on: bool) -> Result<(), JsError> {
        self.slicer(i)?.switch(on);
        Ok(())
    }

    /// Push slicer `i`'s carriage through a pass (see `Slicer::start_pass`); `food` is a food code.
    ///
    /// # Errors
    /// FrankenSim's refusal or the slicer's, as the message.
    #[allow(clippy::too_many_arguments)]
    pub fn slicer_pass(
        &mut self,
        i: usize,
        food: u32,
        temp_c: f64,
        width_m: f64,
        height_m: f64,
        thickness_m: f64,
        carriage_m_s: f64,
    ) -> Result<(), JsError> {
        let food = Food::from_code(food).map_err(js)?;
        self.slicer(i)?
            .start_pass(food, temp_c, width_m, height_m, thickness_m, carriage_m_s)
            .map_err(js)?;
        Ok(())
    }

    /// Advance slicer `i` by `dt_s`. Returns [`SLICER_FIELDS`].
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn step_slicer(&mut self, i: usize, dt_s: f64) -> Result<Vec<f64>, JsError> {
        let s = self.slicer(i)?;
        let st = s.step(dt_s).map_err(js)?;
        let r = s.last;
        Ok(vec![
            st.motor_rpm, st.knife_rpm, st.knife_angle_rad, st.electric_w, st.line_current_a, st.motor_c, st.carriage,
            flag(st.cutting), st.edge_radius_um, flag(st.tripped), flag(st.stalled), st.copper_heat_w, st.knife_work_w,
            s.slabs as f64, s.sliced_kg, r.slab_mass_kg, r.slab_warming_k, r.push_force_n, r.slice_force_n,
            flag(r.fat_smearing), flag(r.blunt_crushing), r.bruised_moisture_kg,
        ])
    }

    /// An S-blade processor at rest, its bowl empty, in a room at `room_c`. Returns its index.
    ///
    /// # Errors
    /// The motor does not build.
    pub fn add_processor(&mut self, room_c: f64) -> Result<usize, JsError> {
        self.processors.push(Processor::new(room_c).map_err(js)?);
        Ok(self.processors.len() - 1)
    }

    /// Put a batch into processor `i`'s bowl.
    ///
    /// # Errors
    /// The processor's or FrankenSim's refusal, as the message.
    pub fn processor_load(&mut self, i: usize, food: u32, mass_kg: f64, piece_m: f64, temp_c: f64) -> Result<(), JsError> {
        let food = Food::from_code(food).map_err(js)?;
        self.processor(i)?.load(food, mass_kg, piece_m, temp_c).map_err(js)
    }

    /// Empty processor `i`'s bowl. Returns `[food code, mass kg, temperature C]`, empty if it was empty.
    ///
    /// # Errors
    /// No such processor.
    pub fn processor_unload(&mut self, i: usize) -> Result<Vec<f64>, JsError> {
        Ok(self.processor(i)?.unload().map_or_else(Vec::new, |(f, m, t)| vec![food_code(f), m, t]))
    }

    /// Switch processor `i`.
    ///
    /// # Errors
    /// No such processor.
    pub fn processor_switch(&mut self, i: usize, on: bool) -> Result<(), JsError> {
        self.processor(i)?.switch(on);
        Ok(())
    }

    /// Advance processor `i` by `dt_s`. Returns [`PROCESSOR_FIELDS`].
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn step_processor(&mut self, i: usize, dt_s: f64) -> Result<Vec<f64>, JsError> {
        let s = self.processor(i)?.step(dt_s).map_err(js)?;
        Ok(vec![
            s.blade_rpm, s.blade_angle_rad, s.electric_w, s.line_current_a, s.motor_c, s.shaft_w, s.batch_kg, s.batch_c,
            s.d50_mm, s.d32_mm, s.pieces, s.fracture_j, flag(s.overheated), flag(s.tripped), flag(s.stalled),
            flag(s.batch_kg > 0.0),
        ])
    }

    /// A 20 qt planetary mixer at rest, its bowl empty, in a room at `room_c`. Returns its index.
    ///
    /// # Errors
    /// The motor does not build.
    pub fn add_mixer(&mut self, room_c: f64) -> Result<usize, JsError> {
        self.mixers.push(Mixer::new(room_c).map_err(js)?);
        Ok(self.mixers.len() - 1)
    }

    /// Put dough into mixer `i`'s bowl.
    ///
    /// # Errors
    /// The mixer's refusal, as the message.
    pub fn mixer_load(&mut self, i: usize, food: u32, mass_kg: f64, temp_c: f64) -> Result<(), JsError> {
        let food = Food::from_code(food).map_err(js)?;
        self.mixer(i)?.load(food, mass_kg, temp_c).map_err(js)
    }

    /// Take the dough out of mixer `i`. Returns `[food code, mass kg, temperature C]`, empty if none.
    ///
    /// # Errors
    /// No such mixer.
    pub fn mixer_unload(&mut self, i: usize) -> Result<Vec<f64>, JsError> {
        Ok(self.mixer(i)?.unload().map_or_else(Vec::new, |(f, m, t)| vec![food_code(f), m, t]))
    }

    /// Set mixer `i`'s controls: switch, speed 1-3, guard, bowl lift.
    ///
    /// # Errors
    /// A bad speed or a shift while running, as the message.
    pub fn mixer_set(&mut self, i: usize, on: bool, speed: u8, guard_closed: bool, bowl_up: bool) -> Result<(), JsError> {
        self.mixer(i)?.set(Controls { on, speed, guard_closed, bowl_up }).map_err(js)
    }

    /// Advance mixer `i` by `dt_s`. Returns [`MIXER_FIELDS`].
    ///
    /// # Errors
    /// FrankenSim's refusal, as the message.
    pub fn step_mixer(&mut self, i: usize, dt_s: f64) -> Result<Vec<f64>, JsError> {
        let s = self.mixer(i)?.step(dt_s).map_err(js)?;
        Ok(vec![
            s.hook_rpm, s.hook_angle_rad, s.orbit_angle_rad, s.motor_rpm, s.motor_torque_nm, s.hook_w, s.electric_w,
            s.line_current_a, s.motor_c, s.dough_kg, s.dough_c, s.dough_rise_k, s.specific_work_kj_kg, s.development,
            s.consistency_pa_sn, flag(s.tripped), flag(s.stalled), flag(s.interlocked),
        ])
    }

    /// A portion scale, empty. Returns its index.
    pub fn add_scale(&mut self) -> usize {
        self.scales.push(Scale::new());
        self.scales.len() - 1
    }

    /// Set `mass_kg` down on scale `i` from `drop_m`.
    ///
    /// # Errors
    /// The scale's refusal, as the message.
    pub fn scale_place(&mut self, i: usize, mass_kg: f64, drop_m: f64) -> Result<(), JsError> {
        self.scale(i)?.place(mass_kg, drop_m).map_err(js)
    }

    /// Lift `mass_kg` off scale `i`.
    ///
    /// # Errors
    /// The scale's refusal, as the message.
    pub fn scale_remove(&mut self, i: usize, mass_kg: f64) -> Result<(), JsError> {
        self.scale(i)?.remove(mass_kg).map_err(js)
    }

    /// Zero scale `i`.
    ///
    /// # Errors
    /// No such scale.
    pub fn scale_tare(&mut self, i: usize) -> Result<(), JsError> {
        self.scale(i)?.tare();
        Ok(())
    }

    /// Advance scale `i` by `dt_s`. Returns [`SCALE_FIELDS`].
    ///
    /// # Errors
    /// A bad step, as the message.
    pub fn step_scale(&mut self, i: usize, dt_s: f64) -> Result<Vec<f64>, JsError> {
        let s = self.scale(i)?.step(dt_s).map_err(js)?;
        Ok(vec![s.shown_kg, s.true_kg, s.filtered_kg, flag(s.stable), flag(s.overload), s.deflection_mm, s.electric_w])
    }

    fn slicer(&mut self, i: usize) -> Result<&mut Slicer, JsError> {
        self.slicers.get_mut(i).ok_or_else(|| JsError::new(&format!("no slicer {i}")))
    }
    fn processor(&mut self, i: usize) -> Result<&mut Processor, JsError> {
        self.processors.get_mut(i).ok_or_else(|| JsError::new(&format!("no processor {i}")))
    }
    fn mixer(&mut self, i: usize) -> Result<&mut Mixer, JsError> {
        self.mixers.get_mut(i).ok_or_else(|| JsError::new(&format!("no mixer {i}")))
    }
    fn scale(&mut self, i: usize) -> Result<&mut Scale, JsError> {
        self.scales.get_mut(i).ok_or_else(|| JsError::new(&format!("no scale {i}")))
    }
}

impl Default for PrepTwin {
    fn default() -> Self {
        Self::new()
    }
}

fn food_code(food: Food) -> f64 {
    f64::from(match food {
        Food::RawCarrot => 0,
        Food::RawOnion => 1,
        Food::RawPotato => 2,
        Food::AgedCheddar => 3,
        Food::RawBeef => 4,
        Food::CrustyBread => 5,
        Food::BreadDough60 => 10,
        Food::BreadDough70 => 11,
        Food::PizzaDough62 => 12,
    })
}

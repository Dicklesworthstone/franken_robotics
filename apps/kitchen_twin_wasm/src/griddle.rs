//! Griddle plates: FrankenSim's `Griddle` (the steel plate in cells, a thermostat per zone, the
//! cooking surface's convection and radiation, food per zone), with the class its ASTM F1275 grade
//! fits; and the commissary's gas griddle on FrankenSim's open-top gas burner.

use fs_scenario::kitchen::{JsonValue, barometric_pressure_pa};

use crate::kitchen_appliance::{
    ApplianceResult, GasHob, Griddle, GriddleSpec, GriddleStep, INCH_M, f_to_k, griddle_preheat_s,
};
use crate::record::{parse, rec_num, rec_pair, steel};

/// FrankenSim's F1275 reference: an 11 kW, 36 in electric griddle (FSTC).
pub const F1275_RECORD: &str = include_str!(
    "../../../../frankensim/data/kitchens/references/astm-f1275/f1275-electric-griddle-11kw-36in.json"
);
const STEP_S: f64 = 1.0;

/// What the report's own preheat and idle fix: the chassis conductance per cooking-surface area its
/// idle leaves after the surface's own loss, and the attached heat capacity per area that makes its
/// preheat at mean power reach the ready temperature at the measured time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GriddleClass {
    pub chassis_w_m2_k: f64,
    pub attached_j_k_m2: f64,
}

/// The class [`calibrate`] fits to [`F1275_RECORD`], pinned (a test re-runs the fit and compares).
pub const CLASS: GriddleClass = GriddleClass {
    chassis_w_m2_k: 7.074_272_946_228_421,
    attached_j_k_m2: 38_247.983_804_768_02,
};

/// The numbers of the F1275 record the plate model takes, as FrankenSim's grade reads them.
#[derive(Debug, Clone)]
pub struct Reference {
    pub plate_m: [f64; 2],
    pub thickness_m: f64,
    pub emissivity: f64,
    pub zones: usize,
    pub differential_k: f64,
    pub measured_w: f64,
    pub elevation_m: f64,
    pub preheat_room_k: f64,
    pub ready_k: f64,
    pub preheat_s: f64,
    pub preheat_j: f64,
    pub idle_room_k: f64,
    pub idle_k: f64,
    pub idle_w: f64,
}

/// Read the F1275 record.
///
/// # Errors
/// The record lacks a field.
pub fn reference() -> Result<Reference, String> {
    let raw: JsonValue = parse("f1275-electric-griddle-11kw-36in", F1275_RECORD)?;
    let n = |p: &str| rec_num(&raw, p);
    let surface_in = rec_pair(&raw, "appliance.cooking_surface_in")?;
    Ok(Reference {
        plate_m: [surface_in[0] * INCH_M, surface_in[1] * INCH_M],
        thickness_m: n("appliance.plate_thickness_in")? * INCH_M,
        emissivity: n("appliance.surface_emissivity")?,
        zones: n("appliance.zones")? as usize,
        differential_k: n("appliance.thermostat_accuracy_f")? / 1.8,
        measured_w: n("appliance.measured_input_kw")? * 1e3,
        elevation_m: n("site.elevation_m")?,
        preheat_room_k: f_to_k(n("preheat.ambient_f")?),
        ready_k: f_to_k(n("preheat.final_f")?),
        preheat_s: n("preheat.duration_min")? * 60.0,
        preheat_j: n("preheat.energy_kwh")? * 3.6e6,
        idle_room_k: f_to_k(n("idle.ambient_f")?),
        idle_k: f_to_k(n("idle.surface_f")?),
        idle_w: n("idle.energy_rate_kw")? * 1e3,
    })
}

/// A plate of the record's steel and the given geometry and class (FrankenSim's grade `spec`, with the
/// plate's size, thickness, zones and input as arguments so an installed plate can be built).
///
/// # Errors
/// The steel card lacks a scalar.
#[allow(clippy::too_many_arguments)]
pub fn plate_spec(
    plate_m: [f64; 2],
    thickness_m: f64,
    emissivity: f64,
    zones: usize,
    zone_w: f64,
    differential_k: f64,
    class: GriddleClass,
) -> Result<GriddleSpec, String> {
    let (k, rho, cp) = steel()?;
    Ok(GriddleSpec {
        plate_m,
        thickness_m,
        plate_k_w_m_k: k,
        plate_rho_kg_m3: rho,
        plate_cp_j_kg_k: cp,
        emissivity,
        zones,
        zone_w,
        differential_k,
        attached_j_k_m2: class.attached_j_k_m2,
        chassis_w_m2_k: class.chassis_w_m2_k,
    })
}

fn record_spec(r: &Reference, class: GriddleClass, input_w: f64) -> Result<GriddleSpec, String> {
    plate_spec(r.plate_m, r.thickness_m, r.emissivity, r.zones, input_w / r.zones as f64, r.differential_k, class)
}

/// FrankenSim's F1275 grade calibration, repeated line for line (it lives in the grade test).
///
/// # Errors
/// The record does not fit.
pub fn calibrate(r: &Reference) -> Result<GriddleClass, String> {
    let p_pa = barometric_pressure_pa(r.elevation_m).map_err(|e| format!("site pressure: {e}"))?;
    let bare = GriddleClass {
        chassis_w_m2_k: 0.0,
        attached_j_k_m2: 0.0,
    };
    let probe = Griddle::new(&record_spec(r, bare, r.measured_w)?, r.idle_room_k, p_pa)?;
    let (surface_w, _) = probe.steady_loss_w(r.idle_k, r.idle_room_k)?;
    let area = r.plate_m[0] * r.plate_m[1];
    let chassis_w_m2_k = (r.idle_w - surface_w) / (area * (r.idle_k - r.idle_room_k));
    if !(chassis_w_m2_k > 0.0) {
        return Err(format!("the cooking surface alone loses {surface_w:.1} W at idle"));
    }
    let time = |attached: f64| -> Result<f64, String> {
        let s = record_spec(
            r,
            GriddleClass {
                chassis_w_m2_k,
                attached_j_k_m2: attached,
            },
            r.preheat_j / r.preheat_s,
        )?;
        let (t, _) = griddle_preheat_s(&s, r.preheat_room_k, p_pa, r.ready_k, 4.0 * r.preheat_s, STEP_S)?;
        Ok(t.unwrap_or(f64::INFINITY))
    };
    let (mut lo, mut hi) = (0.0_f64, 1.0e6_f64);
    if !(time(lo)? < r.preheat_s && time(hi)? > r.preheat_s) {
        return Err("the attached capacity does not bracket the measured preheat".to_owned());
    }
    for _ in 0..50 {
        let mid = 0.5 * (lo + hi);
        if time(mid)? < r.preheat_s {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(GriddleClass {
        chassis_w_m2_k,
        attached_j_k_m2: 0.5 * (lo + hi),
    })
}

// ---------------------------------------------------------------------------------------------
// The gas griddle
// ---------------------------------------------------------------------------------------------

/// The commissary's 48 in gas griddle (`griddle-48-1`, 35.2 kW). Known: the rating and the 48 in
/// width (the assembly). Estimated, and named:
/// - cooking surface 46 x 24 in (the 48 in chassis less its side splashes; 24 in is the trade's
///   standard plate depth), a 1 in steel plate (heavy-duty gas griddles' common plate);
/// - four burners, one per 12 in zone, each with its own thermostat, the rating split evenly;
/// - a standing pilot of 300 Btu/h (88 W) per burner;
/// - the burner under each zone is FrankenSim's open-top gas burner (GRI-Mech 3.0 flame, impinging
///   jet and gas radiation onto the "pan" bottom) with the zone's 12 in width as the pan diameter;
///   the heat it puts into the plate is its operating point at the griddle's setpoint plate
///   temperature, held for the whole run (FrankenSim's `Griddle` fires a zone at one constant input);
/// - the chassis conductance and attached capacity per area are the F1275 grade's fitted class of
///   its electric griddle (a gas griddle's flue loss is the burner's own, outside the plate).
pub struct GasGriddle {
    plate: Griddle,
    zone_heat_w: f64,
    zone_gas_w: f64,
    pilot_w: f64,
    /// Setpoint the burner's heat was solved at [K].
    pub setpoint_k: f64,
}

/// What one gas-griddle step did, as mean rates over the step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GasGriddleStep {
    pub plate: GriddleStep,
    /// Zones firing over the step (0..=4).
    pub zones_firing: f64,
    /// Gas burned, higher heating value, pilots included [W].
    pub gas_w: f64,
    /// Heat the flames put into the plate [W].
    pub plate_w: f64,
    /// Flue heat to the room: what burned less what reached the plate [W].
    pub flue_w: f64,
}

/// Burners and zones of the installed gas griddle.
pub const GAS_GRIDDLE_ZONES: usize = 4;
/// Standing pilot per burner, higher heating value [W] (300 Btu/h).
pub const PILOT_W: f64 = 300.0 * 0.293_071;

impl GasGriddle {
    /// The installed griddle cold, at room `room_k` and site pressure `p_pa`, its burners solved at
    /// plate temperature `setpoint_k`.
    ///
    /// # Errors
    /// The F1275 record or steel card, the burner, or FrankenSim's plate refuses.
    pub fn new(rated_w: f64, setpoint_k: f64, room_k: f64, p_pa: f64) -> ApplianceResult<Self> {
        let r = reference()?;
        let zone_gas_w = rated_w / GAS_GRIDDLE_ZONES as f64;
        let hob = GasHob::open_top(12.0 * INCH_M, zone_gas_w, room_k, p_pa)?;
        let op = hob.operating_point(setpoint_k, 1.0, p_pa)?;
        let zone_heat_w = op.pan_heat_w;
        let spec = plate_spec(
            [46.0 * INCH_M, 24.0 * INCH_M],
            1.0 * INCH_M,
            r.emissivity,
            GAS_GRIDDLE_ZONES,
            zone_heat_w,
            r.differential_k,
            CLASS,
        )?;
        Ok(Self {
            plate: Griddle::new(&spec, room_k, p_pa)?,
            zone_heat_w,
            zone_gas_w: op.firing_rate_lhv_w * hob.hhv_over_lhv,
            pilot_w: PILOT_W * GAS_GRIDDLE_ZONES as f64,
            setpoint_k,
        })
    }

    /// Heat each firing burner puts into the plate [W] and burns, higher heating value [W].
    #[must_use]
    pub fn zone_rates_w(&self) -> (f64, f64) {
        (self.zone_heat_w, self.zone_gas_w)
    }

    /// Surface temperature at the centre of zone `z` [K].
    #[must_use]
    pub fn zone_surface_k(&self, z: usize) -> f64 {
        self.plate.zone_surface_k(z)
    }

    /// One step of `dt_s` holding `setpoint_k`; `food_w` (heat into food) and `covered` (fraction of
    /// each zone food covers, below 1) per zone.
    ///
    /// # Errors
    /// FrankenSim's plate refuses the step.
    pub fn step(&mut self, dt_s: f64, setpoint_k: f64, room_k: f64, food_w: &[f64], covered: &[f64]) -> ApplianceResult<GasGriddleStep> {
        let plate = self.plate.step(dt_s, setpoint_k, room_k, food_w, covered, false)?;
        let plate_w = plate.element_j / dt_s;
        let zones_firing = plate_w / self.zone_heat_w;
        let gas_w = zones_firing * self.zone_gas_w + self.pilot_w;
        Ok(GasGriddleStep {
            plate,
            zones_firing,
            gas_w,
            plate_w,
            flue_w: gas_w - plate_w,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pinned class is the grade's fit of the F1275 record.
    #[test]
    fn the_pinned_class_is_the_grades_fit() {
        let fit = calibrate(&reference().expect("record")).expect("fit");
        println!("F1275 griddle class: chassis_w_m2_k = {:?}, attached_j_k_m2 = {:?}", fit.chassis_w_m2_k, fit.attached_j_k_m2);
        assert!((fit.chassis_w_m2_k - CLASS.chassis_w_m2_k).abs() <= 1e-12 * fit.chassis_w_m2_k);
        assert!((fit.attached_j_k_m2 - CLASS.attached_j_k_m2).abs() <= 1e-9 * fit.attached_j_k_m2);
    }

    /// The installed gas griddle preheats to its 400 F setpoint, the flames putting part of the gas
    /// into the plate and the rest up the flue, and a load of food on one zone fires that zone.
    #[test]
    fn the_gas_griddle_preheats_and_recovers() {
        let setpoint = 477.59;
        let mut g = GasGriddle::new(35_200.0, setpoint, 295.15, 101_325.0).expect("griddle");
        let (heat, gas) = g.zone_rates_w();
        println!("gas griddle burner: {gas:.0} W burned, {heat:.0} W into the plate at 400 F ({:.1} %)", 100.0 * heat / gas);
        assert!(heat > 0.25 * gas && heat < 0.8 * gas, "{heat} W of {gas} W");
        let none = [0.0; GAS_GRIDDLE_ZONES];
        let mut ready = None;
        for s in 0..3_600 {
            g.step(1.0, setpoint, 295.15, &none, &none).expect("step");
            if ready.is_none() && (0..GAS_GRIDDLE_ZONES).all(|z| g.zone_surface_k(z) >= setpoint - 10.0) {
                ready = Some(s);
            }
        }
        println!("gas griddle preheat to within 10 K of 400 F: {ready:?} s");
        assert!(ready.is_some());
        let mut food = none;
        food[0] = 3_000.0;
        let mut cover = none;
        cover[0] = 0.6;
        let mut fired = 0.0;
        for _ in 0..120 {
            let s = g.step(1.0, setpoint, 295.15, &food, &cover).expect("cook");
            fired += s.zones_firing;
            assert!((s.gas_w - s.plate_w - s.flue_w).abs() < 1e-9);
        }
        assert!(fired > 0.0, "the loaded zone fires");
    }
}

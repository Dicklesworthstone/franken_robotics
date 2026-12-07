//! Hot-food holding cabinets: FrankenSim's `HoldingCabinet` with the class its ASTM F2140 grade fits.

use fs_airflow::opening::MoistAirState;
use fs_scenario::kitchen::{JsonValue, barometric_pressure_pa};

use crate::kitchen_appliance::{
    ApplianceResult, CabinetDay, CabinetSpec, CabinetStep, EMISSIVITY_STAINLESS_POLISHED,
    HoldingCabinet, INCH_M, SHEET_20GA_M, SHEET_22GA_M, f_to_k, run_cabinet,
};
use crate::record::{card_scalar, parse, rec_num, rec_triple};

/// FrankenSim's F2140 calibration record: a 1,250 W, 20 ft^3 electric cabinet (FSTC).
pub const F2140_CALIBRATION: &str = include_str!(
    "../../../../frankensim/data/kitchens/references/astm-f2140/f2140-electric-cabinet-1250w-20ft3.json"
);
/// FrankenSim's F2140 holdout record whose construction the installed cabinets take: a 1,650 W,
/// 22 ft^3 electric cabinet (FSTC).
pub const F2140_22FT3: &str = include_str!(
    "../../../../frankensim/data/kitchens/references/astm-f2140/f2140-electric-cabinet-1650w-22ft3.json"
);
/// The glass-fiber insulation card FrankenSim's cabinet grade reads.
const INSULATION_CARD: &str = include_str!(
    "../../../../frankensim/data/matdb/seed-v1/glass-fiber-insulation-cfast/properties.tsv"
);
/// The grade's thermostat differential [K] and room relative humidity.
pub const DIFFERENTIAL_K: f64 = 1.0;
pub const ROOM_RH: f64 = 0.5;
const STEP_S: f64 = 1.0;

/// What the calibration report fixes: the door-edge conductance its dry idle leaves after steady
/// conduction through the walls, and the fittings' heat capacity that makes its preheat reach the
/// final temperature at the measured time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CabinetClass {
    pub door_edge_w_m_k: f64,
    pub fittings_j_k_m3: f64,
}

/// The class [`calibrate`] fits to [`F2140_CALIBRATION`], pinned so a cabinet is built without
/// re-running the fit (a test re-runs it and compares).
pub const CLASS: CabinetClass = CabinetClass {
    door_edge_w_m_k: 1.332_330_483_672_698_6,
    fittings_j_k_m3: 528.131_000_458_476,
};

/// The numbers of an F2140 record the cabinet model takes, as FrankenSim's grade reads them.
#[derive(Debug, Clone)]
pub struct Reference {
    pub measured_w: f64,
    pub interior_m: [f64; 3],
    pub exterior_m: [f64; 3],
    pub liner_m: f64,
    pub skin_m: f64,
    pub doors: usize,
    pub elevation_m: f64,
    pub room_k: f64,
    pub final_k: f64,
    pub duration_s: f64,
    pub energy_j: f64,
    pub idle_room_k: f64,
    pub idle_k: f64,
    pub idle_w: f64,
}

fn gauge_m(gauge: f64) -> Result<f64, String> {
    match gauge as i64 {
        20 => Ok(SHEET_20GA_M),
        22 => Ok(SHEET_22GA_M),
        g => Err(format!("no sheet thickness for gauge {g}")),
    }
}

/// Read an F2140 record.
///
/// # Errors
/// The record lacks a field.
pub fn reference(name: &str, text: &str) -> Result<Reference, String> {
    let raw: JsonValue = parse(name, text)?;
    let n = |p: &str| rec_num(&raw, p);
    let inches = |p: &str| rec_triple(&raw, p).map(|v| v.map(|x| x * INCH_M));
    Ok(Reference {
        measured_w: n("appliance.measured_input_w")?,
        interior_m: inches("appliance.interior_in")?,
        exterior_m: inches("appliance.exterior_in")?,
        liner_m: gauge_m(n("appliance.liner_gauge")?)?,
        skin_m: gauge_m(n("appliance.skin_gauge")?)?,
        doors: n("appliance.doors")? as usize,
        elevation_m: n("site.elevation_m")?,
        room_k: f_to_k(n("preheat.ambient_f")?),
        final_k: f_to_k(n("preheat.final_f")?),
        duration_s: n("preheat.duration_min")? * 60.0,
        energy_j: n("preheat.energy_wh")? * 3_600.0,
        idle_room_k: f_to_k(n("idle.ambient_f")?),
        idle_k: f_to_k(n("idle.cabinet_f")?),
        idle_w: n("idle.energy_rate_w")?,
    })
}

/// The insulation card's conductivity [W/(m K)], specific heat [J/(kg K)] and density [kg/m^3].
fn insulation() -> Result<(f64, f64, f64), String> {
    let c = "glass-fiber-insulation-cfast";
    Ok((
        card_scalar(c, INSULATION_CARD, "thermal_conductivity", "W/m/K")?,
        card_scalar(c, INSULATION_CARD, "specific_heat_capacity", "J/kg/K")?,
        card_scalar(c, INSULATION_CARD, "density", "kg/m3")?,
    ))
}

/// The cabinet of a record and class with `element_w` (FrankenSim's grade `spec`).
///
/// # Errors
/// The insulation card lacks a scalar.
pub fn spec(r: &Reference, class: CabinetClass, element_w: f64) -> Result<CabinetSpec, String> {
    let (k, cp, rho) = insulation()?;
    Ok(CabinetSpec {
        interior_m: r.interior_m,
        wall_m: 0.5 * (r.exterior_m[0] - r.interior_m[0]) - r.liner_m - r.skin_m,
        liner_m: r.liner_m,
        skin_m: r.skin_m,
        insulation_k_w_m_k: k,
        insulation_rho_kg_m3: rho,
        insulation_cp_j_kg_k: cp,
        fittings_j_k_m3: class.fittings_j_k_m3,
        doors: r.doors,
        door_m: [r.interior_m[0], r.interior_m[2]],
        door_edge_w_m_k: class.door_edge_w_m_k,
        element_w,
        differential_k: DIFFERENTIAL_K,
        skin_emissivity: EMISSIVITY_STAINLESS_POLISHED,
        pan_water_kg: 0.0,
        humidity_w: 0.0,
        seal_air_kg_s: 0.0,
        hold_k: r.final_k,
    })
}

fn site_pa(r: &Reference) -> Result<f64, String> {
    barometric_pressure_pa(r.elevation_m).map_err(|e| format!("site pressure: {e}"))
}

/// When the cabinet, at the record's mean preheat power from cold in the record's room air, first
/// reaches the record's final temperature [s] (`INFINITY`: not within four measured durations).
fn preheat_s(r: &Reference, class: CabinetClass) -> Result<f64, String> {
    let s = spec(r, class, r.energy_j / r.duration_s)?;
    let day = CabinetDay {
        room: MoistAirState::new(r.room_k, ROOM_RH),
        p_pa: site_pa(r)?,
        horizon_s: 4.0 * r.duration_s,
        step_s: STEP_S,
        setpoint_k: r.final_k,
        openings: Vec::new(),
        rh_set: None,
    };
    Ok(run_cabinet(&s, &day)?.ready_s.unwrap_or(f64::INFINITY))
}

/// FrankenSim's F2140 grade calibration, repeated line for line (it lives in the grade test).
///
/// # Errors
/// The record does not fit.
pub fn calibrate(r: &Reference) -> Result<CabinetClass, String> {
    let bare = CabinetClass {
        door_edge_w_m_k: 0.0,
        fittings_j_k_m3: 0.0,
    };
    let probe = HoldingCabinet::new(
        &spec(r, bare, r.measured_w)?,
        MoistAirState::new(r.idle_room_k, ROOM_RH),
        site_pa(r)?,
    )?;
    let (wall_w, _) = probe.steady_loss_w(r.idle_k, r.idle_room_k)?;
    let perimeter = probe.spec().door_perimeter_m();
    let door_edge_w_m_k = (r.idle_w - wall_w) / ((r.idle_k - r.idle_room_k) * perimeter);
    if !(door_edge_w_m_k > 0.0) {
        return Err(format!("the walls alone lose {wall_w:.1} W at idle, more than the measured {} W", r.idle_w));
    }
    let time = |fittings: f64| {
        preheat_s(
            r,
            CabinetClass {
                door_edge_w_m_k,
                fittings_j_k_m3: fittings,
            },
        )
    };
    let (mut lo, mut hi) = (0.0_f64, 2.0e5_f64);
    if !(time(lo)? < r.duration_s && time(hi)? > r.duration_s) {
        return Err("the fittings' heat capacity does not bracket the measured preheat".to_owned());
    }
    for _ in 0..50 {
        let mid = 0.5 * (lo + hi);
        if time(mid)? < r.duration_s {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(CabinetClass {
        door_edge_w_m_k,
        fittings_j_k_m3: 0.5 * (lo + hi),
    })
}

/// An installed cabinet of exterior `exterior_m` (width, depth, height) [m] and element `rated_w`,
/// holding `setpoint_k`. Known: its exterior and rating (the assembly's fixture record). Taken from
/// the measured 22 ft^3 F2140 cabinet: its wall build (liner and skin gauges, insulation thickness
/// from its exterior less its interior, so the installed interior is the installed exterior less the
/// same walls), one door. Fitted: the class, from the calibration record, as the grade predicts its
/// holdouts.
///
/// # Errors
/// The records do not parse or the exterior is smaller than the walls.
pub fn placed_cabinet_spec(exterior_m: [f64; 3], rated_w: f64, setpoint_k: f64) -> Result<CabinetSpec, String> {
    let build = reference("f2140-electric-cabinet-1650w-22ft3", F2140_22FT3)?;
    let mut placed = build.clone();
    for a in 0..3 {
        placed.interior_m[a] = exterior_m[a] - (build.exterior_m[a] - build.interior_m[a]);
        placed.exterior_m[a] = exterior_m[a];
    }
    if placed.interior_m.iter().any(|v| !(*v > 0.1)) || !(rated_w.is_finite() && rated_w > 0.0) {
        return Err(format!("installed cabinet {exterior_m:?} m, {rated_w} W is not a cabinet"));
    }
    placed.final_k = setpoint_k;
    spec(&placed, CLASS, rated_w)
}

/// What the cabinet twin reports for one step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CabinetTwinStep {
    pub step: CabinetStep,
}

/// A holding cabinet in the kitchen: FrankenSim's `HoldingCabinet` (the blower-mixed inside, the
/// insulated wall in cells, the skin's convection and radiation, the door edges, and the open door's
/// Gosney-Olama exchange).
///
/// Not yet coupled: food. FrankenSim's cabinet takes no heat flow from the food it holds, and its
/// inside node is private, so a pan going in hot or cold does not move the cabinet's air here; that
/// needs a food-heat input on `HoldingCabinet` upstream.
pub struct Cabinet {
    cab: HoldingCabinet,
}

impl Cabinet {
    /// The cabinet cold, in room air at `room_k`, `room_rh`, at site pressure `p_pa`.
    ///
    /// # Errors
    /// FrankenSim refuses the spec or room.
    pub fn new(spec: &CabinetSpec, room_k: f64, room_rh: f64, p_pa: f64) -> ApplianceResult<Self> {
        Ok(Self {
            cab: HoldingCabinet::new(spec, MoistAirState::new(room_k, room_rh), p_pa)?,
        })
    }

    /// Inside temperature [K].
    #[must_use]
    pub fn inside_k(&self) -> f64 {
        self.cab.inside_k()
    }

    /// One step of `dt_s` holding `setpoint_k`, the door open by `door_open` (0 shut .. 1 wide).
    ///
    /// # Errors
    /// FrankenSim refuses the step.
    pub fn step(&mut self, dt_s: f64, setpoint_k: f64, room_k: f64, room_rh: f64, door_open: f64) -> ApplianceResult<CabinetStep> {
        self.cab
            .step(dt_s, setpoint_k, MoistAirState::new(room_k, room_rh), door_open, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pinned class is the grade's fit of the calibration record.
    #[test]
    fn the_pinned_class_is_the_grades_fit() {
        let r = reference("f2140-electric-cabinet-1250w-20ft3", F2140_CALIBRATION).expect("record");
        let fit = calibrate(&r).expect("fit");
        println!("F2140 cabinet class: door_edge_w_m_k = {:?}, fittings_j_k_m3 = {:?}", fit.door_edge_w_m_k, fit.fittings_j_k_m3);
        assert!((fit.door_edge_w_m_k - CLASS.door_edge_w_m_k).abs() <= 1e-12 * fit.door_edge_w_m_k);
        assert!((fit.fittings_j_k_m3 - CLASS.fittings_j_k_m3).abs() <= 1e-9 * fit.fittings_j_k_m3);
    }

    /// The installed 2 kW cabinet preheats to its 160 F hold, holds it, and loses heat through an
    /// open door that it then recovers.
    #[test]
    fn the_installed_cabinet_holds_and_recovers() {
        let setpoint = 344.26;
        let spec = placed_cabinet_spec([0.660, 0.813, 1.778], 2_000.0, setpoint).expect("spec");
        let mut cab = Cabinet::new(&spec, 295.15, 0.48, 101_325.0).expect("cabinet");
        let mut ready = None;
        for s in 0..7_200 {
            cab.step(1.0, setpoint, 295.15, 0.48, 0.0).expect("step");
            if ready.is_none() && cab.inside_k() >= setpoint - DIFFERENTIAL_K {
                ready = Some(s);
            }
        }
        let ready = ready.expect("reaches its hold within two hours");
        println!("installed cabinet preheat to 160 F: {ready} s");
        assert!((cab.inside_k() - setpoint).abs() < 2.0 * DIFFERENTIAL_K, "{} K", cab.inside_k());
        let held = cab.inside_k();
        let mut door_w = 0.0_f64;
        for _ in 0..30 {
            door_w = door_w.max(cab.step(1.0, setpoint, 295.15, 0.48, 1.0).expect("open").door_w);
        }
        assert!(door_w > 100.0, "an open door costs real heat: {door_w} W");
        assert!(cab.inside_k() < held - 1.0, "{} K", cab.inside_k());
        let mut back = None;
        for s in 0..1_800 {
            cab.step(1.0, setpoint, 295.15, 0.48, 0.0).expect("closed");
            if back.is_none() && cab.inside_k() >= setpoint - DIFFERENTIAL_K {
                back = Some(s);
            }
        }
        println!("recovery after a 30 s opening: {back:?} s");
        assert!(back.is_some());
    }
}

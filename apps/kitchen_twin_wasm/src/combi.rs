//! A combination oven, fitted to a measured one and stepped by FrankenSim's oven model.

use fs_scenario::kitchen::{JsonValue, barometric_pressure_pa, parse_canonical_json};

use crate::kitchen_appliance::{
    ApplianceResult, INCH_M, Oven, OvenMode, OvenSpec, OvenStep, SteamGenerator,
    calibrate_combi_oven, f_to_k,
};

/// FrankenSim's ASTM F2861 reference: a 22.4 kW electric combination oven holding twelve full-size
/// pans, as Frontier Energy's Food Service Technology Center measured it (report 501322027.00-R0).
pub const F2861_RECORD: &str = include_str!(
    "../../../../frankensim/data/kitchens/references/astm-f2861/f2861-electric-combi-22kw-12-pan.json"
);

/// Thermostat differential of FrankenSim's oven grade [K].
pub const DIFFERENTIAL_K: f64 = 2.0;
/// Apparent coefficient from a fan-forced cavity to food on its racks [W/(m^2 K)]: FrankenSim's oven
/// grade takes the middle of the 15-40 W/(m^2 K) Carson, Willix & North (2006) measured.
pub const CAVITY_H_W_M2_K: f64 = 27.5;

fn rec_value<'a>(record: &'a JsonValue, path: &str) -> Result<&'a JsonValue, String> {
    let mut v = record;
    for key in path.split('.') {
        v = match v {
            JsonValue::Object(m) => m.get(key).ok_or_else(|| format!("the record lacks {path}"))?,
            _ => return Err(format!("the record lacks {path}")),
        };
    }
    Ok(v)
}

fn rec_num(record: &JsonValue, path: &str) -> Result<f64, String> {
    match rec_value(record, path)? {
        JsonValue::Number(x) if x.is_finite() => Ok(*x),
        _ => Err(format!("the record's {path} is not a number")),
    }
}

/// The combination oven of an ASTM F2861 `record`, fitted as FrankenSim's cook-yield fits one
/// (`fs-cli/src/kitchen_cook_yield.rs`, `calibrate_oven`, which is private there):
/// - wall conductance from the convection idle: its rate over the cavity's rise above the room;
/// - from the convection preheat, the fastest the cavity warms (its rise over the measured time) and
///   the cavity's heat capacity (what makes a preheat at that rate take the measured energy), by
///   FrankenSim's `calibrate_combi_oven`. Its documentation says what the record leaves open: a
///   controller that ramps the cavity and elements held at a share of their input preheat alike, and
///   no reading divides the capacity between the air and the liner and racks;
/// - the steam generator at the maker's rating scaled as the measured convection input is to the
///   rated one, and the steam leak that makes the model's steady steam idle draw the record's rate.
///
/// # Errors
/// The record lacks a field, or its numbers cannot be fitted.
pub fn calibrate_oven(
    record: &JsonValue,
    differential_k: f64,
    food_h_w_m2_k: f64,
    water_in_k: f64,
) -> Result<OvenSpec, String> {
    let n = |path: &str| rec_num(record, path);
    let cavity_m = match rec_value(record, "appliance.cavity_in")? {
        JsonValue::Array(a) => match a.as_slice() {
            [JsonValue::Number(w), JsonValue::Number(d), JsonValue::Number(h)] => {
                [w * INCH_M, d * INCH_M, h * INCH_M]
            }
            _ => return Err("the record's appliance.cavity_in is not three numbers".to_owned()),
        },
        _ => return Err("the record's appliance.cavity_in is not an array".to_owned()),
    };
    let element_w = n("appliance.measured_input_kw")? * 1e3;
    let (ua_w_k, cavity_j_k, heat_up_k_s) = calibrate_combi_oven(
        n("idle.convection.energy_rate_kw")? * 1e3,
        f_to_k(n("idle.convection.cavity_f")?),
        f_to_k(n("idle.convection.ambient_f")?),
        n("preheat.convection.energy_kwh")? * 3.6e6,
        n("preheat.convection.duration_min")? * 60.0,
        f_to_k(n("preheat.convection.final_f")?),
        f_to_k(n("preheat.convection.ambient_f")?),
        element_w,
    )?;
    let mut spec = OvenSpec {
        cavity_m,
        element_w,
        differential_k,
        cavity_j_k,
        ua_w_k,
        heat_up_k_s: Some(heat_up_k_s),
        food_h_w_m2_k,
        steam: None,
    };
    if rec_value(record, "appliance.steam_generator_kw_at_rated_v").is_ok() {
        let generator_w = n("appliance.steam_generator_kw_at_rated_v")? * element_w
            / n("appliance.convection_kw_at_rated_v")?;
        let lab_room_k = f_to_k(n("idle.steam.ambient_f")?);
        let lab_p_pa = barometric_pressure_pa(n("site.elevation_m")?)
            .map_err(|e| format!("the record's site.elevation_m: {e}"))?;
        // The steady steam idle draw is affine in the leak.
        let draw = |leak_kg_s: f64| -> Result<f64, String> {
            let s = OvenSpec {
                steam: Some(SteamGenerator {
                    element_w: generator_w,
                    water_in_k: lab_room_k,
                    leak_kg_s,
                }),
                ..spec.clone()
            };
            Oven::new(&s, lab_room_k, lab_p_pa)?.steady_idle_w(OvenMode::Steam, 0.0, lab_room_k)
        };
        let a = draw(0.0)?;
        let b = draw(1.0e-4)? - a;
        let leak_kg_s = (n("idle.steam.energy_rate_kw")? * 1e3 - a) / b * 1.0e-4;
        if !(leak_kg_s > 0.0) {
            return Err("the steam idle draws less than the walls lose".to_owned());
        }
        spec.steam = Some(SteamGenerator {
            element_w: generator_w,
            water_in_k,
            leak_kg_s,
        });
    }
    spec.validate()?;
    Ok(spec)
}

/// The measured F2861 combination oven, fitted with FrankenSim's grade constants, its steam generator
/// fed with supply water at `water_in_k`.
///
/// # Errors
/// The record does not parse or fit.
pub fn measured_combi_spec(water_in_k: f64) -> Result<OvenSpec, String> {
    let record = parse_canonical_json(F2861_RECORD).map_err(|e| format!("F2861 record: {e}"))?;
    calibrate_oven(&record, DIFFERENTIAL_K, CAVITY_H_W_M2_K, water_in_k)
}

fn cavity_area_m2(c: [f64; 3]) -> f64 {
    2.0 * (c[0] * c[1] + c[0] * c[2] + c[1] * c[2])
}

/// An installed combination oven of `rated_w` total rating and a cavity of `cavity_m` (width, depth,
/// height) [m], scaled from the measured F2861 oven. What is known and what is estimated:
/// - known: the installed rating and cavity (the assembly's fixture record);
/// - estimated: the convection elements draw the installed rating times the measured oven's measured
///   over rated input (21.6/22.4 kW); the steam generator keeps the measured oven's generator over
///   convection rating (18/21.6 kW);
/// - estimated: the wall conductance and the cavity's heat capacity (liner, racks, fan) scale with the
///   cavity's inner surface area; the steam leak (drain and door seal) with the door's perimeter;
/// - unchanged: the thermostat differential, the food film and the fastest the cavity warms, so the
///   empty oven takes the measured oven's 310 s to preheat whatever its size. The F2861 record does not
///   say that its controller ramps the cavity. Were the measured oven's share of its input (24 %) what
///   a bigger oven kept instead, the commissary's roll-in would take 360 s. ENERGY STAR lists 174-260 s
///   for 24 roll-ins of its class, which are not fitted to (tools/kitchen_demo/energystar_combi.py).
///
/// # Errors
/// The record does not fit, or the rating or cavity is not positive.
pub fn placed_combi_spec(rated_w: f64, cavity_m: [f64; 3], water_in_k: f64) -> Result<OvenSpec, String> {
    if !(rated_w.is_finite() && rated_w > 0.0 && cavity_m.iter().all(|v| v.is_finite() && *v > 0.0)) {
        return Err(format!("installed combi {rated_w} W with cavity {cavity_m:?} m is not an oven"));
    }
    let record = parse_canonical_json(F2861_RECORD).map_err(|e| format!("F2861 record: {e}"))?;
    let n = |p: &str| rec_num(&record, p);
    let reference = calibrate_oven(&record, DIFFERENTIAL_K, CAVITY_H_W_M2_K, water_in_k)?;
    let area = cavity_area_m2(cavity_m) / cavity_area_m2(reference.cavity_m);
    let door = (cavity_m[0] + cavity_m[2]) / (reference.cavity_m[0] + reference.cavity_m[2]);
    let element_w = rated_w * n("appliance.measured_input_kw")? / n("appliance.rated_input_kw")?;
    let steam = reference.steam.as_ref().map(|g| SteamGenerator {
        element_w: element_w * g.element_w / reference.element_w,
        water_in_k,
        leak_kg_s: g.leak_kg_s * door,
    });
    let spec = OvenSpec {
        cavity_m,
        element_w,
        differential_k: reference.differential_k,
        cavity_j_k: reference.cavity_j_k * area,
        ua_w_k: reference.ua_w_k * area,
        heat_up_k_s: reference.heat_up_k_s,
        food_h_w_m2_k: reference.food_h_w_m2_k,
        steam,
    };
    spec.validate()?;
    Ok(spec)
}

/// What one combi step did, as mean rates over the step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombiStep {
    /// The oven's own step.
    pub oven: OvenStep,
    /// Heat that left the cavity through its open door [J], reported apart from the food's share.
    pub door_j: f64,
}

/// A combination oven in the kitchen: FrankenSim's [`Oven`] (one fan-stirred cavity node with its
/// thermostat and wall conductance, and in steam mode the generator and the saturated cavity's held,
/// condensing, leaked, vented and drained steam by IF97), on a spec fitted to a measured oven.
pub struct Combi {
    oven: Oven,
}

impl Combi {
    /// The oven cold, at room temperature `room_k` and site pressure `p_pa`.
    ///
    /// # Errors
    /// FrankenSim refuses the spec, room or pressure.
    pub fn new(spec: &OvenSpec, room_k: f64, p_pa: f64) -> ApplianceResult<Self> {
        Ok(Self { oven: Oven::new(spec, room_k, p_pa)? })
    }

    /// Cavity temperature [K].
    #[must_use]
    pub fn cavity_k(&self) -> f64 {
        self.oven.cavity_k()
    }

    /// Saturation temperature at the site pressure, the steam mode's cavity target [K].
    #[must_use]
    pub fn saturation_k(&self) -> f64 {
        self.oven.saturation_k()
    }

    /// The fitted spec.
    #[must_use]
    pub fn spec(&self) -> &OvenSpec {
        self.oven.spec()
    }

    /// One step of `dt_s` (at most 60 s) in steam or convection mode at `setpoint_k`. The caller gives
    /// the heat the cavity gave to the food over the step and the steam that condensed on it, the heat
    /// into the pans, and the heat that left through the open door (the kitchen's door exchange). Door
    /// heat leaves the cavity node as the food's does; it is reported apart.
    ///
    /// `door_open` is the door interlock a combination oven has: while the door is open the elements and
    /// the steam generator are off, and the cavity vents as in convection mode.
    ///
    /// Not yet booked: FrankenSim's `Oven` holds a steam cavity's steam as a function of its temperature,
    /// not as state. Opening a steam-filled cavity therefore books neither the steam it expels (about
    /// 0.44 kg, 1.1 MJ above 15 C supply water, for a 0.75 m^3 cavity at 100 C) nor, once resealed, the
    /// generator's refill. A held-steam state in FrankenSim's `Oven` is needed; until then steam-mode door
    /// openings understate the oven's energy.
    ///
    /// # Errors
    /// A bad argument, a steam step on an oven without a generator, or IF97.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        steam: bool,
        dt_s: f64,
        setpoint_k: f64,
        room_k: f64,
        food_heat_j: f64,
        food_condensed_kg: f64,
        pans_j: f64,
        door_j: f64,
        door_open: bool,
    ) -> ApplianceResult<CombiStep> {
        if !(door_j.is_finite() && door_j >= 0.0) {
            return Err(format!("door heat {door_j} J must be finite and not negative"));
        }
        // The interlock: a convection step whose thermostat is satisfied at any cavity temperature.
        let (mode, setpoint_k) = if door_open {
            (OvenMode::Convection, 0.0)
        } else if steam {
            (OvenMode::Steam, setpoint_k)
        } else {
            (OvenMode::Convection, setpoint_k)
        };
        let mut oven = self.oven.step(
            mode,
            dt_s,
            setpoint_k,
            room_k,
            food_heat_j + door_j,
            food_condensed_kg,
            pans_j,
            false,
        )?;
        oven.food_j -= door_j;
        Ok(CombiStep { oven, door_j })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> JsonValue {
        parse_canonical_json(F2861_RECORD).expect("record")
    }

    /// The fit holds the record's own measured convection idle: at the idle's cavity and room
    /// temperatures the walls draw the measured rate.
    #[test]
    fn fit_reproduces_the_measured_convection_idle() {
        let r = record();
        let spec = measured_combi_spec(288.15).expect("spec");
        let n = |p: &str| rec_num(&r, p).expect(p);
        let idle_w = spec.ua_w_k * (f_to_k(n("idle.convection.cavity_f")) - f_to_k(n("idle.convection.ambient_f")));
        assert!((idle_w - n("idle.convection.energy_rate_kw") * 1e3).abs() < 1e-6, "{idle_w} W");
        assert!(spec.steam.is_some(), "a combination oven has a generator");
    }

    /// Switch `spec` on cold and preheat it to `target_k` on its own thermostat and elements: the time
    /// [s], to the 1 s step, and the electricity [kWh].
    fn preheat(spec: &OvenSpec, room_k: f64, p_pa: f64, target_k: f64) -> (f64, f64) {
        let mut combi = Combi::new(spec, room_k, p_pa).expect("combi");
        let (mut t, mut joules) = (0.0, 0.0);
        while combi.cavity_k() < target_k {
            assert!(t < 3_600.0, "{} K after an hour", combi.cavity_k());
            let s = combi.step(false, 1.0, target_k, room_k, 0.0, 0.0, 0.0, 0.0, false).expect("step");
            joules += s.oven.electric_j;
            t += 1.0;
        }
        (t, joules / 3.6e6)
    }

    /// Mean draw [W] of `spec` holding `setpoint_k` by convection for an hour after the first.
    fn convection_idle_w(spec: &OvenSpec, room_k: f64, p_pa: f64, setpoint_k: f64) -> f64 {
        let mut combi = Combi::new(spec, room_k, p_pa).expect("combi");
        let mut joules = 0.0;
        for s in 0..7_200 {
            let out = combi.step(false, 1.0, setpoint_k, room_k, 0.0, 0.0, 0.0, 0.0, false).expect("step");
            if s >= 3_600 {
                joules += out.oven.electric_j;
            }
        }
        joules / 3_600.0
    }

    /// One parameter set reproduces the record's convection preheat time and energy and its idle, stepped
    /// from cold on the oven's own thermostat and elements.
    ///
    /// Until frob-fd-combi-preheat-fit-adqvp this test was `full_power_preheat_is_faster_than_measured`:
    /// FrankenSim sized the cavity from the preheat's mean 5.2 kW and then ran the elements at their full
    /// 21.6 kW, so the same oven took 70 s where the laboratory measured 310 s. The fit now also takes
    /// from the record how fast the cavity warms; without that limit the old 70 s comes back.
    #[test]
    fn the_fitted_oven_reproduces_the_records_preheat_time_energy_and_idle() {
        let r = record();
        let n = |p: &str| rec_num(&r, p).expect(p);
        let room_k = f_to_k(n("preheat.convection.ambient_f"));
        let p_pa = barometric_pressure_pa(n("site.elevation_m")).expect("pressure");
        let target_k = f_to_k(n("preheat.convection.final_f"));
        let (measured_s, measured_kwh) =
            (n("preheat.convection.duration_min") * 60.0, n("preheat.convection.energy_kwh"));
        let spec = measured_combi_spec(288.15).expect("spec");
        let (t, kwh) = preheat(&spec, room_k, p_pa, target_k);
        // The thermostat saws below its set point, so the idle's mean cavity sits half a differential
        // under it.
        let idle_w = convection_idle_w(
            &spec,
            f_to_k(n("idle.convection.ambient_f")),
            p_pa,
            f_to_k(n("idle.convection.cavity_f")) + 0.5 * DIFFERENTIAL_K,
        );
        let measured_idle_w = n("idle.convection.energy_rate_kw") * 1e3;
        let (free_s, free_kwh) =
            preheat(&OvenSpec { heat_up_k_s: None, ..spec.clone() }, room_k, p_pa, target_k);
        println!(
            "F2861 oven: preheat {t} s, {kwh:.4} kWh (measured {measured_s:.1} s, {measured_kwh} kWh); \
             convection idle {idle_w:.1} W (measured {measured_idle_w:.0} W); without the heat-up limit \
             {free_s} s, {free_kwh:.4} kWh"
        );
        assert!((t - measured_s).abs() <= 1.0, "{t} s against the measured {measured_s} s");
        assert!((kwh / measured_kwh - 1.0).abs() < 2e-3, "{kwh} kWh against {measured_kwh} kWh");
        assert!((idle_w / measured_idle_w - 1.0).abs() < 0.01, "{idle_w} W against {measured_idle_w} W");
        assert!(free_s < measured_s / 3.0, "{free_s} s without the limit");
    }

    /// The commissary's installed 37.2 kW, 20-pan roll-in: its rating drives the elements, and the wall
    /// and cavity scale with the bigger liner, as `placed_combi_spec` documents.
    #[test]
    fn the_installed_roll_in_scales_from_the_measured_oven() {
        let reference = measured_combi_spec(288.15).expect("reference");
        let placed = placed_combi_spec(37_200.0, [0.64, 0.70, 1.68], 288.15).expect("placed");
        assert!((placed.element_w - 37_200.0 * 21.6 / 22.4).abs() < 1e-9, "{}", placed.element_w);
        let area = cavity_area_m2(placed.cavity_m) / cavity_area_m2(reference.cavity_m);
        assert!(area > 1.5, "a 20-pan roll-in has more liner than a 12-pan oven: {area}");
        assert!((placed.ua_w_k / reference.ua_w_k - area).abs() < 1e-12);
        assert!((placed.cavity_j_k / reference.cavity_j_k - area).abs() < 1e-12);
        // The scaled oven keeps the measured one's rate of rise, so F2861's preheat from 75 F to 350 F
        // takes it the same 310 s: longer than the 174-260 s ENERGY STAR lists for the 24 roll-ins of its
        // class, where the old fit's 79 s was shorter than all of them.
        assert_eq!(placed.heat_up_k_s, reference.heat_up_k_s);
        let (t, kwh) = preheat(&placed, f_to_k(75.0), 101_325.0, f_to_k(350.0));
        println!("37.2 kW roll-in: convection preheat {t} s, {kwh:.3} kWh");
        assert!((t - 310.0).abs() <= 1.0, "{t} s");
        let (g0, g1) = (reference.steam.expect("generator"), placed.steam.expect("generator"));
        assert!((g1.element_w / placed.element_w - g0.element_w / reference.element_w).abs() < 1e-12);
        assert!(placed_combi_spec(0.0, [0.64, 0.70, 1.68], 288.15).is_err());
    }

    /// The door interlock: with the door open nothing heats, and the cavity cools toward the room.
    #[test]
    fn an_open_door_cuts_the_heat() {
        let spec = placed_combi_spec(37_200.0, [0.64, 0.70, 1.68], 288.15).expect("placed");
        let mut combi = Combi::new(&spec, 295.15, 101_325.0).expect("combi");
        for _ in 0..600 {
            combi.step(false, 1.0, 450.0, 295.15, 0.0, 0.0, 0.0, 0.0, false).expect("step");
        }
        let hot = combi.cavity_k();
        let open = combi.step(true, 1.0, 373.15, 295.15, 0.0, 0.0, 0.0, 500.0, true).expect("open");
        assert_eq!(open.oven.electric_j, 0.0);
        assert!(combi.cavity_k() < hot, "{} K after {hot} K", combi.cavity_k());
        let closed = combi.step(true, 1.0, 373.15, 295.15, 0.0, 0.0, 0.0, 0.0, false).expect("closed");
        assert!(closed.oven.electric_j >= 0.0);
    }

    /// In steam mode the thermostat holds the cavity within its switching band below the saturation
    /// temperature; an open door costs heat that is reported apart from the food's.
    #[test]
    fn steam_mode_and_the_door() {
        let spec = measured_combi_spec(288.15).expect("spec");
        let mut combi = Combi::new(&spec, 295.15, 101_325.0).expect("combi");
        let mut low = f64::INFINITY;
        for i in 0..1_200 {
            combi.step(true, 1.0, 373.15, 295.15, 0.0, 0.0, 0.0, 0.0, false).expect("step");
            if i >= 600 {
                low = low.min(combi.cavity_k());
            }
        }
        let band = spec.differential_k;
        assert!(combi.cavity_k() <= combi.saturation_k() + 1e-6, "{} K", combi.cavity_k());
        assert!(low >= combi.saturation_k() - band - 0.5, "{low} K, saturation {} K", combi.saturation_k());
        let s = combi.step(true, 1.0, 373.15, 295.15, 0.0, 0.0, 0.0, 2_000.0, false).expect("door step");
        assert_eq!(s.door_j, 2_000.0);
        assert!(s.oven.food_j.abs() < 1e-6, "door heat is not food heat: {}", s.oven.food_j);
    }
}

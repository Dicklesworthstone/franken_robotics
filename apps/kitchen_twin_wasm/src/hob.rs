//! A pot on an open-top gas burner, or carried off it, stepped the way FrankenSim steps it.

use fs_qty::Pressure;
use fs_thermochem::water::if97::If97SaturationPair;

use crate::kitchen_appliance::{
    ApplianceResult, GasHob, PotLoad, PotSpec, lid_loss_w, pot_radiant_w, side_loss_w,
};

/// One open-top burner of a range: FrankenSim's GRI-Mech 3.0 burner, rated for its full input at the
/// site pressure and the pot it heats. Building it solves a probe flame, so it is built once.
pub struct Burner {
    hob: GasHob,
    /// Standing pilot, higher heating value [W] (burns while the knob is off).
    pub pilot_hhv_w: f64,
    /// Site pressure the burner was rated at [Pa].
    pub p_pa: f64,
}

impl Burner {
    /// A burner of full input `input_hhv_w` (higher heating value) under a pot of diameter
    /// `pot_diameter_m`, in a room at `room_k` and site pressure `p_pa`.
    ///
    /// # Errors
    /// The burner bank or its probe operating point fails.
    pub fn new(
        input_hhv_w: f64,
        pilot_hhv_w: f64,
        pot_diameter_m: f64,
        room_k: f64,
        p_pa: f64,
    ) -> ApplianceResult<Self> {
        if !(input_hhv_w.is_finite() && input_hhv_w > 0.0) {
            return Err(format!("burner input {input_hhv_w} W must be finite and positive"));
        }
        if !(pilot_hhv_w.is_finite() && pilot_hhv_w >= 0.0) {
            return Err(format!("pilot {pilot_hhv_w} W must be finite and not negative"));
        }
        Ok(Self {
            hob: GasHob::open_top(pot_diameter_m, input_hhv_w, room_k, p_pa)?,
            pilot_hhv_w,
            p_pa,
        })
    }

    /// Full input, higher heating value [W].
    #[must_use]
    pub fn input_hhv_w(&self) -> f64 {
        self.hob.input_hhv_w
    }
}

/// What is in a pot, and its temperature. The caller owns it: a ladle, a drain or a pour changes it
/// between steps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PotState {
    /// Temperature of the pot and its contents (one lumped temperature, as F1521's pot) [K].
    pub temp_k: f64,
    /// Liquid water in the pot [kg].
    pub water_kg: f64,
    /// Heat capacity of everything else: the pot's steel and the food [J/K].
    pub solids_j_k: f64,
}

/// The pot's outside: what its losses see.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PotShape {
    pub diameter_m: f64,
    pub height_m: f64,
    /// Emissivity of the wall and lid.
    pub emissivity: f64,
}

/// What one step did, as mean rates over the step.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PotStep {
    /// Gas burned, higher heating value, pilot included [W].
    pub gas_w: f64,
    /// Heat from the flame into the pot bottom [W].
    pub pot_w: f64,
    /// The pot's side-wall and lid losses to the room [W].
    pub loss_w: f64,
    /// All heat given to the kitchen: flue gas past the pot, the pot's losses and boiled-off steam [W].
    pub room_w: f64,
    /// Radiant part of the pot's loss [W].
    pub radiant_w: f64,
    /// Convective plume above the burner and pot [W].
    pub plume_w: f64,
    /// Steam leaving the pot [kg/s].
    pub vapour_kg_s: f64,
    /// Water boiled off over the step [kg].
    pub boiled_kg: f64,
    /// Boiling point at the site pressure [K].
    pub boiling_k: f64,
}

/// Saturation temperature [K] and latent heat [J/kg] of water at `p_pa`.
fn saturation(p_pa: f64) -> ApplianceResult<(f64, f64)> {
    let sat = If97SaturationPair::at_pressure(Pressure::new(p_pa))
        .map_err(|e| format!("IF97 saturation at {p_pa} Pa: {e:?}"))?;
    Ok((
        sat.temperature().value(),
        sat.vapor().specific_enthalpy().value() - sat.liquid().specific_enthalpy().value(),
    ))
}

/// One step of `dt_s` of a pot at room temperature `room_k`, on `burner` at `setting` (0 = off,
/// 1 = full input) or off any burner (`None`: it only loses heat).
///
/// With water in the pot this is the body of FrankenSim's `run_hob_day` for a gas hob, statement for
/// statement: the burner's operating point at the pot's temperature and the setting, the side and lid
/// losses, and the enthalpy step on an F1521 lumped pot of IF97 water, with heat past the boil leaving
/// as steam (`state.water_kg` falls). A dry pot (no water) has no boiling point to hold it: its steel
/// and food take the net heat at their own heat capacity.
///
/// # Errors
/// A bad step, setting, state or shape, the burner refusing its operating point, or IF97.
pub fn step_pot(
    burner: Option<(&Burner, f64)>,
    shape: PotShape,
    state: &mut PotState,
    room_k: f64,
    p_pa: f64,
    dt_s: f64,
) -> ApplianceResult<PotStep> {
    if !(dt_s.is_finite() && dt_s > 0.0 && dt_s <= 60.0) {
        return Err(format!("pot step must lie in (0, 60] s, got {dt_s} s"));
    }
    if !(state.temp_k.is_finite() && state.water_kg.is_finite() && state.solids_j_k.is_finite())
        || state.water_kg < 0.0
        || state.solids_j_k < 0.0
        || (state.water_kg == 0.0 && state.solids_j_k == 0.0)
    {
        return Err(format!("pot state {state:?} is not a pot"));
    }
    for (name, v) in [
        ("diameter_m", shape.diameter_m),
        ("height_m", shape.height_m),
        ("emissivity", shape.emissivity),
    ] {
        if !(v.is_finite() && v > 0.0) {
            return Err(format!("pot {name} must be finite and positive, got {v}"));
        }
    }
    let (t_boil_k, h_fg) = saturation(p_pa)?;
    let (mut gas_w, mut room_w, mut pot_w) = (0.0, 0.0, 0.0);
    if let Some((b, setting)) = burner {
        if !(setting.is_finite() && (0.0..=1.0).contains(&setting)) {
            return Err(format!("burner setting {setting} outside [0, 1]"));
        }
        if (b.p_pa - p_pa).abs() > 1.0e-6 {
            return Err(format!("burner rated at {} Pa used at {p_pa} Pa", b.p_pa));
        }
        // run_hob_day, gas branch.
        gas_w = b.pilot_hhv_w;
        room_w = b.pilot_hhv_w;
        if setting > 0.0 {
            let op = b.hob.operating_point(state.temp_k, setting, p_pa)?;
            let fired_hhv = op.firing_rate_lhv_w * b.hob.hhv_over_lhv;
            gas_w += fired_hhv;
            pot_w = op.pan_heat_w;
            room_w += fired_hhv - op.pan_heat_w;
        }
    }
    let (mut below_side, mut below_lid) = (0usize, 0usize);
    let loss_w = side_loss_w(
        state.temp_k,
        room_k,
        shape.diameter_m,
        shape.height_m,
        shape.emissivity,
        p_pa,
        &mut below_side,
    )? + lid_loss_w(
        state.temp_k,
        room_k,
        shape.diameter_m,
        shape.emissivity,
        p_pa,
        &mut below_lid,
    )?;
    room_w += loss_w;
    let spec = PotSpec {
        water_kg: state.water_kg,
        vessel_kg: 1.0,
        vessel_cp: state.solids_j_k,
        diameter_m: shape.diameter_m,
        height_m: shape.height_m,
        emissivity: shape.emissivity,
    };
    let radiant_w = pot_radiant_w(state.temp_k, room_k, &spec);
    let plume_w = room_w - radiant_w;
    let dh = dt_s * (pot_w - loss_w);
    let mut boiled_kg = 0.0;
    if state.water_kg > 0.0 {
        // One kilogram of "vessel" carrying the steel's and the food's whole heat capacity: the lumped
        // pot's enthalpy is linear in it either way. Its books start at the step's own state.
        let mut load = PotLoad::new(p_pa, state.water_kg, 1.0, state.solids_j_k, state.temp_k)?;
        let h_boil = load.enthalpy_j(load.t_boil_k)?;
        if dh > h_boil {
            let past_boil_j = dh - h_boil;
            let all_water_j = load.water_kg * h_fg;
            if past_boil_j > all_water_j && state.solids_j_k > 0.0 {
                // The pot boils dry within the step (FrankenSim's day run stops here with "the pot
                // boiled dry"; a kitchen pot goes on): the last water leaves as steam and the rest of
                // the heat takes the dry steel and food past the boil, so no energy is lost.
                boiled_kg = load.water_kg;
                load.water_kg = 0.0;
                room_w += all_water_j / dt_s;
                state.temp_k = load.t_boil_k + (past_boil_j - all_water_j) / state.solids_j_k;
            } else {
                boiled_kg = (past_boil_j / h_fg).min(load.water_kg);
                load.water_kg -= boiled_kg;
                room_w += boiled_kg * h_fg / dt_s;
                state.temp_k = load.t_boil_k;
            }
        } else {
            state.temp_k = load.temperature_k(dh, state.temp_k)?;
        }
        state.water_kg = load.water_kg;
    } else {
        state.temp_k += dh / state.solids_j_k;
    }
    Ok(PotStep {
        gas_w,
        pot_w,
        loss_w,
        room_w,
        radiant_w,
        plume_w,
        vapour_kg_s: boiled_kg / dt_s,
        boiled_kg,
        boiling_k: t_boil_k,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kitchen_appliance::{DayAppliance, HobBurner, OperatingDay, run_day, with_cx};

    const ROOM_K: f64 = 295.15;
    const P_PA: f64 = 101_325.0;

    fn stockpot() -> PotSpec {
        // A 20 qt stainless stockpot, lidded, two-thirds full.
        PotSpec {
            water_kg: 12.0,
            vessel_kg: 4.2,
            vessel_cp: 500.0,
            diameter_m: 0.32,
            height_m: 0.28,
            emissivity: 0.3,
        }
    }

    fn shape(p: &PotSpec) -> PotShape {
        PotShape {
            diameter_m: p.diameter_m,
            height_m: p.height_m,
            emissivity: p.emissivity,
        }
    }

    /// The twin is FrankenSim's day run, step for step: the same temperatures, gas, steam and room heat.
    /// The stateless step restarts its enthalpy books each step where the day run carries them, so the
    /// two agree to rounding, not bit for bit.
    #[test]
    fn steps_as_run_day_does() {
        let (input_w, pilot_w, step_s, horizon_s, setting) = (10_250.0, 0.0, 1.0, 1_800.0, 0.8);
        let pot = stockpot();
        let day = OperatingDay {
            horizon_s,
            step_s,
            room_k: ROOM_K,
            p_pa: P_PA,
            on: vec![(0.0, horizon_s)],
            setpoints: vec![],
            settings: vec![(0.0, setting)],
            loads: vec![],
            door_openings: vec![],
            steam: vec![],
        };
        let trace = with_cx(7, |cx| {
            run_day(
                &DayAppliance::GasHob {
                    input_hhv_w: input_w,
                    pilot_hhv_w: pilot_w,
                    pot: pot.clone(),
                    burner: HobBurner::default(),
                },
                &day,
                cx,
            )
        })
        .expect("run_day");
        let burner = Burner::new(input_w, pilot_w, pot.diameter_m, ROOM_K, P_PA).expect("burner");
        let mut state = PotState {
            temp_k: ROOM_K,
            water_kg: pot.water_kg,
            solids_j_k: pot.vessel_kg * pot.vessel_cp,
        };
        assert_eq!(trace.medium_k.len(), (horizon_s / step_s) as usize);
        let mut boiled = 0.0;
        for (i, &expected_k) in trace.medium_k.iter().enumerate() {
            let s = step_pot(Some((&burner, setting)), shape(&pot), &mut state, ROOM_K, P_PA, step_s)
                .expect("step");
            boiled += s.boiled_kg;
            assert!((state.temp_k - expected_k).abs() < 1.0e-6, "step {i}: {} K vs {expected_k} K", state.temp_k);
            let rel = |a: f64, b: f64| (a - b).abs() / b.abs().max(1.0);
            assert!(rel(s.gas_w, trace.gas_w[i]) < 1.0e-9, "gas at step {i}");
            assert!(rel(s.room_w, trace.room_heat_w[i]) < 1.0e-6, "room heat at step {i}");
            assert!((s.vapour_kg_s - trace.vapour_kg_s[i]).abs() < 1.0e-9, "steam at step {i}");
        }
        assert!((boiled - trace.totals.boiled_off_kg).abs() < 1.0e-6);
        // Half an hour at 80 % on a 35,000 BTU/h burner brings 12 kg of water to the boil.
        assert!((state.temp_k - trace.medium_k[trace.medium_k.len() - 1]).abs() < 1.0e-6);
        assert!(boiled > 0.0, "the pot should be boiling by now");
    }

    /// Off the burner a pot only loses heat, through FrankenSim's lid and side-wall losses.
    #[test]
    fn a_carried_pot_cools() {
        let pot = stockpot();
        let mut state = PotState { temp_k: 360.0, water_kg: 6.0, solids_j_k: 4.2 * 500.0 + 2.0 * 3600.0 };
        let s = step_pot(None, shape(&pot), &mut state, ROOM_K, P_PA, 1.0).expect("step");
        assert!(s.gas_w == 0.0 && s.pot_w == 0.0 && s.loss_w > 0.0);
        assert!(state.temp_k < 360.0 && state.temp_k > 359.9, "{}", state.temp_k);
        assert_eq!(state.water_kg, 6.0);
    }

    /// A dry pot on the flame heats past the boil at the steel's own capacity; a small charge boils off.
    #[test]
    fn dry_and_small_charges() {
        let pot = stockpot();
        let burner = Burner::new(10_250.0, 0.0, pot.diameter_m, ROOM_K, P_PA).expect("burner");
        let mut dry = PotState { temp_k: 368.0, water_kg: 0.0, solids_j_k: 1.2 * 500.0 };
        step_pot(Some((&burner, 1.0)), shape(&pot), &mut dry, ROOM_K, P_PA, 1.0).expect("dry step");
        assert!(dry.temp_k > 373.0, "{}", dry.temp_k);
        let mut small = PotState { temp_k: 372.0, water_kg: 0.118, solids_j_k: 1.2 * 500.0 };
        let mut boiled = 0.0;
        for _ in 0..120 {
            if small.water_kg <= 0.0 {
                break;
            }
            boiled += step_pot(Some((&burner, 1.0)), shape(&pot), &mut small, ROOM_K, P_PA, 1.0)
                .expect("small step")
                .boiled_kg;
        }
        assert!((boiled + small.water_kg - 0.118).abs() < 1.0e-12, "mass books");
        assert!(boiled > 0.0);
    }

    /// A wet charge too small for one step's heat boils dry inside the step: the last water leaves as
    /// steam and the remaining heat takes the steel past the boil. The step's energy books close.
    #[test]
    fn boiling_dry_within_a_step_keeps_its_energy() {
        let pot = stockpot();
        let burner = Burner::new(10_250.0, 0.0, pot.diameter_m, ROOM_K, P_PA).expect("burner");
        // 0.1 g: its latent heat (about 0.23 kJ) is far under the 3 kJ or so a full flame puts into a pot
        // near the boil in one second.
        let (t0, water0, solids) = (373.0, 1.0e-4, 1.2 * 500.0);
        let mut state = PotState { temp_k: t0, water_kg: water0, solids_j_k: solids };
        let (dt, sh) = (1.0, shape(&pot));
        let s = step_pot(Some((&burner, 1.0)), sh, &mut state, ROOM_K, P_PA, dt).expect("step");
        assert_eq!(state.water_kg, 0.0);
        assert!((s.boiled_kg - water0).abs() < 1e-15);
        assert!(state.temp_k > s.boiling_k, "{} K", state.temp_k);
        // Net heat into the pot = water's sensible rise to the boil + its latent heat + the steel's
        // and food's whole rise.
        let (t_boil, h_fg) = saturation(P_PA).expect("saturation");
        let load = PotLoad::new(P_PA, water0, 1.0, solids, t0).expect("load");
        let into_pot_j = dt * (s.pot_w - s.loss_w);
        let accounted_j = load.enthalpy_j(t_boil).expect("h") + water0 * h_fg + solids * (state.temp_k - t_boil);
        assert!((into_pot_j - accounted_j).abs() < 1e-9 * into_pot_j, "{into_pot_j} J vs {accounted_j} J");
    }

    /// The burner's flame solve is the cost of a step; measure it (printed, not asserted).
    #[test]
    fn step_cost() {
        let pot = stockpot();
        let burner = Burner::new(10_250.0, 0.0, pot.diameter_m, ROOM_K, P_PA).expect("burner");
        let mut state = PotState { temp_k: ROOM_K, water_kg: 12.0, solids_j_k: 2_100.0 };
        let t0 = std::time::Instant::now();
        for _ in 0..600 {
            step_pot(Some((&burner, 0.7)), shape(&pot), &mut state, ROOM_K, P_PA, 1.0).expect("step");
        }
        println!("step_pot with the flame: {:.1} us per step", t0.elapsed().as_secs_f64() / 600.0 * 1e6);
    }
}

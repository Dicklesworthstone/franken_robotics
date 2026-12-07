//! The commissary's twin-vat gas fryer (`fryer-twin-1`: 35.2 kW, two 50 lb vats).
//!
//! Each vat is FrankenSim's `FryerRun` (the `fs-multiphase` deep-fryer vat over its stratified cold
//! zone, its losses from the free surface and frypot walls, the oil card's aging, an on/off thermostat
//! with a lagged sensor, and frozen fries as porous food bodies in the baskets), sized as FrankenSim's
//! 50 lb fryer preset and the ASTM F1361 record's vat, with FrankenSim's UL 197 high-limit cutout
//! (`fs-kitchen`) on its oil.
//!
//! The gas side: FrankenSim has no immersion-tube heat exchanger, so the heat a firing burner puts into
//! the oil is its fuel's heat less what the flue carries away. The flue is FrankenSim's GRI-Mech 3.0
//! adiabatic-flame equilibrium of methane at the burner's excess air, cooled to the temperature it
//! leaves the tubes at; its enthalpy is the products' JANAF enthalpy. Two estimates, named:
//! 50 % excess air (equivalence ratio 0.67, atmospheric tube burners run 40-70 %) and a flue leaving
//! the tubes at 700 K. In-tube convection and gas radiation are not modelled, so the efficiency does
//! not change with the oil's temperature; the gap is stated, not hidden.

use fs_gas::burner::{
    BurnerFuel, BurnerThermochemBank, KITCHEN_GAS_SPECIES_COUNT, SLOT_CH4, SLOT_CO, SLOT_CO2, SLOT_H2O,
    SLOT_N2, SLOT_O2,
};
use fs_multiphase::OilCardV1;
use fs_qty::Temperature;
use fs_thermochem::water::if97::If97SaturationPair;

use crate::interlock::HighLimit;
use crate::kitchen_appliance::{
    ApplianceResult, FRYPOT_SHEET_14GA_M, FoodLoad, FryerRun, FryerSpec, INCH_M, LoadEnd, f_to_k, with_cx,
};
use crate::kitchen_food::{ClosureFamily, FoodCard, FoodGeometry, FoodSpec};
use crate::record::{parse, rec_num};

/// FrankenSim's F1361 reference: a 17 kW, 50 lb electric open fryer (FSTC): the vat's size and the
/// heavy-load fries.
pub const F1361_RECORD: &str = include_str!(
    "../../../../frankensim/data/kitchens/references/astm-f1361/f1361-electric-fryer-17kw-50lb.json"
);
/// The frozen shoestring fry card FrankenSim's F1361 grade cooks.
pub const FRY_CARD: &str = include_str!(
    "../../../../frankensim/data/matdb/kitchen-v1/foods/potato-fry-shoestring-frozen/constitutive.tsv"
);
/// FrankenSim's 50 lb fryer preset (`kx_fryer_01_commercial_fryers.fsim.json`): oil above and below
/// the heat exchanger [kg].
pub const ACTIVE_OIL_KG: f64 = 18.0;
pub const COLDZONE_OIL_KG: f64 = 4.7;
/// The F1361 grade's idle thermostat: differential [K] and sensor lag [s].
pub const DIFFERENTIAL_K: f64 = 6.0 / 1.8;
pub const SENSOR_TAU_S: f64 = 30.0;
/// The F1361 grade's fries: card cells and length [m]. Their oil-side coefficient is the vat's, from
/// the load's own steam (FrankenSim's fryer since `frankensim-jm0o9.2.8`).
const FRY_CELLS: usize = 8;
const FRY_LENGTH_M: f64 = 3.0 * INCH_M;
/// Estimates of the gas side (see the module doc).
pub const EQUIVALENCE_RATIO: f64 = 0.67;
pub const FLUE_EXIT_K: f64 = 700.0;
const M_H2O_KG_MOL: f64 = 0.018_015;
const M_CH4_KG_MOL: f64 = 0.016_043;

/// How much of a firing burner's gas reaches the oil.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GasSide {
    /// Adiabatic flame temperature at the burner's excess air [K].
    pub flame_k: f64,
    /// Heat into the oil over the gas burned, higher heating value.
    pub efficiency_hhv: f64,
    /// Higher over lower heating value of the fuel.
    pub hhv_over_lhv: f64,
}

/// The gas side of a methane tube burner at site pressure `p_pa` (see the module doc).
///
/// # Errors
/// FrankenSim's burner bank or IF97 refuses.
pub fn gas_side(p_pa: f64) -> Result<GasSide, String> {
    let bank = BurnerThermochemBank::new().map_err(|e| format!("GRI-Mech 3.0 bank: {e:?}"))?;
    let mut fuel_y = [0.0; KITCHEN_GAS_SPECIES_COUNT];
    fuel_y[SLOT_CH4] = 1.0;
    let lhv = bank.lhv_j_kg(&fuel_y).map_err(|e| format!("methane LHV: {e:?}"))?;
    let sat25 = If97SaturationPair::at_temperature(Temperature::new(298.15)).map_err(|e| format!("IF97 at 25 C: {e:?}"))?;
    let h_fg_25 = sat25.vapor().specific_enthalpy().value() - sat25.liquid().specific_enthalpy().value();
    let hhv_over_lhv = 1.0 + 2.0 * M_H2O_KG_MOL / M_CH4_KG_MOL * h_fg_25 / lhv;
    let flame = bank
        .adiabatic_flame_equilibrium(BurnerFuel::Methane, EQUIVALENCE_RATIO, 300.0, p_pa, || false)
        .map_err(|e| format!("adiabatic flame: {e:?}"))?;
    let mut y = [0.0; KITCHEN_GAS_SPECIES_COUNT];
    y[SLOT_CO2] = flame.y_co2;
    y[SLOT_H2O] = flame.y_h2o;
    y[SLOT_N2] = flame.y_n2;
    y[SLOT_O2] = flame.y_o2;
    y[SLOT_CO] = flame.y_co;
    let sum: f64 = y.iter().sum();
    for v in &mut y {
        *v /= sum;
    }
    let h = |t: f64| bank.specific_enthalpy_janaf_j_kg(t, &y).map_err(|e| format!("flue enthalpy at {t} K: {e:?}"));
    // Products at the flame hold the reactants' enthalpy; cooled to 300 K they have given the fuel's
    // lower heating value. The oil takes the part down to the flue's exit.
    let to_oil = (h(flame.temperature_k)? - h(FLUE_EXIT_K)?) / (h(flame.temperature_k)? - h(300.0)?);
    Ok(GasSide {
        flame_k: flame.temperature_k,
        efficiency_hhv: to_oil / hhv_over_lhv,
        hhv_over_lhv,
    })
}

/// One vat as FrankenSim's fryer model needs it, its burner putting `oil_w` into the oil.
///
/// # Errors
/// The F1361 record lacks a field.
pub fn vat_spec(oil_w: f64, setpoint_k: f64) -> Result<FryerSpec, String> {
    let r = parse("f1361-electric-fryer-17kw-50lb", F1361_RECORD)?;
    let n = |p: &str| rec_num(&r, p);
    Ok(FryerSpec {
        rated_w: oil_w,
        element_rated_v: 208.0,
        supply_v: 208.0,
        active_oil_kg: ACTIVE_OIL_KG,
        coldzone_oil_kg: COLDZONE_OIL_KG,
        vat_width_m: n("appliance.vat_width_in")? * INCH_M,
        vat_depth_m: n("appliance.vat_depth_in")? * INCH_M,
        vat_height_m: n("appliance.vat_height_in")? * INCH_M,
        setpoint_k,
        frypot_sheet_m: FRYPOT_SHEET_14GA_M,
        thermostat_differential_k: DIFFERENTIAL_K,
        sensor_tau_s: SENSOR_TAU_S,
        oil: OilCardV1::canola_refined(),
    })
}

/// What one fryer step did, both vats.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FryerStep {
    pub oil_k: [f64; 2],
    /// Gas burned, higher heating value [W].
    pub gas_w: f64,
    /// Heat into the oil [W].
    pub oil_w: f64,
    /// Flue heat to the room [W].
    pub flue_w: f64,
    /// UL 197 high limits tripped.
    pub tripped: [bool; 2],
    /// Baskets lifted this step: how many, and the last one's core [K] and water lost.
    pub lifted: usize,
    pub lifted_core_k: f64,
    pub lifted_water_loss: f64,
}

/// The twin-vat gas fryer.
pub struct GasFryer {
    vats: [FryerRun; 2],
    limits: [HighLimit; 2],
    burner_gas_w: f64,
    burner_oil_w: f64,
    pub gas: GasSide,
    loads: usize,
    seed: u64,
}

impl GasFryer {
    /// The installed fryer, both vats cold at room `room_k`, its rating `rated_w` shared by the vats,
    /// switched on and holding `setpoint_k`.
    ///
    /// # Errors
    /// The records, the flame or FrankenSim's vat refuses.
    pub fn new(rated_w: f64, setpoint_k: f64, room_k: f64, p_pa: f64) -> ApplianceResult<Self> {
        let gas = gas_side(p_pa)?;
        let burner_gas_w = 0.5 * rated_w;
        let burner_oil_w = burner_gas_w * gas.efficiency_hhv;
        let spec = vat_spec(burner_oil_w, setpoint_k)?;
        let mut a = FryerRun::new(&spec, room_k, p_pa)?;
        let mut b = FryerRun::new(&spec, room_k, p_pa)?;
        a.switch(true);
        b.switch(true);
        Ok(Self {
            vats: [a, b],
            limits: [HighLimit::ul197_fryer(room_k)?, HighLimit::ul197_fryer(room_k)?],
            burner_gas_w,
            burner_oil_w,
            gas,
            loads: 0,
            seed: 1_361,
        })
    }

    /// Oil temperature of vat `v` [K].
    #[must_use]
    pub fn oil_k(&self, v: usize) -> f64 {
        self.vats[v.min(1)].oil_k()
    }

    /// Switch vat `v` on or off.
    pub fn switch(&mut self, v: usize, on: bool) {
        self.vats[v.min(1)].switch(on);
    }

    /// Drop `mass_kg` of the F1361 grade's frozen fries into basket `basket` of vat `v`; they come out
    /// at 30 % weight loss, the grade's end point.
    ///
    /// # Errors
    /// The record or card, or FrankenSim's fryer refuses the load.
    pub fn drop_fries(&mut self, v: usize, basket: usize, mass_kg: f64) -> ApplianceResult<()> {
        let r = parse("f1361-electric-fryer-17kw-50lb", F1361_RECORD)?;
        let card = FoodCard::parse("potato-fry-shoestring-frozen", FRY_CARD)?;
        let load = FoodLoad {
            at_s: 0.0,
            duration_s: 0.0,
            basket,
            food: FoodSpec {
                card,
                family: ClosureFamily::PlantTissue,
                geometry: FoodGeometry::Cylinder {
                    radius_m: 0.5 * rec_num(&r, "heavy_load.fries_cut_in")? * INCH_M,
                    length_m: FRY_LENGTH_M,
                },
                n_cells: FRY_CELLS,
            },
            mass_kg,
            t0_k: f_to_k(rec_num(&r, "heavy_load.fries_initial_f")?),
        };
        self.loads += 1;
        self.vats[v.min(1)].drop_in(self.loads, &load, LoadEnd::MassLoss(0.30))
    }

    /// One step of `dt_s` holding `setpoint_k` in both vats.
    ///
    /// # Errors
    /// FrankenSim's vat, food or interlock refuses.
    pub fn step(&mut self, dt_s: f64, setpoint_k: f64) -> ApplianceResult<FryerStep> {
        let mut out = FryerStep {
            oil_k: [0.0; 2],
            gas_w: 0.0,
            oil_w: 0.0,
            flue_w: 0.0,
            tripped: [false; 2],
            lifted: 0,
            lifted_core_k: f64::NAN,
            lifted_water_loss: f64::NAN,
        };
        self.seed += 1;
        for v in 0..2 {
            let enabled = self.limits[v].sense(self.vats[v].oil_k(), dt_s)?;
            if !enabled {
                self.vats[v].switch(false);
            }
            let seed = self.seed;
            let lifted = with_cx(seed, |cx| self.vats[v].step(dt_s, setpoint_k, cx))?;
            let heater_w = self.vats[v].trace().electric_w.last().copied().unwrap_or(0.0);
            let firing = heater_w / self.burner_oil_w;
            out.oil_w += heater_w;
            out.gas_w += firing * self.burner_gas_w;
            out.oil_k[v] = self.vats[v].oil_k();
            out.tripped[v] = self.limits[v].tripped();
            for l in &lifted {
                out.lifted += 1;
                out.lifted_core_k = l.body.core_k();
                out.lifted_water_loss = l.body.water_loss_fraction();
            }
        }
        out.flue_w = out.gas_w - out.oil_w;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FrankenSim's flame and JANAF enthalpies give a gas side in the physical range.
    #[test]
    fn the_gas_side_is_physical() {
        let g = gas_side(101_325.0).expect("gas side");
        println!("gas fryer: flame {:.0} K, {:.1} % of the gas (HHV) into the oil, HHV/LHV {:.4}", g.flame_k, 100.0 * g.efficiency_hhv, g.hhv_over_lhv);
        assert!(g.flame_k > 1_500.0 && g.flame_k < 2_100.0);
        assert!((g.hhv_over_lhv - 1.109).abs() < 0.01, "methane HHV/LHV is about 1.109");
        assert!(g.efficiency_hhv > 0.3 && g.efficiency_hhv < 0.85);
    }

    /// Both vats preheat to their 350 F setpoint and hold it; a 1.5 lb basket of frozen fries drops
    /// the oil, cooks to 30 % weight loss and comes out; the gas books close.
    #[test]
    fn preheats_fries_and_recovers() {
        let setpoint = 455.37;
        let mut f = GasFryer::new(35_200.0, setpoint, 295.15, 101_325.0).expect("fryer");
        let mut t = 0;
        while (f.oil_k(0) < setpoint - 5.0 || f.oil_k(1) < setpoint - 5.0) && t < 3_600 {
            let s = f.step(1.0, setpoint).expect("preheat");
            assert!((s.gas_w - s.oil_w - s.flue_w).abs() < 1e-9);
            t += 1;
        }
        println!("gas fryer preheat to within 5 K of 350 F: {t} s");
        assert!(t < 3_600);
        for _ in 0..600 {
            f.step(1.0, setpoint).expect("idle");
        }
        f.drop_fries(0, 0, 0.68).expect("fries");
        let low = f.oil_k(0);
        let mut lifted = 0;
        let mut min_oil = low;
        for _ in 0..900 {
            let s = f.step(1.0, setpoint).expect("fry");
            min_oil = min_oil.min(s.oil_k[0]);
            lifted += s.lifted;
            if lifted > 0 {
                println!("fries out: core {:.1} K, water lost {:.2}", s.lifted_core_k, s.lifted_water_loss);
                break;
            }
        }
        assert!(min_oil < low - 3.0, "the frozen load pulls the oil down: {min_oil} K from {low} K");
        assert_eq!(lifted, 1, "the basket comes out at 30 % weight loss within 15 min");
        assert!(!f.limits[0].tripped());
    }
}

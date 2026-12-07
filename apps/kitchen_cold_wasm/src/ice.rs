//! The commissary's ice machine, stepped live by FrankenSim's ice-harvester cycle.
//!
//! The machine is `kitchen_cold`'s ice-machine section made live: the `fs-multiphase`
//! `IceHarvesterComponent` (a Peng-Robinson vapour-compression cycle on the commissary's R-404A
//! cuber) gives the evaporator duty and the compressor draw at the condenser's air, and the harvest
//! is that duty over the enthalpy from the inlet water to ice at the bin temperature (Choi-Okos 1986,
//! `fs-thermochem`), as `kitchen_cold`'s `ice_json` computes it. The bin fills, the crew scoops from
//! it, and it melts slowly through its walls.

use fs_multiphase::{ClosedCycleSummaryV1, IceHarvesterComponent, IceHarvesterConfig};
use fs_ports::component::RefrigerantSpecies;
use fs_thermochem::caloric::proximate::{ChoiOkosTable, ICE_POINT_K};

/// The machine's cycle and bin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IceMachineSpec {
    pub t_evap_k: f64,
    pub superheat_k: f64,
    pub subcooling_k: f64,
    pub ua_cond_w_k: f64,
    pub swept_m3_s: f64,
    pub eta_isentropic: f64,
    pub eta_motor: f64,
    pub clearance_ratio: f64,
    pub fouling: f64,
    pub t_ice_bin_k: f64,
    pub bin_kg: f64,
    /// Bin walls' conductance to the kitchen [W/K] (estimate).
    pub bin_ua_w_k: f64,
    /// Condenser fan and water pump while making ice [W] (estimates).
    pub fan_w: f64,
    pub pump_w: f64,
    /// Water purged per kilogram harvested (estimate: a batch cuber's dump).
    pub purge_fraction: f64,
    /// The machine restarts when the bin falls below this fraction of full (its bin control).
    pub restart_fraction: f64,
}

/// The commissary's 30 in air-cooled cuber on its bin as FrankenSim's own commissary cold request
/// sets its cycle up (fs-cli `tests/kitchen_cold.rs`, `ice_machine`: R-404A, -15 C evaporator,
/// 250 kg bin at -5 C). Estimates, named: the bin's walls (1.5 W/K, about 2 in of foam over the
/// archetype's 0.70 x 0.78 x 1.05 m bin), a 150 W condenser fan and 40 W water pump, a 20 % purge,
/// and a restart at 90 % full.
#[must_use]
pub const fn commissary_cuber() -> IceMachineSpec {
    IceMachineSpec {
        t_evap_k: 258.15,
        superheat_k: 6.0,
        subcooling_k: 4.0,
        ua_cond_w_k: 210.0,
        swept_m3_s: 1.15e-3,
        eta_isentropic: 0.72,
        eta_motor: 0.88,
        clearance_ratio: 0.045,
        fouling: 0.0,
        t_ice_bin_k: 268.15,
        bin_kg: 250.0,
        bin_ua_w_k: 1.5,
        fan_w: 150.0,
        pump_w: 40.0,
        purge_fraction: 0.2,
        restart_fraction: 0.9,
    }
}

/// What one step did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IceStep {
    /// Ice made [kg/s] (0 when the bin is full or the machine is off).
    pub harvest_kg_s: f64,
    /// Ice in the bin after the step [kg].
    pub ice_kg: f64,
    /// The machine is making ice.
    pub running: bool,
    pub compressor_w: f64,
    /// Electric draw: compressor, condenser fan and water pump while running [W].
    pub electric_w: f64,
    /// Heat the condenser gives the kitchen [W].
    pub rejected_w: f64,
    /// Potable water drawn [kg/s]: the ice plus the purge.
    pub water_kg_s: f64,
    /// Ice melted in the bin [kg/s].
    pub melt_kg_s: f64,
    /// The bin is full.
    pub bin_full: bool,
}

/// An ice machine in the kitchen.
pub struct IceMachine {
    pub spec: IceMachineSpec,
    machine: IceHarvesterComponent,
    table: ChoiOkosTable,
    duty_at: Option<(u64, ClosedCycleSummaryV1)>,
    /// Ice in the bin [kg].
    pub ice_kg: f64,
    running: bool,
    /// Ice made, scooped and melted since it was built [kg], and electricity [J].
    pub made_kg: f64,
    pub scooped_kg: f64,
    pub melted_kg: f64,
    pub electric_j: f64,
}

impl IceMachine {
    /// The machine with `ice_kg` in its bin.
    ///
    /// # Errors
    /// FrankenSim refuses the cycle.
    pub fn new(spec: IceMachineSpec, ice_kg: f64) -> Result<Self, String> {
        let machine = IceHarvesterComponent::new(IceHarvesterConfig {
            species: RefrigerantSpecies::R404A,
            t_evap_k: spec.t_evap_k,
            suction_superheat_k: spec.superheat_k,
            subcooling_k: spec.subcooling_k,
            ua_cond_clean_w_k: spec.ua_cond_w_k,
            swept_volume_m3_s: spec.swept_m3_s,
            eta_isentropic: spec.eta_isentropic,
            eta_motor: spec.eta_motor,
            clearance_ratio: spec.clearance_ratio,
            t_ice_bin_k: spec.t_ice_bin_k,
            max_bin_capacity_kg: spec.bin_kg,
        })
        .map_err(|e| format!("ice machine: {e}"))?;
        let ice_kg = ice_kg.clamp(0.0, spec.bin_kg);
        Ok(Self {
            spec,
            machine,
            table: ChoiOkosTable::ashrae_1986(),
            duty_at: None,
            ice_kg,
            running: ice_kg < spec.bin_kg,
            made_kg: 0.0,
            scooped_kg: 0.0,
            melted_kg: 0.0,
            electric_j: 0.0,
        })
    }

    /// The cycle at condenser air `air_k`.
    ///
    /// # Errors
    /// The cycle refuses the temperature.
    pub fn cycle(&mut self, air_k: f64) -> Result<ClosedCycleSummaryV1, String> {
        if let Some((bits, d)) = self.duty_at
            && bits == air_k.to_bits()
        {
            return Ok(d);
        }
        let d = self
            .machine
            .evaluate_cycle(air_k, self.spec.fouling)
            .map_err(|e| format!("ice machine cycle at {air_k:.2} K: {e}"))?;
        self.duty_at = Some((air_k.to_bits(), d));
        Ok(d)
    }

    /// Enthalpy from inlet water at `water_k` to ice at the bin temperature [J/kg], as `kitchen_cold`
    /// takes it.
    #[must_use]
    pub fn ice_enthalpy_j_kg(&self, water_k: f64) -> f64 {
        self.table.water_enthalpy_0c_ref(water_k - ICE_POINT_K)
            - self.table.ice_enthalpy_0c_ref(self.spec.t_ice_bin_k - ICE_POINT_K)
    }

    /// Ice made a day at condenser air `air_k` and inlet water `water_k` [kg], `kitchen_cold`'s
    /// `harvest_kg_per_day`.
    ///
    /// # Errors
    /// The cycle refuses the temperature.
    pub fn harvest_kg_per_day(&mut self, air_k: f64, water_k: f64) -> Result<f64, String> {
        let q = self.cycle(air_k)?.q_evap_w;
        Ok(q * 86_400.0 / self.ice_enthalpy_j_kg(water_k))
    }

    /// One step of `dt_s` at condenser air `air_k` and inlet water `water_k`, the crew scooping
    /// `scoop_kg` out, the machine switched on or off.
    ///
    /// # Errors
    /// A bad input, or the cycle refuses the temperature.
    pub fn step(&mut self, dt_s: f64, air_k: f64, water_k: f64, scoop_kg: f64, on: bool) -> Result<IceStep, String> {
        if !(dt_s.is_finite() && dt_s > 0.0 && scoop_kg.is_finite() && scoop_kg >= 0.0) {
            return Err(format!("ice machine step {dt_s} s or scoop {scoop_kg} kg refused"));
        }
        let scooped = scoop_kg.min(self.ice_kg);
        self.ice_kg -= scooped;
        self.scooped_kg += scooped;
        // Bin control: off when full, back on below the restart level.
        if self.ice_kg >= self.spec.bin_kg {
            self.running = false;
        } else if self.ice_kg <= self.spec.restart_fraction * self.spec.bin_kg {
            self.running = true;
        }
        let fusion = self.table.latent_heat_fusion(0.0);
        let melt_kg_s = (self.spec.bin_ua_w_k * (air_k - ICE_POINT_K).max(0.0) / fusion).min(self.ice_kg / dt_s);
        let mut out = IceStep { melt_kg_s, ..IceStep::default() };
        if self.running && on {
            let c = self.cycle(air_k)?;
            let harvest = c.q_evap_w / self.ice_enthalpy_j_kg(water_k);
            let made = (harvest * dt_s).min(self.spec.bin_kg - self.ice_kg + melt_kg_s * dt_s);
            out.harvest_kg_s = made / dt_s;
            out.running = true;
            out.compressor_w = c.w_comp_w;
            out.electric_w = c.w_comp_w + self.spec.fan_w + self.spec.pump_w;
            out.rejected_w = c.q_evap_w + c.w_comp_w;
            out.water_kg_s = out.harvest_kg_s * (1.0 + self.spec.purge_fraction);
            self.made_kg += made;
        }
        self.ice_kg += (out.harvest_kg_s - melt_kg_s) * dt_s;
        self.melted_kg += melt_kg_s * dt_s;
        self.electric_j += out.electric_w * dt_s;
        out.ice_kg = self.ice_kg;
        out.bin_full = self.ice_kg >= self.spec.bin_kg - 1e-9;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AHRI 810 rating air and water, as FrankenSim's commissary request names them.
    const RATING_AIR_K: f64 = 294.261;
    const RATING_WATER_K: f64 = 283.15;

    /// The harvest is `kitchen_cold`'s: the cycle's duty over water-to-ice enthalpy; a warmer
    /// kitchen makes less ice, as FrankenSim's own commissary test asserts of its summer hour.
    #[test]
    fn harvest_follows_frankensims_cuber() {
        let mut m = IceMachine::new(commissary_cuber(), 0.0).expect("machine");
        let rated = m.harvest_kg_per_day(RATING_AIR_K, RATING_WATER_K).expect("rated");
        let hot = m.harvest_kg_per_day(305.0, 297.0).expect("hot");
        let c = m.cycle(RATING_AIR_K).expect("cycle");
        let kwh_per_100lb = c.w_comp_w * 24.0 / 1e3 / (rated / 0.453_592_37 / 100.0);
        println!("rated {rated:.0} kg/day ({:.0} lb), hot {hot:.0} kg/day, compressor {:.0} W, {kwh_per_100lb:.2} kWh/100 lb", rated / 0.453_592_37, c.w_comp_w);
        assert!(hot < rated && rated > 0.0);
    }

    /// The bin fills to its capacity and stops the machine; scooping restarts it below 90 %; mass
    /// is kept: made less scooped less melted is what the bin holds.
    #[test]
    fn the_bin_fills_stops_and_restarts() {
        let spec = commissary_cuber();
        let mut m = IceMachine::new(spec, 240.0).expect("machine");
        let mut filled = None;
        for k in 0..600 {
            let s = m.step(60.0, 295.15, 283.15, 0.0, true).expect("step");
            if s.bin_full && filled.is_none() {
                filled = Some(k);
            }
        }
        assert!(filled.is_some(), "the bin fills");
        // Full, it stopped; the bin melts slowly but stays above the restart level within the hour.
        let idle = m.step(60.0, 295.15, 283.15, 0.0, true).expect("idle");
        assert!(!idle.running && idle.ice_kg > spec.restart_fraction * spec.bin_kg, "{idle:?}");
        let s = m.step(60.0, 295.15, 283.15, 40.0, true).expect("scoop");
        assert!(s.running && s.harvest_kg_s > 0.0);
        let held = 240.0 + m.made_kg - m.scooped_kg - m.melted_kg;
        assert!((held - m.ice_kg).abs() < 1e-9, "{held} vs {}", m.ice_kg);
    }
}

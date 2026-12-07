//! FrankenSim's kitchen safety interlocks (`fs-kitchen`), stepped as a twin's own controls.

use fs_kitchen::safety::{DryBoilCutoff, DryBoilState, HighLimitState, HighLimitThermostat};
use fs_ports::component::Component;

use crate::kitchen_appliance::with_cx;

/// A high-limit thermostat (for a fryer, UL 197's latching 450 F cutout) on a sensed temperature.
pub struct HighLimit {
    component: HighLimitThermostat,
    state: HighLimitState,
}

impl HighLimit {
    /// UL 197's latching fryer high limit, healthy at `t0_k`.
    ///
    /// # Errors
    /// FrankenSim refuses the temperature.
    pub fn ul197_fryer(t0_k: f64) -> Result<Self, String> {
        Ok(Self {
            component: HighLimitThermostat::ul197_fryer_latching().map_err(|e| format!("{e:?}"))?,
            state: HighLimitState::healthy(t0_k).map_err(|e| format!("{e:?}"))?,
        })
    }

    /// A latching high limit tripping at `trip_k`, healthy at `t0_k`.
    ///
    /// # Errors
    /// FrankenSim refuses a temperature.
    pub fn latching(trip_k: f64, t0_k: f64) -> Result<Self, String> {
        Ok(Self {
            component: HighLimitThermostat::latching(trip_k).map_err(|e| format!("{e:?}"))?,
            state: HighLimitState::healthy(t0_k).map_err(|e| format!("{e:?}"))?,
        })
    }

    /// Sense `temp_k` over `dt_s`. Returns whether power is enabled.
    ///
    /// # Errors
    /// FrankenSim refuses the step.
    pub fn sense(&mut self, temp_k: f64, dt_s: f64) -> Result<bool, String> {
        let mut next = self.state.clone();
        let mut out = [0.0_f64; 2];
        with_cx(197, |cx| self.component.propose(&self.state, dt_s, &[temp_k], &mut next, &mut out, cx))
            .map_err(|e| format!("high limit: {e:?}"))?;
        self.state = next;
        Ok(!self.state.tripped)
    }

    /// Whether the cutout has tripped.
    #[must_use]
    pub fn tripped(&self) -> bool {
        self.state.tripped
    }

    /// Times it has tripped.
    #[must_use]
    pub fn trips(&self) -> u64 {
        self.state.trip_count
    }
}

/// A boil-dry cutoff on a vessel's liquid mass and temperature (a steam jacket's low-water cutoff).
pub struct DryBoil {
    component: DryBoilCutoff,
    state: DryBoilState,
    /// Diagnostic of the last step: 0 healthy, 1 low mass, 2 over temperature, 3 both.
    pub code: u64,
}

impl DryBoil {
    /// A latching cutoff below `min_mass_kg` of liquid or above `max_temp_k`, healthy holding
    /// `mass_kg` at `temp_k`.
    ///
    /// # Errors
    /// FrankenSim refuses a threshold.
    pub fn latching(min_mass_kg: f64, max_temp_k: f64, mass_kg: f64, temp_k: f64) -> Result<Self, String> {
        Ok(Self {
            component: DryBoilCutoff::new(min_mass_kg, min_mass_kg, max_temp_k, max_temp_k, true)
                .map_err(|e| format!("{e:?}"))?,
            state: DryBoilState::healthy(mass_kg, temp_k).map_err(|e| format!("{e:?}"))?,
            code: 0,
        })
    }

    /// Sense the liquid mass and temperature over `dt_s`. Returns whether power is enabled.
    ///
    /// # Errors
    /// FrankenSim refuses the step.
    pub fn sense(&mut self, mass_kg: f64, temp_k: f64, dt_s: f64) -> Result<bool, String> {
        let mut next = self.state.clone();
        let mut out = [0.0_f64; 2];
        with_cx(3_133, |cx| self.component.propose(&self.state, dt_s, &[mass_kg, temp_k], &mut next, &mut out, cx))
            .map_err(|e| format!("dry-boil cutoff: {e:?}"))?;
        self.state = next;
        self.code = self.state.diagnostic_code;
        Ok(!self.state.tripped)
    }

    /// Whether the cutoff has tripped.
    #[must_use]
    pub fn tripped(&self) -> bool {
        self.state.tripped
    }
}

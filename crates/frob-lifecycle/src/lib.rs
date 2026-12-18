//! Palmgren–Miner mechanical fatigue and Arrhenius thermal aging lifecycle estimator
//! wrapped unconditionally in `frob_ground::GroundResult` (`EvidenceClass::Estimated`)
//! with static `NoAuthorization::VALUE` (`RCB-09`, §31, Layer 5 rank 7).
//!
//! All physical quantities in public signatures are strictly typed via `frob_core::qty`
//! (Rule L-6). Zero `unsafe`, zero stdout/stderr printing (Rule L-7).

#![forbid(unsafe_code)]

use frob_actuate::thermal::ThermalStepOutcome;
use frob_core::auth::NoAuthorization;
use frob_core::evidence::ClaimProduct;
use frob_core::m1_contracts::ModelId;
use frob_core::qty::{Ratio, Temperature, Time, Torque};
use frob_foundry::FoundryBuildPacket;
use frob_ground::GroundResult;

/// Parameterized S-N mechanical fatigue & Arrhenius thermal insulation aging model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LifecycleSpec {
    /// Reference torque rating `tau_ref` corresponding to `reference_cycles`.
    pub reference_torque: Torque,
    /// Fatigue cycles to failure at `reference_torque` (must be `> 0`).
    pub reference_cycles: u64,
    /// Basquin S-N slope exponent `k > 0` (e.g. `3.0` for rolling bearings / gearboxes).
    pub sn_exponent: Ratio,
    /// Reference rated insulation temperature `T_ref` (K) for `reference_thermal_life`.
    pub reference_temperature: Temperature,
    /// Arrhenius halving interval `delta_T` (K, typically `10 K`).
    pub halving_interval: Temperature,
    /// Rated thermal operating duration at `reference_temperature`.
    pub reference_thermal_life: Time,
}

/// One operating duty-cycle bin applied to an actuator / transmission.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DutyCycleBin {
    pub torque: Torque,
    pub temperature: Temperature,
    pub duration: Time,
    pub load_cycles: u64,
}

impl DutyCycleBin {
    /// Build a duty bin directly from a `frob_actuate::thermal::ThermalStepOutcome`.
    #[must_use]
    pub const fn from_thermal_step(
        torque: Torque,
        step: &ThermalStepOutcome,
        duration: Time,
        load_cycles: u64,
    ) -> Self {
        Self {
            torque,
            temperature: step.next_temp,
            duration,
            load_cycles,
        }
    }
}

/// Fleet lifecycle & wear summary carrying static `NoAuthorization::VALUE` and `"reality: no-claim"`.
#[derive(Debug, Clone, PartialEq)]
pub struct LifecycleAssessment {
    pub model_id: Option<ModelId>,
    pub packet_name: Option<String>,
    pub total_cycles: u64,
    pub total_duration: Time,
    pub mechanical_damage: Ratio,
    pub thermal_damage: Ratio,
    pub combined_damage: Ratio,
    pub remaining_life_fraction: Ratio,
    pub retirement_recommended: bool,
    pub authorization: NoAuthorization,
    pub reality_line: &'static str,
}

impl LifecycleAssessment {
    /// Serialize the static `NoAuthorization` block to canonical JSON.
    #[must_use]
    pub fn authorization_json(&self) -> String {
        self.authorization.to_json()
    }
}

/// Evaluate cumulative Palmgren–Miner mechanical fatigue and Arrhenius thermal aging over `bins`,
/// unconditionally returning `GroundResult<LifecycleAssessment>` (`EvidenceClass::Estimated`).
#[must_use]
pub fn evaluate_lifecycle(
    spec: &LifecycleSpec,
    bins: &[DutyCycleBin],
    packet: Option<&FoundryBuildPacket>,
    upstream_claims: &[ClaimProduct],
) -> GroundResult<LifecycleAssessment> {
    let tau_ref = spec.reference_torque.value().abs().max(1e-12);
    let n_ref = (spec.reference_cycles.max(1)) as f64;
    let k = spec.sn_exponent.value().max(1e-6);
    let t_ref = spec.reference_temperature.value();
    let dt_half = spec.halving_interval.value().abs().max(1e-6);
    let life_ref_s = spec.reference_thermal_life.value().max(1e-12);

    let mut total_cycles = 0u64;
    let mut total_s = 0.0;
    let mut d_mech = 0.0;
    let mut d_therm = 0.0;

    for bin in bins {
        total_cycles = total_cycles.saturating_add(bin.load_cycles);
        let dur = bin.duration.value().max(0.0);
        total_s += dur;

        let tau = bin.torque.value().abs();
        if tau > 0.0 && bin.load_cycles > 0 {
            let load_ratio = tau / tau_ref;
            let n_i = n_ref / load_ratio.powf(k);
            if n_i.is_finite() && n_i > 0.0 {
                d_mech += (bin.load_cycles as f64) / n_i;
            }
        }

        if dur > 0.0 {
            let delta_t = (bin.temperature.value() - t_ref).clamp(-120.0, 200.0);
            let accel = 2.0_f64.powf(delta_t / dt_half);
            d_therm += (dur * accel) / life_ref_s;
        }
    }

    let combined = d_mech + d_therm;
    let remaining = (1.0 - combined).clamp(0.0, 1.0);
    let assessment = LifecycleAssessment {
        model_id: packet.map(|p| p.model_id.clone()),
        packet_name: packet.map(|p| p.packet_name.clone()),
        total_cycles,
        total_duration: Time::new(total_s),
        mechanical_damage: Ratio::new(d_mech),
        thermal_damage: Ratio::new(d_therm),
        combined_damage: Ratio::new(combined),
        remaining_life_fraction: Ratio::new(remaining),
        retirement_recommended: combined >= 1.0,
        authorization: NoAuthorization::VALUE,
        reality_line: "reality: no-claim",
    };
    GroundResult::estimated(assessment, upstream_claims)
}

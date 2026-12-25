//! Bounded morphology + controller co-synthesis search backed by 8-stage `design check`
//! and static `NoAuthorization` (`RCB-09`, §25, §28, Layer 5 rank 5).
//!
//! All physical quantities in public signatures are strictly typed via `frob_core::qty`
//! (Rule L-6). Zero `unsafe`, zero stdout/stderr printing (Rule L-7).

#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::fmt;

use frob_actuate::envelope::MotorEnvelope;
use frob_analyze::{DesignCheckInput, DesignCheckReport, run_design_check_8_stage};
use frob_control::{PdGains, propose_pd_torques};
use frob_core::auth::NoAuthorization;
use frob_core::m1_contracts::ModelId;
use frob_core::qty::{Force, FrictionCoefficient, Length, Torque};
use frob_design::{
    DesignDiagnostic, FieldValue, LensError, SiUnit, parse_fbot, put_field, render_canonical_fbot,
};
use frob_model::threshold_cart_model;

/// Errors emitted during bounded co-synthesis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SynthError {
    Parse(DesignDiagnostic),
    Lens(LensError),
    EmptyGrid(&'static str),
}

impl fmt::Display for SynthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(e) => write!(f, "co-synthesis .fbot parse error: {e}"),
            Self::Lens(e) => write!(f, "co-synthesis lens error: {e}"),
            Self::EmptyGrid(name) => write!(f, "co-synthesis candidate grid `{name}` is empty"),
        }
    }
}

impl std::error::Error for SynthError {}

/// Specification of a bounded morphology + controller co-synthesis search.
#[derive(Debug, Clone)]
pub struct CoSynthesisSpec {
    pub base_fbot_source: String,
    pub motor: MotorEnvelope,
    pub wheel_radius_candidates: Vec<Length>,
    pub axle_torque_candidates: Vec<Torque>,
    pub gain_candidates: Vec<PdGains>,
    pub lip_height: Length,
    pub front_axle_load: Force,
    pub friction: FrictionCoefficient,
    pub max_torque_budget: Torque,
}

/// One evaluated `(morphology, controller)` co-design candidate.
#[derive(Debug, Clone, PartialEq)]
pub struct CoDesignCandidate {
    pub wheel_radius: Length,
    pub axle_torque: Torque,
    pub gains: PdGains,
    pub canonical_fbot: String,
    pub model_id: Option<ModelId>,
    pub feasible: bool,
    pub report: DesignCheckReport,
}

/// Ranked co-synthesis output carrying static `NoAuthorization::VALUE` (`INV-SAFE-05`).
#[derive(Debug, Clone, PartialEq)]
pub struct CoSynthesisReport {
    pub evaluated_count: usize,
    pub feasible_count: usize,
    pub best_feasible: Option<CoDesignCandidate>,
    pub candidates: Vec<CoDesignCandidate>,
    pub authorization: NoAuthorization,
    pub reality_line: &'static str,
}

impl CoSynthesisReport {
    /// Serialize the static `NoAuthorization` block to canonical JSON.
    #[must_use]
    pub fn authorization_json(&self) -> String {
        self.authorization.to_json()
    }
}

/// Run deterministic bounded co-synthesis over `(wheel_radius, axle_torque, gains)`.
///
/// Ranks feasible candidates deterministically by lowest required `axle_torque`, then
/// smallest `wheel_radius`, then lowest proportional gain `kp`.
pub fn run_bounded_co_synthesis(spec: &CoSynthesisSpec) -> Result<CoSynthesisReport, SynthError> {
    if spec.wheel_radius_candidates.is_empty() {
        return Err(SynthError::EmptyGrid("wheel_radius_candidates"));
    }
    if spec.axle_torque_candidates.is_empty() {
        return Err(SynthError::EmptyGrid("axle_torque_candidates"));
    }
    if spec.gain_candidates.is_empty() {
        return Err(SynthError::EmptyGrid("gain_candidates"));
    }

    let base_doc = parse_fbot(&spec.base_fbot_source).map_err(SynthError::Parse)?;
    // Validate base_doc lens field presence and dimensional compatibility once up front
    // so invalid grid candidates (e.g. NaN or mm-overflow) mark only themselves infeasible.
    let _ = put_field(
        &base_doc,
        "wheel_radius",
        FieldValue::new(1.0, SiUnit::Millimeter),
    )
    .map_err(SynthError::Lens)?;
    let _ = put_field(
        &base_doc,
        "axle_torque",
        FieldValue::new(1.0, SiUnit::NewtonMeter),
    )
    .map_err(SynthError::Lens)?;
    let base_canonical = render_canonical_fbot(&base_doc);
    let chassis_mass = base_doc.mass_param("chassis_mass");
    let spec_valid = spec.lip_height.value().is_finite()
        && spec.lip_height.value() >= 0.0
        && spec.front_axle_load.value().is_finite()
        && spec.front_axle_load.value() > 0.0
        && spec.friction.value().is_finite()
        && spec.friction.value() > 0.0
        && spec.max_torque_budget.value().is_finite()
        && spec.max_torque_budget.value() > 0.0;
    let mut candidates = Vec::with_capacity(
        spec.wheel_radius_candidates.len()
            * spec.axle_torque_candidates.len()
            * spec.gain_candidates.len(),
    );

    for &radius in &spec.wheel_radius_candidates {
        let radius_mm = radius.value() * 1000.0;
        let radius_valid =
            radius.value().is_finite() && radius.value() > 0.0 && radius_mm.is_finite();
        let doc_r = if radius_valid {
            Some(
                put_field(
                    &base_doc,
                    "wheel_radius",
                    FieldValue::new(radius_mm, SiUnit::Millimeter),
                )
                .map_err(SynthError::Lens)?,
            )
        } else {
            None
        };
        for &torque in &spec.axle_torque_candidates {
            let torque_valid = torque.value().is_finite()
                && torque.value() > 0.0
                && (!spec_valid || torque.value() <= spec.max_torque_budget.value());
            let (canonical_fbot, model_id, base_report) = if let Some(ref doc_r) = doc_r
                && torque_valid
            {
                let doc_rt = put_field(
                    doc_r,
                    "axle_torque",
                    FieldValue::new(torque.value(), SiUnit::NewtonMeter),
                )
                .map_err(SynthError::Lens)?;
                let canonical_fbot = render_canonical_fbot(&doc_rt);
                let model_id = chassis_mass
                    .and_then(|m| threshold_cart_model(&doc_rt.name, radius, m).ok())
                    .map(|mdl| mdl.model_id);
                let check_input = DesignCheckInput {
                    fbot_source: canonical_fbot.clone(),
                    motor: spec.motor,
                    lip_height_m: spec.lip_height.value(),
                    front_axle_load_n: spec.front_axle_load.value(),
                    mu: spec.friction.value(),
                    max_torque_budget_nm: spec.max_torque_budget.value(),
                    reachable_samples: vec![
                        [0.0, 0.0],
                        [radius.value(), 0.0],
                        [0.0, radius.value()],
                    ],
                    rips_radius: radius.value() * 2.0,
                };
                let base_report = run_design_check_8_stage(&check_input);
                (canonical_fbot, model_id, base_report)
            } else {
                let invalid_input = DesignCheckInput {
                    fbot_source: String::new(),
                    motor: spec.motor,
                    lip_height_m: spec.lip_height.value(),
                    front_axle_load_n: spec.front_axle_load.value(),
                    mu: spec.friction.value(),
                    max_torque_budget_nm: spec.max_torque_budget.value(),
                    reachable_samples: Vec::new(),
                    rips_radius: 0.0,
                };
                (
                    base_canonical.clone(),
                    None,
                    run_design_check_8_stage(&invalid_input),
                )
            };

            let effective_torque_cap = torque.value().min(spec.max_torque_budget.value());
            for &gains in &spec.gain_candidates {
                let gains_valid = gains.kp.is_finite()
                    && gains.kp > 0.0
                    && gains.kd.is_finite()
                    && gains.kd >= 0.0;
                let nominal_step_ok = if gains_valid && spec_valid && torque_valid {
                    // Verify nominal 0.05 rad (~2.9 deg) tracking step stays within both
                    // candidate axle torque and spec.max_torque_budget.
                    let proposed =
                        propose_pd_torques(&[0.0], &[0.0], &[0.05], &[0.0], &[0.0], &[gains], 0);
                    proposed
                        .inner()
                        .torques_nm
                        .first()
                        .copied()
                        .is_some_and(|tau| tau.is_finite() && tau.abs() <= effective_torque_cap)
                } else {
                    false
                };
                let feasible = spec_valid
                    && radius_valid
                    && torque_valid
                    && gains_valid
                    && nominal_step_ok
                    && base_report.overall_pass
                    && model_id.is_some();
                candidates.push(CoDesignCandidate {
                    wheel_radius: radius,
                    axle_torque: torque,
                    gains,
                    canonical_fbot: canonical_fbot.clone(),
                    model_id: model_id.clone(),
                    feasible,
                    report: base_report.clone(),
                });
            }
        }
    }

    let feasible_count = candidates.iter().filter(|c| c.feasible).count();
    let best_feasible = candidates
        .iter()
        .filter(|c| c.feasible)
        .min_by(|a, b| {
            a.axle_torque
                .value()
                .total_cmp(&b.axle_torque.value())
                .then_with(|| a.wheel_radius.value().total_cmp(&b.wheel_radius.value()))
                .then_with(|| a.gains.kp.total_cmp(&b.gains.kp))
                .then_with(|| a.gains.kd.total_cmp(&b.gains.kd))
                .then(Ordering::Equal)
        })
        .cloned();

    Ok(CoSynthesisReport {
        evaluated_count: candidates.len(),
        feasible_count,
        best_feasible,
        candidates,
        authorization: NoAuthorization::VALUE,
        reality_line: "reality: no-claim",
    })
}

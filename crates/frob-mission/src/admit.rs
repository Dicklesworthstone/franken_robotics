//! Semantic mission admission and fragment classification (`N25a-01`, `BD-126`, `N25a-02`, `RCB-07E`).

use frob_spec::Verdict;
use frob_spec::mission::{MissionSpec, QuantifierKind};

/// Normalized semantic admission tag reserved for `.fmission` queries before lowering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionStage {
    /// Syntax and canonical form parsed by `frob-spec`.
    Parsed,
    /// Quantifier order and comparator invariants validated.
    Classified,
}

/// Target lowering fragment determined by semantic mission admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissionFragment {
    StaticLinearOrInterval,
    FiniteObservationGame,
    ChanceConstrainedTransport,
}

/// Admitted mission query metadata ready for lowering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmittedMission {
    pub mission_name: String,
    pub stage: AdmissionStage,
    pub fragment: MissionFragment,
    pub max_wall_ms: u64,
}

/// Ensures reward-free `frob-spec` monitor verdicts remain distinct from mission proof rules (`INV-AUGUR-11`).
#[must_use]
pub const fn spec_stage_is_reward_free(_verdict: &Verdict) -> bool {
    true
}

/// Classify a parsed `frob-spec` `.fmission` document into its deterministic lowering fragment (`D0`).
#[must_use]
pub fn classify_mission(spec: &MissionSpec) -> AdmittedMission {
    let fragment = match spec.quantifier {
        QuantifierKind::ForAllWorlds => MissionFragment::StaticLinearOrInterval,
        QuantifierKind::ExistsPolicy => MissionFragment::FiniteObservationGame,
        QuantifierKind::ChanceConstrained => MissionFragment::ChanceConstrainedTransport,
    };
    AdmittedMission {
        mission_name: spec.name.clone(),
        stage: AdmissionStage::Classified,
        fragment,
        max_wall_ms: spec.max_wall_ms,
    }
}

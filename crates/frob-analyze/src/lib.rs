//! 8-stage `design check`, `explain run` failure taxonomy, bounded CEGIS repair synthesis,
//! and lightweight $H_0 / H_1$ TDA reachability analyzer (`RCB-07D`).

#![forbid(unsafe_code)]

#[cfg(all(
    any(feature = "conformance", feature = "planted"),
    not(debug_assertions)
))]
compile_error!(
    "frob-analyze: conformance / planted features are forbidden in release builds (N38b-04, RC2-43)"
);

#[cfg(feature = "physics")]
pub mod cegis_repair;
pub mod check;
#[cfg(feature = "physics")]
pub mod design_check;
pub mod explain;
pub mod mobility;
#[cfg(feature = "planted")]
pub mod planted;
pub mod tda_reach;

#[cfg(feature = "physics")]
pub use cegis_repair::{CegisOutcome, CegisRepairProposal, synthesize_cart_repair_verified};
#[cfg(feature = "physics")]
pub use design_check::{
    DesignCheckInput, DesignCheckReport, StageResult, StageStatus, run_design_check_8_stage,
};
pub use explain::{FailureClass, RunExplanation, explain_run_telemetry};
pub use tda_reach::{BettiSummary, compute_rips_h0_h1};

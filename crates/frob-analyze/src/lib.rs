//! 8-stage `design check`, `explain run` failure taxonomy, bounded CEGIS repair synthesis,
//! and lightweight $H_0 / H_1$ TDA reachability analyzer (`RCB-07D`).

#![forbid(unsafe_code)]

pub mod cegis_repair;
pub mod design_check;
pub mod explain;
pub mod tda_reach;

pub use cegis_repair::{CegisOutcome, CegisRepairProposal, synthesize_cart_repair};
pub use design_check::{
    DesignCheckInput, DesignCheckReport, StageResult, StageStatus, run_design_check_8_stage,
};
pub use explain::{FailureClass, RunExplanation, explain_run_telemetry};
pub use tda_reach::{BettiSummary, compute_rips_h0_h1};

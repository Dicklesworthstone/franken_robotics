//! Subsystem verb handler bindings (enabled by default feature `handlers`, omitted under
//! `--no-default-features --features registry-only` per ADR-TETHER-02).
//!
//! M0 operator verb handlers (`doctor`, `capabilities`, `schema`, `robot-docs`) and the
//! dispatch service interface land in N32a-04 and BD-022.

use crate::{
    dispatch::HandlerTable,
    operator,
    registry::{VERBS, VerbEntry},
};

#[path = "verbs/algebra.rs"]
mod algebra;
#[cfg(feature = "referee")]
#[path = "verbs/cells.rs"]
mod cells;
#[cfg(feature = "referee")]
#[path = "verbs/control.rs"]
mod control;
#[path = "verbs/design.rs"]
mod design;
#[path = "jail/documents.rs"]
mod documents;
#[cfg(feature = "referee")]
#[path = "verbs/eval_compare.rs"]
mod eval_compare;
#[path = "verbs/eval_preanalyze.rs"]
mod eval_preanalyze;
#[path = "verbs/eval_rank_agreement.rs"]
mod eval_rank_agreement;
#[path = "verbs/mission.rs"]
mod mission;
#[path = "verbs/scene.rs"]
mod scene;
#[path = "verbs/session.rs"]
mod session;
#[path = "verbs/sim_estimate.rs"]
mod sim_estimate;
#[cfg(feature = "referee")]
#[path = "verbs/sim_replay.rs"]
mod sim_replay;
#[path = "verbs/sim_run.rs"]
mod sim_run;
#[path = "verbs/task.rs"]
mod task;
#[cfg(feature = "referee")]
#[path = "verbs/telemetry.rs"]
mod telemetry;
#[cfg(feature = "referee")]
#[path = "verbs/train.rs"]
mod train;
#[path = "verbs/weights.rs"]
mod weights;
#[path = "verbs/wm.rs"]
mod wm;

pub use eval_preanalyze::preanalysis_lines;
pub use wm::{WmRolloutEnvOverrides, with_wm_rollout_env_overrides};

/// Return the slice of verb entries present in the compiled static registry table.
///
/// Whether an individual verb has an active handler in this build is determined by the
/// dispatch table (N32a-04 / BD-022), never by `first_milestone`.
#[must_use]
pub fn registered_verbs() -> &'static [VerbEntry] {
    &VERBS
}

/// Bind the handlers compiled into this build for both dispatch surfaces.
#[must_use]
pub fn handler_table() -> HandlerTable {
    let mut table = HandlerTable::new();
    operator::register(&mut table);
    algebra::register(&mut table);
    #[cfg(feature = "referee")]
    cells::register(&mut table);
    #[cfg(feature = "referee")]
    control::register(&mut table);
    design::register(&mut table);
    #[cfg(feature = "referee")]
    eval_compare::register(&mut table);
    eval_preanalyze::register(&mut table);
    eval_rank_agreement::register(&mut table);
    mission::register(&mut table);
    scene::register(&mut table);
    session::register(&mut table);
    sim_estimate::register(&mut table);
    #[cfg(feature = "referee")]
    sim_replay::register(&mut table);
    sim_run::register(&mut table);
    task::register(&mut table);
    #[cfg(feature = "referee")]
    telemetry::register(&mut table);
    #[cfg(feature = "referee")]
    train::register(&mut table);
    weights::register(&mut table);
    wm::register(&mut table);
    table
}

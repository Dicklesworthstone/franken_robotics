//! The executable and every registry binding check must see the same site callbacks.

#[path = "c02.rs"]
mod c02;
#[path = "construction_mechanics.rs"]
mod construction_mechanics;
#[path = "construction_monitors.rs"]
mod construction_monitors;
#[path = "construction_scaling.rs"]
mod construction_scaling;
#[path = "ka_conventions_to_skeleton.rs"]
mod ka_conventions_to_skeleton;
#[path = "ka_decide.rs"]
mod ka_decide;

use frob_conformance::tiers::{TableError, TierTable, builtins};

pub fn table() -> Result<TierTable, TableError> {
    builtins::g3_table()
        .and_then(c02::extend)
        .and_then(construction_mechanics::extend)
        .and_then(construction_monitors::extend)
        .and_then(construction_scaling::extend)
        .and_then(ka_conventions_to_skeleton::extend_g3)
        .and_then(ka_decide::extend_g3)
        .and_then(frob_conformance::control_runner::workspace::extend)
}

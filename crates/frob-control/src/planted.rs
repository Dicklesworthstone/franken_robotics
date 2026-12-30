//! Planted negative-control catalog for `frob-control` (`RC2-43`, `BD-114`).
//!
//! Compiled only under `--features planted` (which implies `conformance` and is
//! rejected in release builds). Adding a defect takes one line here, one line
//! at the call site, and one registry row—no manifest changes.

use frob_core::planted::Catalog;

pub const CATALOG: Catalog = Catalog::new(
    "frob-control",
    &[
        "inekf-comparator-rank-linearization",
        "inekf-planted-accel-bias",
        "inekf-trust-slipping-contact",
        "inekf-drop-slipping-contact",
        "inekf-flip-gravity-skew",
        "nc-2883",
        "nc-2884",
        "nc-2885",
    ],
    &[],
);

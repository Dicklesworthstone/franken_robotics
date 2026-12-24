//! Planted negative-control defects of `frob-fsim`, compiled only under `--features planted`.

use frob_core::planted::Catalog;

pub const CATALOG: Catalog = Catalog::new(
    "frob-fsim",
    &[
        "digest-without-events",
        "digest-without-index",
        "ignore-resume",
        "sender-tick-range",
    ],
    &[],
);

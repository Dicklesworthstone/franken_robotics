//! Planted negative-control defects of `frob-fsim`, compiled only under `--features planted`.

use frob_core::planted::Catalog;

pub const CATALOG: Catalog = Catalog::new(
    "frob-fsim",
    &[
        "digest-without-events",
        "digest-without-index",
        "ignore-resume",
        "no-close-on-drop",
        "sender-tick-range",
        "unbounded-restart",
        "warn-on-mismatch",
        "nc-2808",
        "nc-2809",
        "nc-2810",
        "nc-2811",
        "nc-2812",
    ],
    &[],
);

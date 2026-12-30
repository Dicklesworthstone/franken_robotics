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
        "nc-2820",
        "nc-2821",
        "nc-2822",
        "nc-2823",
        "nc-2824",
        "nc-2825",
        "nc-2826",
        "nc-2874",
        "nc-2907",
        "nc-2908",
        "nc-2909",
        "nc-2910",
    ],
    &[],
);

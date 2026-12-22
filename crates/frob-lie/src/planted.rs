//! Planted negative-control catalog for `frob-lie` (`RC2-43`).
//!
//! Compiled only under `--features planted` (which implies `conformance` and is
//! rejected in release builds). Adding a defect takes one line here, one line
//! at the call site, and one registry row—no manifest changes.

use frob_core::planted::Catalog;

pub const CATALOG: Catalog = Catalog::new(
    "frob-lie",
    &[
        "ad-inverse",
        "bracket-swap",
        "coadjoint-inverse",
        "cx-019",
        "cx-020",
        "cx-025",
        "cx-099",
        "cx-100",
        "cx-117",
        "cx-124",
        "group-inverse",
        "nc-0456",
        "nc-0457",
        "nc-0459",
        "nc-0462",
        "nc-0464",
        "nc-0465",
        "nc-0466",
        "nc-0467",
        "nc-0468",
        "nc-0469",
        "nc-0470",
        "nc-0471",
        "nc-0472",
        "nc-0473",
        "nc-0474",
        "nc-0476",
        "twist-swap",
    ],
    &[
        ("nc-0454", "ad-inverse"),
        ("nc-0458", "coadjoint-inverse"),
        ("nc-0460", "twist-swap"),
        ("nc-0461", "bracket-swap"),
    ],
);

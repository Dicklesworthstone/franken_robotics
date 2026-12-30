//! Planted negative-control defect catalog for `frob-arena` (`RC2-43`).

use frob_core::planted::Catalog;

/// All runtime-selected planted defects owned by `frob-arena`.
pub const CATALOG: Catalog = Catalog::new(
    "frob-arena",
    &[
        "nc-0508",
        "nc-0509",
        "nc-0510",
        "nc-0511",
        "nc-0512",
        "nc-0513",
        "nc-0514",
        "nc-0515",
        "nc-0516",
        "nc-0517",
        "nc-0518",
        "cx-040",
        "nc-0520",
        "nc-0521",
        "nc-0522",
        "nc-0523",
        "nc-0524",
        "rc2-06-skip-verdict-check",
        "rc2-06-trust-ledger",
        "nc-0398",
        "nc-2911",
        "nc-2912",
        "nc-2913",
        "nc-2898",
        "nc-2899",
        "nc-2900",
        "nc-2901",
        "nc-2902",
    ],
    &[],
);

//! Planted negative-control defect catalog for `frob-kir` (`RC2-43`).

use frob_core::planted::Catalog;

/// All runtime-selected planted defects owned by `frob-kir`.
pub const CATALOG: Catalog = Catalog::new(
    "frob-kir",
    &[
        "skip-sum-dim-check",
        "nc-0477",
        "nc-0478",
        "cx-039",
        "nc-0480",
        "nc-0481",
        "nc-0482",
        "nc-0483",
        "nc-0484",
        "nc-0485",
        "nc-0486",
        "nc-0487",
        "nc-0488",
        "nc-0489",
        "nc-0490",
        "nc-0491",
    ],
    &[],
);

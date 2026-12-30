//! Planted negative-control catalog for `frob-scene` (`RC2-43`).

use frob_core::planted::Catalog;

pub const CATALOG: Catalog = Catalog::new(
    "frob-scene",
    &[
        "clamp-on-encode",
        "halve-bound",
        "ignore-neighbour-brick",
        "nc-2896",
        "nc-2897",
        "reverse-interp-order",
    ],
    &[],
);

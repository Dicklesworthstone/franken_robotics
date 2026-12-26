//! Planted negative-control catalog for `frob-design` (`RC2-43`).

use frob_core::planted::Catalog;

pub const CATALOG: Catalog = Catalog::new(
    "frob-design",
    &[
        "cx-037", "ka-077", "ka-079", "ka-080", "nc-2875", "nc-2876", "nc-2877",
    ],
    &[],
);

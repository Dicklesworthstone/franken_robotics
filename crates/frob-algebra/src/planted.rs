//! Planted negative-control defect catalog for `frob-algebra` (`RC2-43`).

use frob_core::planted::Catalog;

/// All runtime-selected planted defects owned by `frob-algebra`.
pub const CATALOG: Catalog = Catalog::new(
    "frob-algebra",
    &[
        "ka-043",
        "ka-044",
        "ka-045",
        "ka-046",
        "cx-021",
        "cx-022",
        "f32-shell",
        "wrong-congruence",
        "ka-055",
        "ka-056",
        "ka-057",
        "cx-026",
        "negative-curvature",
        "wrong-dual",
        "non-idempotent",
        "wrong-jordan",
        "wrong-gradient",
        "wrong-impulse",
        "cx-032",
        "ka-066",
        "ka-068",
        "ka-069",
        "ka-070",
        "ka-071",
    ],
    &[],
);

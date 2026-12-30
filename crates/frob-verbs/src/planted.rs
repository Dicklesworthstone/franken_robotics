//! Planted negative-control defect catalog for `frob-verbs` (`RC2-43`).

use frob_core::planted::Catalog;

/// Every runtime-selected negative-control defect owned by `frob-verbs`.
pub const CATALOG: Catalog = Catalog::new(
    "frob-verbs",
    &[
        "nc-bare-unknown-verb",
        "nc-second-envelope",
        "nc-omit-805",
        "nc-key-in-required",
        "nc-append-990",
        "nc-algebra-irreps",
        "nc-2692",
        "nc-2872",
        "nc-2873",
        "nc-2903",
    ],
    &[],
);

/// Runtime check for one `frob-verbs` planted defect (always `false` in `build.rs`).
#[must_use]
#[inline]
pub fn is_active(id: &str) -> bool {
    frob_core::planted!(CATALOG, id)
}

//! Habitat scene packs and static signed-distance field representation
//! (layer 2, rank 5, tier Solid, bead `N19b-01`).
//!
//! Pure compute-plane library: zero `unsafe`, prints nothing (rule L-7),
//! no dependency above layer 2.

#![forbid(unsafe_code)]

#[cfg(all(
    not(debug_assertions),
    any(feature = "conformance", feature = "planted")
))]
compile_error!(
    "frob-scene feature `conformance` / `planted` (and its negative-control defects) \
     is forbidden in release builds (N38b-04, RC2-43)"
);

pub mod brick;
#[cfg(feature = "planted")]
#[cfg(feature = "planted")]
pub mod planted;
pub mod terrain;

//! Habitat scene packs and static signed-distance field representation
//! (layer 2, rank 5, tier Solid, bead `N19b-01`).
//!
//! Pure compute-plane library: zero `unsafe`, prints nothing (rule L-7),
//! no dependency above layer 2.

#![forbid(unsafe_code)]

#[cfg(all(not(debug_assertions), feature = "conformance"))]
compile_error!(
    "frob-scene feature `conformance` (and its negative-control mutation features) \
     is forbidden in release builds (N38b-04)"
);

pub mod brick;

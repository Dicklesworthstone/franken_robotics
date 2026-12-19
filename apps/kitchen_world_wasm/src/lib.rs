//! The /kitchen demo's physical world on FrankenSim (`fs-mbd`, `fs-contact`, `fs-mbd-material`, `fs-io`).
//!
//! See [`world`]: robots imported from URDF as floating articulated trees, dynamic props and hinged doors in one
//! articulated forest, contact by `fs-contact`'s convex narrowphase, stepped by `fs-mbd`'s discrete-metric
//! integrator with the robots' PD servos inside its implicit metric.

#![forbid(unsafe_code)]

pub mod control;
pub mod world;

#[cfg(any(target_arch = "wasm32", test))]
mod web;

pub use control::{CONTROL_DT, Controller, HandTarget, Kind, Sensing, Stance, Telemetry, step_controlled};
pub use world::{Bumper, ContactRecord, FloorZone, FootFloor, Shape, TorqueReadback, World, WorldError, pose, quat_of};

/// Inertia `[ixx, ixy, ixz, iyy, iyz, izz]` of a solid box of mass `m` and half extents `h`, about its centre.
#[must_use]
pub fn box_inertia(m: f64, h: [f64; 3]) -> [f64; 6] {
    let s = [2.0 * h[0], 2.0 * h[1], 2.0 * h[2]];
    [m / 12.0 * (s[1] * s[1] + s[2] * s[2]), 0.0, 0.0, m / 12.0 * (s[0] * s[0] + s[2] * s[2]), 0.0, m / 12.0 * (s[0] * s[0] + s[1] * s[1])]
}

/// Inertia of a solid cylinder of mass `m`, radius `r` and half length `hl` along z, about its centre.
#[must_use]
pub fn cylinder_inertia(m: f64, r: f64, hl: f64) -> [f64; 6] {
    let l = 2.0 * hl;
    let side = m * (3.0 * r * r + l * l) / 12.0;
    [side, 0.0, 0.0, side, 0.0, 0.5 * m * r * r]
}

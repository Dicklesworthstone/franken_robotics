//! Digital twins of the /kitchen demo's motor-driven prep equipment and its portion scale.
//!
//! - [`motor`]: FrankenSim's squirrel-cage induction machine (`fs-phs` `circuit::induction`), its
//!   equivalent circuit solved from the nameplate, with winding temperature and thermal protector.
//! - [`slicer`]: a gravity-feed rotary slicer whose passes FrankenSim's rotary slicer cuts (`fs-solid`
//!   cutting, Atkins mechanics with Archard edge wear and fat smearing).
//! - [`processor`]: an S-blade food processor whose batch FrankenSim's population-balance comminution
//!   reduces, fed the shaft power its motor delivers.
//! - [`mixer`]: a 20 qt planetary mixer working dough by a power-law Metzner–Otto mixing model with
//!   development and viscous heating, on FrankenSim's dough cards.
//! - [`scale`]: a portion scale's load cell, filter and motion detection.
//!
//! Food properties come from FrankenSim's material database ([`foods`]). `cutting` is fs-solid's
//! cutting module compiled unchanged (as `apps/kitchen_twin_wasm` compiles fs-cli's appliance module),
//! which keeps the rest of fs-solid out of the browser build.

#![forbid(unsafe_code)]
#![allow(dead_code, clippy::all)]

#[path = "../../../../frankensim/crates/fs-solid/src/cutting/mod.rs"]
pub mod cutting;

pub mod foods;
pub mod mixer;
pub mod motor;
pub mod processor;
pub mod scale;
pub mod slicer;

#[cfg(target_arch = "wasm32")]
mod web;

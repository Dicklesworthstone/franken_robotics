//! Core foundational library for FrankenRobotics (layer 0, rank 1, determinism D0).
//!
//! Owns the workspace-wide vocabulary: content-addressed identities and BLAKE3 hashing
//! (`id`), artifact-graph identifiers in the suite's text form (`graph_id`), canonical JSON
//! serialization from typed terms (`canon`), evidence classes and the weakest-input-wins
//! claim product (`evidence`), constant-`false` no-authorization flags (`auth`), raw-byte
//! JSON admission (`json`), plain candidate carriers (`candidate`), plain mission proof objects (`proof`), structured refusals and
//! the generated `RefusalCode` (`refusal`), strict registry readers (`registry`), closed SI
//! quantities (`qty`), reference workload records and row-capacity rule (`perf`),
//! build-embedded stack identities and the same-stack rule (`stack`), order-independent
//! integer histograms and octave-splitting bin functions (`hist`), the standing L-10
//! dependency-inversion port traits and null implementations (`ports`), the fork vocabulary
//! and `ForkService` L-10 inversion (`fork`), the shared drift monitor and diagnostic
//! trust decision kernel (`trust`), the plain rigid-body model of a robot (`model`)
//! and its links and joints in one pose (`mechanism`),
//! motors, a battery and the energy account of a run as plain numbers (`motor`), and the opt-in test-support kit (`testkit`
//! behind feature `test-support`).
//! Prints nothing (rule L-7), admits no `serde` or async runtime (rule L-5), and contains
//! zero `unsafe` code.

#![deny(unsafe_code)]

#[cfg(all(
    any(feature = "conformance", feature = "planted"),
    not(debug_assertions)
))]
compile_error!("frob-core conformance and planted features are forbidden in release builds");

#[cfg(all(
    any(feature = "planted", feature = "nc-torque-alias-first-moment"),
    not(feature = "gauntlet-mutations")
))]
compile_error!("frob-core planted defect features require `gauntlet-mutations`");

pub mod addr;
pub mod artifact_graph;
pub mod auth;
pub mod blame;
pub mod candidate;
pub mod canon;
pub mod contract;
pub mod envelope;
pub mod envelope_escrow;
pub mod evidence;
pub mod exact;
pub mod fork;
pub mod graph_id;
pub mod hindsight;
pub mod hist;
pub mod id;
pub mod json;
pub mod m1_contracts;
pub mod mechanism;
pub mod model;
pub mod motor;
pub mod perf;
pub mod planted;
pub mod ports;
pub mod proof;
pub mod qty;
pub mod raptorq_por;
pub mod refusal;
pub mod registries;
pub mod registry;
pub mod safety_labels;
pub mod shrinker;
pub mod stack;
pub mod streams;
pub mod trust;
pub mod voi_probe;

#[cfg(any(test, feature = "test-support"))]
pub mod testkit;

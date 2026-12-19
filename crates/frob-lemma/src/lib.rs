//! Producer-side certificate serialization, independent from the offline auditor.
//!
//! The rigid-frame writer emits exact polynomial identities and their
//! counterexamples. The mission writers emit fixed-stance and docking inclusion
//! candidates, plus fixed-box or affine-RHS Farkas exclusion bundles, from
//! explicit mathematical inputs. The library does not solve systems,
//! check witnesses, adapt arbitrary proof objects, or return audited evidence.
//! Canonical JSON and hashing come from the producer's `frob-core` implementation.
//! The crate has no dependency on `frob-cert`, including in tests.
//!
//! Determinism D0; no filesystem or network access; prints nothing; zero unsafe.

#![deny(unsafe_code)]

pub mod bundle;
pub mod issue;

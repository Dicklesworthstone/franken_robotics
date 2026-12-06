//! Producer-side certificate serialization, independent from the offline auditor.
//!
//! This initial BD-133 slice writes exact fixed-box and affine-RHS interval
//! Farkas bundles from explicit mathematical inputs. It does not solve systems,
//! check witnesses, adapt arbitrary proof objects, or return audited evidence.
//! Canonical JSON and hashing come from the producer's `frob-core` implementation.
//! The crate has no dependency on `frob-cert`, including in tests.
//!
//! Determinism D0; no filesystem or network access; prints nothing; zero unsafe.

#![deny(unsafe_code)]

pub mod bundle;

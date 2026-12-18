#![deny(unsafe_code)]

//! Unified Chronicle Frontier provenance receipt facade (`RCB-12`), re-exporting the
//! `frob.chronicle.frontier-receipt/1` minting surface from [`crate::frontier`] alongside
//! canonical digest verification.

pub use crate::frontier::*;

/// Alias preserving compatibility with naming in earlier Frontier specs.
pub type FrontierProvenanceReceipt = FrontierReceipt;

use frob_core::canon::to_canonical;
use frob_core::id::{Blake3, hash_blob};

/// Recompute and verify the deterministic BLAKE3 digest of a canonical Frontier receipt.
#[must_use]
pub fn verify_frontier_receipt_digest(receipt: &FrontierReceipt, expected: Blake3) -> bool {
    to_canonical(receipt)
        .map(|cb| hash_blob(cb.as_bytes()) == expected)
        .unwrap_or(false)
}

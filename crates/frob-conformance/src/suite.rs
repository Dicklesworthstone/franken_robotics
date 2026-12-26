//! Foundation probes and the Suite catalogue's rerun policy.

use frob_core::id::Blake3;
use frob_core::testkit::registry::Counterexample;

#[cfg(feature = "gauntlet-mutations")]
mod sos;
#[cfg(feature = "gauntlet-mutations")]
pub use sos::{outward_rounded_poly_bound, sos_bounds};

/// CX-435 describes the exact two reported values, not all invalid bounds.
/// A changed observation and an unpinned reproduction both leave it pending.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FloatBoundFact {
    Changed,
    Unverified,
    Reproduced,
}

impl FloatBoundFact {
    #[must_use]
    pub fn classify(returned_bits: [u64; 2], not_a_bound: [bool; 2], clean_pin: bool) -> Self {
        if returned_bits != [1_f64.to_bits(); 2] || not_a_bound != [true; 2] {
            Self::Changed
        } else if !clean_pin {
            Self::Unverified
        } else {
            Self::Reproduced
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Changed => "changed",
            Self::Unverified => "unverified",
            Self::Reproduced => "reproduced",
        }
    }

    /// Apply a verified observation to a single in-memory catalogue entry.
    /// Only the independent recording session persists and re-seeds it.
    ///
    /// # Errors
    /// Refuses other entries, missing or inconsistent flags and replacement
    /// of an existing receipt with a different digest.
    pub fn record(self, row: &mut Counterexample, receipt: &str) -> Result<bool, String> {
        if self != Self::Reproduced {
            return Ok(false);
        }
        if row.id != "CX-435"
            || row.slug.as_deref() != Some("suite-float-bound")
            || !crate::counterexamples::is_fact_label(&row.label)
        {
            return Err("expected the suite-float-bound FACT".to_owned());
        }
        if !receipt
            .strip_prefix("blake3:")
            .is_some_and(|hex| Blake3::from_hex(hex).is_ok())
        {
            return Err("invalid rerun receipt".to_owned());
        }
        match row.rerun {
            Some(false) if row.rerun_receipt.is_empty() => {
                row.rerun = Some(true);
                receipt.clone_into(&mut row.rerun_receipt);
                Ok(true)
            }
            Some(true) if row.rerun_receipt == receipt => Ok(false),
            _ => Err("conflicting rerun receipt or flag".to_owned()),
        }
    }
}

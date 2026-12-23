//! Closed tournament vocabulary shared by the scorer and the bet register.
//! The README generator also reads this table without linking the auditor (L-9).

use std::fmt;

/// The eleven closed strata of the ten-fold suite (`N39a-12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StratumId {
    LeggedQuad,
    LeggedBiped,
    Wheeled,
    Tracked,
    Hybrid,
    Envelope,
    Sensing,
    Rebody,
    Failure,
    Throughput,
    Facility,
}

impl StratumId {
    pub const ALL: [Self; 11] = [
        Self::LeggedQuad,
        Self::LeggedBiped,
        Self::Wheeled,
        Self::Tracked,
        Self::Hybrid,
        Self::Envelope,
        Self::Sensing,
        Self::Rebody,
        Self::Failure,
        Self::Throughput,
        Self::Facility,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LeggedQuad => "legged-quad",
            Self::LeggedBiped => "legged-biped",
            Self::Wheeled => "wheeled",
            Self::Tracked => "tracked",
            Self::Hybrid => "hybrid",
            Self::Envelope => "envelope",
            Self::Sensing => "sensing",
            Self::Rebody => "rebody",
            Self::Failure => "failure",
            Self::Throughput => "throughput",
            Self::Facility => "facility",
        }
    }

    pub(crate) fn from_name(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == raw)
    }
}

impl fmt::Display for StratumId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

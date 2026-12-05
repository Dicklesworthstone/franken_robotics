//! Plain candidate carrier emitted by synthesis lanes (`N25a-01`, `INV-AUGUR-11`).
//!
//! Data only: no field, method, or trait conversion references `Verdict` or `ProofRef`.
//! Only proof rules in `frob_mission::rules` attach verdicts to candidates.

use std::fmt;

use crate::id::{DesignId, EpisodeId};
use crate::proof::Ratio;

/// Identifier of the synthesis lane that proposed a [`Candidate`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LaneId(String);

impl LaneId {
    /// Wrap a non-empty synthesis lane identifier.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// Borrow the underlying lane identifier string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for LaneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Descriptive classification tag attached to a proposed [`Candidate`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CandidateLabel(String);

impl CandidateLabel {
    /// Wrap a candidate label tag.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self(label.into())
    }

    /// Borrow the underlying label text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CandidateLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Content-addressed reference to a nominal candidate trajectory witness.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TrajectoryRef {
    pub episode: EpisodeId,
    pub horizon_steps: u64,
}

/// Exact-rational local sensitivity entry computed for a proposed [`Candidate`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sensitivity {
    pub parameter: String,
    pub metric: String,
    pub value: Ratio,
}

/// Plain synthesis output before proof-rule adjudication (`N25a-01`, `INV-AUGUR-11`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub design: DesignId,
    pub lane: LaneId,
    pub label: CandidateLabel,
    pub nominal: Option<TrajectoryRef>,
    pub sensitivities: Vec<Sensitivity>,
}

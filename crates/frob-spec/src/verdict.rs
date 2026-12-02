//! Pure, reward-free requirement verdicts (`N24a-01`, `INV-ARENA-01`, `ADR-ARENA-01`,
//! `ADR-ARENA-09`).
//!
//! By construction (`INV-ARENA-01`), a [`Verdict`] is a pure function of a trace digest
//! and a [`TaskId`]. No reward type exists in or is importable from this module, so
//! callers cannot pass a reward term into [`Verdict::from_trace`]:
//!
//! ```compile_fail,E0308
//! use frob_spec::verdict::{Verdict, VerdictKind};
//! struct RewardTerm(f64);
//! let _ = Verdict::from_trace(VerdictKind::Pass, RewardTerm(1.0));
//! ```

use std::fmt;

use frob_core::id::{Blake3, IdError};

/// Content-addressed identifier of a canonical `.ftask` (`t:<64 lower-case hex>`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaskId(Blake3);

impl TaskId {
    /// Text prefix for task identities.
    pub const PREFIX: &'static str = "t:";

    /// Construct a [`TaskId`] from a canonical BLAKE3 digest.
    #[must_use]
    pub const fn from_digest(digest: Blake3) -> Self {
        Self(digest)
    }

    /// Underlying 32-byte BLAKE3 digest.
    #[must_use]
    pub const fn digest(self) -> Blake3 {
        self.0
    }

    /// Parse a prefixed canonical task identifier `t:<64 lower-case hex>`.
    pub fn parse(text: &str) -> Result<Self, IdError> {
        let Some(hex) = text.strip_prefix(Self::PREFIX) else {
            return Err(IdError::InvalidPrefix {
                expected: Self::PREFIX,
                input: text.to_owned(),
            });
        };
        Blake3::from_hex(hex).map(Self)
    }
}

impl fmt::Debug for TaskId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TaskId({}{})", Self::PREFIX, self.0)
    }
}

impl fmt::Display for TaskId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", Self::PREFIX, self.0)
    }
}

/// Three-way Arena acceptance outcome (`ADR-ARENA-01`, `ADR-ARENA-09`).
///
/// An infeasible scenario is explicitly recorded as [`Self::Infeasible`] and kept in the
/// scorecard denominator rather than dropped (`INV-ARENA-03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VerdictKind {
    /// Every declared requirement atom and bounded temporal clause satisfied.
    Pass,
    /// At least one declared requirement violated within the finite horizon.
    Fail,
    /// Scenario infeasible; kept and counted as a failed cell in every denominator.
    Infeasible,
}

impl VerdictKind {
    /// Canonical lowercase wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Infeasible => "infeasible",
        }
    }

    /// True only when [`Self::Pass`]. Both `Fail` and `Infeasible` count against acceptance.
    #[must_use]
    pub const fn is_pass(self) -> bool {
        matches!(self, Self::Pass)
    }
}

/// Complete domain of a verdict evaluation (`INV-ARENA-01`): task identity plus committed
/// trace digest, and never any reward term.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VerdictInput {
    pub task: TaskId,
    pub trace_digest: Blake3,
}

impl VerdictInput {
    /// Construct a pure verdict input from a [`TaskId`] and trace digest.
    #[must_use]
    pub const fn new(task: TaskId, trace_digest: Blake3) -> Self {
        Self { task, trace_digest }
    }
}

/// Requirement acceptance verdict (`INV-ARENA-01`, `ADR-ARENA-01`).
///
/// Constructed exclusively from a [`VerdictKind`] and a [`VerdictInput`] carrying the
/// [`TaskId`] and trace digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Verdict {
    kind: VerdictKind,
    task: TaskId,
    trace_digest: Blake3,
}

impl Verdict {
    /// Construct a verdict from a pure trace evaluation over [`VerdictInput`].
    #[must_use]
    pub const fn from_trace(kind: VerdictKind, input: VerdictInput) -> Self {
        Self {
            kind,
            task: input.task,
            trace_digest: input.trace_digest,
        }
    }

    /// Acceptance outcome (`Pass`, `Fail`, or `Infeasible`).
    #[must_use]
    pub const fn kind(self) -> VerdictKind {
        self.kind
    }

    /// Task whose requirement language produced this verdict.
    #[must_use]
    pub const fn task(self) -> TaskId {
        self.task
    }

    /// Content-addressed digest of the trace from which this verdict was computed.
    #[must_use]
    pub const fn trace_digest(self) -> Blake3 {
        self.trace_digest
    }
}

#![forbid(unsafe_code)]

//! Permitted doorway study runner for `frob-arena` (`RCB-07D`, `N34-07` Rule 11 `DOORWAY_SITES`, `RC2-06`).
//!
//! This module is the ONLY authorized site in `frob-arena` that may invoke `ClaimProduct::tested`
//! (with item-level `#[allow(deprecated)]`). Every episode in a [`RecordedScorecard`] must point
//! at a completed recorded run in a [`RunSource`] (implemented by `frob-chronicle`'s ledger) whose
//! stored design ID, controller ID, task, world address, trace digest, and verdict all agree with the
//! scorecard row. Any mismatch returns a typed [`DoorwayRefusal`] naming the offending row.
//!
//! Rows that agree show only that somebody wrote them. `Tested` says "we ran it", so an [`EpisodeExecutor`] must run
//! every episode again and get the same trace digest and verdict. Without one the claim is at most
//! [`EvidenceClass::Estimated`](frob_core::evidence::EvidenceClass::Estimated).
//!
//! Runs whose execution class is [`RunExecutionClass::Fixture`] or [`RunExecutionClass::Synthetic`]
//! never raise the issued claim above [`EvidenceClass::Estimated`](frob_core::evidence::EvidenceClass::Estimated)
//! and always stamp `ConditionFlag::OriginSynthetic` (`INV-GAUNT-04`, `RC2-06`).
//!
//! The second issuer, [`issue_tested_preanalysis_claim`], speaks about no run at all (`N24b-06`).
//!
//! Zero bare `f64` in public signatures (Rule L-6); zero `unsafe`; zero stdout/stderr (Rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use frob_core::canon::CanonError;
use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::{Blake3, BlobHasher, hash_blob};
use frob_spec::VerdictKind;

pub use crate::scorecard::{
    RecordedEpisode, RecordedScorecard, RecordedTaskRow, RunId, Scorecard, WorldAddress,
};
use crate::study::preanalysis::PreAnalysis;

/// Execution standing of a recorded ledger run (`RC2-06`, `N38b-07`, `INV-GAUNT-04`).
///
/// Any `Fixture` or `Synthetic` run caps the issued claim at `EvidenceClass::Estimated`
/// and stamps `ConditionFlag::OriginSynthetic`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunExecutionClass {
    /// The ledger says that the referee ran it. `Tested` also needs an [`EpisodeExecutor`] to confirm that.
    Referee,
    /// Fixture evaluation run (`frob.fixture.run/1`); capped at `Estimated`.
    Fixture,
    /// Synthetic controller or synthetic stand-in run (`standing = "synthetic"`); capped at `Estimated`.
    Synthetic,
}

impl RunExecutionClass {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Referee => "referee",
            Self::Fixture => "fixture",
            Self::Synthetic => "synthetic",
        }
    }

    #[must_use]
    pub const fn is_capped_to_estimated(self) -> bool {
        matches!(self, Self::Fixture | Self::Synthetic)
    }
}

impl fmt::Display for RunExecutionClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lifecycle state of a recorded ledger run.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RunStatus {
    Completed,
    Unfinished(String),
}

impl fmt::Display for RunStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Completed => f.write_str("completed"),
            Self::Unfinished(state) => f.write_str(state),
        }
    }
}

/// Stored ledger run header returned by a [`RunSource`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRunRecord {
    pub run: RunId,
    pub status: RunStatus,
    pub design_id: String,
    pub controller_id: String,
    /// What the run's verdicts are about.
    pub task: String,
    pub execution_class: RunExecutionClass,
}

/// Stored ledger episode verdict row returned by a [`RunSource`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredEpisodeRecord {
    pub world: WorldAddress,
    pub trace_digest: Blake3,
    pub verdict: VerdictKind,
}

/// Error returned when reading a [`RunSource`] fails (I/O, corruption, malformed JSON).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSourceError {
    pub detail: String,
}

impl RunSourceError {
    #[must_use]
    pub fn new(detail: impl Into<String>) -> Self {
        Self {
            detail: detail.into(),
        }
    }
}

impl fmt::Display for RunSourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for RunSourceError {}

/// Read-only ledger source consulted by [`issue_tested_scorecard_claim`] (`RC2-06`).
///
/// Defined in `frob-arena` (Layer 4) and implemented by `frob-chronicle` (Layer 6) over
/// `FsqliteLedger`, preserving strict L-1 downward layering.
pub trait RunSource {
    /// Look up the committed `run` table row for `run`.
    fn lookup_run(&self, run: &RunId) -> Result<Option<StoredRunRecord>, RunSourceError>;

    /// Look up the committed `episode` table row for `(run, world)`.
    fn lookup_episode(
        &self,
        run: &RunId,
        world: WorldAddress,
    ) -> Result<Option<StoredEpisodeRecord>, RunSourceError>;
}

/// What an episode gave when it was run again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecutedEpisode {
    pub trace_digest: Blake3,
    pub verdict: VerdictKind,
}

/// Runs recorded episodes again, for [`issue_tested_scorecard_claim`] (`RC2-06`).
///
/// An implementation steps the physics from the inputs of the run. One that takes the digest or the verdict from the
/// ledger confirms nothing.
pub trait EpisodeExecutor {
    /// # Errors
    /// If the episode cannot be run to its end.
    fn execute(
        &mut self,
        run: &RunId,
        world: WorldAddress,
    ) -> Result<ExecutedEpisode, RunSourceError>;
}

/// Structured refusal codes emitted when a scorecard cannot be backed by recorded runs (`RC2-06`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DoorwayRefusalCode {
    EmptyScorecard,
    EmptyIdentity,
    MissingRun,
    UnfinishedRun,
    DesignMismatch,
    ControllerMismatch,
    TaskMismatch,
    DuplicateEpisode,
    MissingEpisode,
    WorldAddressMismatch,
    TraceDigestMismatch,
    VerdictMismatch,
    SourceError,
    ExecutionFailed,
    NotReproduced,
}

impl DoorwayRefusalCode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EmptyScorecard => "empty-scorecard",
            Self::EmptyIdentity => "empty-identity",
            Self::MissingRun => "missing-run",
            Self::UnfinishedRun => "unfinished-run",
            Self::DesignMismatch => "design-mismatch",
            Self::ControllerMismatch => "controller-mismatch",
            Self::TaskMismatch => "task-mismatch",
            Self::DuplicateEpisode => "duplicate-episode",
            Self::MissingEpisode => "missing-episode",
            Self::WorldAddressMismatch => "world-address-mismatch",
            Self::TraceDigestMismatch => "trace-digest-mismatch",
            Self::VerdictMismatch => "verdict-mismatch",
            Self::SourceError => "source-error",
            Self::ExecutionFailed => "execution-failed",
            Self::NotReproduced => "not-reproduced",
        }
    }
}

impl fmt::Display for DoorwayRefusalCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Typed refusal naming the exact failing scorecard row when a doorway claim is denied (`RC2-06`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoorwayRefusal {
    pub code: DoorwayRefusalCode,
    pub task_name: String,
    pub row_index: usize,
    pub run_id: Option<String>,
    pub world: Option<WorldAddress>,
    pub detail: String,
}

impl DoorwayRefusal {
    fn scorecard_level(code: DoorwayRefusalCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            task_name: String::new(),
            row_index: 0,
            run_id: None,
            world: None,
            detail: detail.into(),
        }
    }

    fn row(
        code: DoorwayRefusalCode,
        task_name: &str,
        row_index: usize,
        run: &RunId,
        world: WorldAddress,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            code,
            task_name: task_name.to_owned(),
            row_index,
            run_id: Some(run.as_str().to_owned()),
            world: Some(world),
            detail: detail.into(),
        }
    }
}

impl fmt::Display for DoorwayRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "doorway refusal [{}]", self.code)?;
        if !self.task_name.is_empty() {
            write!(f, " at task `{}` row {}", self.task_name, self.row_index)?;
        }
        if let Some(ref run_id) = self.run_id {
            write!(f, " (run `{run_id}`")?;
            if let Some(w) = self.world {
                write!(
                    f,
                    ", world seed={}/w={}/ep={}/ns={}/fork={}",
                    w.run_seed, w.world, w.episode, w.namespace, w.fork
                )?;
            }
            write!(f, ")")?;
        }
        write!(f, ": {}", self.detail)
    }
}

impl std::error::Error for DoorwayRefusal {}

/// Completed study runner output pairing a denominator-preserving [`Scorecard`] with its
/// doorway-minted [`ClaimProduct`].
#[derive(Debug, Clone, PartialEq)]
pub struct StudyRunVerdict {
    pub scorecard: Scorecard,
    pub claim: ClaimProduct,
}

fn feed_len_str(hasher: &mut BlobHasher, s: &str) {
    hasher.update(&(s.len() as u64).to_le_bytes());
    hasher.update(s.as_bytes());
}

fn verdict_tag(v: VerdictKind) -> u8 {
    match v {
        VerdictKind::Pass => 1,
        VerdictKind::Fail => 2,
        VerdictKind::Infeasible => 3,
    }
}

/// Mint a scorecard [`ClaimProduct`] backed by verified recorded runs from `source` (`RC2-06`).
///
/// With an `executor` that reproduces every episode the claim is `Tested`; without one it is at most `Estimated`.
/// Nothing is executed for a claim that a row has already refused or capped.
///
/// Strictly confined to `crates/frob-arena/src/runner.rs` (`DOORWAY_SITES`).
///
/// A bare display [`Scorecard`] cannot cross this doorway:
/// ```compile_fail,E0308
/// use frob_arena::VerdictKind;
/// use frob_arena::metrics::EpisodeOutcome;
/// use frob_arena::registry::SplitPartition;
/// use frob_arena::runner::{
///     RunId, RunSource, RunSourceError, StoredEpisodeRecord, StoredRunRecord, WorldAddress,
///     issue_tested_scorecard_claim,
/// };
/// use frob_arena::scorecard::Scorecard;
/// use frob_core::evidence::{DetClass, FlagSet, TierMeet};
///
/// struct EmptySource;
/// impl RunSource for EmptySource {
///     fn lookup_run(&self, _: &RunId) -> Result<Option<StoredRunRecord>, RunSourceError> {
///         Ok(None)
///     }
///     fn lookup_episode(
///         &self,
///         _: &RunId,
///         _: WorldAddress,
///     ) -> Result<Option<StoredEpisodeRecord>, RunSourceError> {
///         Ok(None)
///     }
/// }
///
/// let outcomes = [EpisodeOutcome {
///     verdict: VerdictKind::Pass,
///     margin: Some(1.0),
///     time_to_verdict_s: 0.1,
///     censored: false,
/// }];
/// let bare = Scorecard::build(
///     "invented",
///     &[("task", SplitPartition::ConfirmHeldOut, &outcomes)],
///     false,
/// );
/// let _ = issue_tested_scorecard_claim(
///     bare,
///     &EmptySource,
///     None,
///     TierMeet::Referee,
///     DetClass::D1CrossBackend,
///     FlagSet::new(),
/// );
/// ```
#[allow(deprecated)]
pub fn issue_tested_scorecard_claim(
    recorded: RecordedScorecard,
    source: &dyn RunSource,
    executor: Option<&mut dyn EpisodeExecutor>,
    tier: TierMeet,
    determinism: DetClass,
    conditions: FlagSet,
) -> Result<StudyRunVerdict, DoorwayRefusal> {
    if recorded.design_id().trim().is_empty() || recorded.controller_id().trim().is_empty() {
        return Err(DoorwayRefusal::scorecard_level(
            DoorwayRefusalCode::EmptyIdentity,
            "recorded scorecard requires non-empty design_id and controller_id",
        ));
    }
    if recorded.scorecard().total_episodes == 0 {
        return Err(DoorwayRefusal::scorecard_level(
            DoorwayRefusalCode::EmptyScorecard,
            "cannot issue a tested scorecard claim with zero recorded episodes",
        ));
    }

    let mut hasher = BlobHasher::new();
    hasher.update(b"frob.arena.scorecard-claim/1\0");
    feed_len_str(&mut hasher, &recorded.scorecard().battery_name);
    feed_len_str(&mut hasher, recorded.design_id());
    feed_len_str(&mut hasher, recorded.controller_id());

    let mut cached_runs: BTreeMap<String, StoredRunRecord> = BTreeMap::new();
    let mut counted: BTreeSet<(&str, WorldAddress)> = BTreeSet::new();
    let mut capped_to_estimated = conditions.has_origin_label();
    let mut synthetic_origin = false;

    for (task_name, row_index, ep) in recorded.recorded_episodes() {
        let run_key = ep.run.as_str();
        if !counted.insert((run_key, ep.world)) {
            return Err(DoorwayRefusal::row(
                DoorwayRefusalCode::DuplicateEpisode,
                task_name,
                row_index,
                &ep.run,
                ep.world,
                "an earlier row already counts this episode",
            ));
        }
        if !cached_runs.contains_key(run_key) {
            let fetched = source
                .lookup_run(&ep.run)
                .map_err(|err| {
                    DoorwayRefusal::row(
                        DoorwayRefusalCode::SourceError,
                        task_name,
                        row_index,
                        &ep.run,
                        ep.world,
                        format!("run lookup failed: {err}"),
                    )
                })?
                .ok_or_else(|| {
                    DoorwayRefusal::row(
                        DoorwayRefusalCode::MissingRun,
                        task_name,
                        row_index,
                        &ep.run,
                        ep.world,
                        "run not found in ledger",
                    )
                })?;
            cached_runs.insert(run_key.to_owned(), fetched);
        }
        let run_rec = &cached_runs[run_key];

        if let RunStatus::Unfinished(ref state) = run_rec.status {
            return Err(DoorwayRefusal::row(
                DoorwayRefusalCode::UnfinishedRun,
                task_name,
                row_index,
                &ep.run,
                ep.world,
                format!("run state is `{state}`, expected `completed`"),
            ));
        }

        if run_rec.design_id != recorded.design_id() {
            return Err(DoorwayRefusal::row(
                DoorwayRefusalCode::DesignMismatch,
                task_name,
                row_index,
                &ep.run,
                ep.world,
                format!(
                    "stored design_id `{}` differs from scorecard design_id `{}`",
                    run_rec.design_id,
                    recorded.design_id()
                ),
            ));
        }

        if run_rec.controller_id != recorded.controller_id() {
            return Err(DoorwayRefusal::row(
                DoorwayRefusalCode::ControllerMismatch,
                task_name,
                row_index,
                &ep.run,
                ep.world,
                format!(
                    "stored controller_id `{}` differs from scorecard controller_id `{}`",
                    run_rec.controller_id,
                    recorded.controller_id()
                ),
            ));
        }

        if run_rec.task != task_name {
            return Err(DoorwayRefusal::row(
                DoorwayRefusalCode::TaskMismatch,
                task_name,
                row_index,
                &ep.run,
                ep.world,
                format!("the run was judged on task `{}`", run_rec.task),
            ));
        }

        if run_rec.execution_class.is_capped_to_estimated() {
            capped_to_estimated = true;
            synthetic_origin = true;
        }

        let stored_ep = source
            .lookup_episode(&ep.run, ep.world)
            .map_err(|err| {
                DoorwayRefusal::row(
                    DoorwayRefusalCode::SourceError,
                    task_name,
                    row_index,
                    &ep.run,
                    ep.world,
                    format!("episode lookup failed: {err}"),
                )
            })?
            .ok_or_else(|| {
                DoorwayRefusal::row(
                    DoorwayRefusalCode::MissingEpisode,
                    task_name,
                    row_index,
                    &ep.run,
                    ep.world,
                    "episode not found in ledger",
                )
            })?;

        if stored_ep.world != ep.world {
            return Err(DoorwayRefusal::row(
                DoorwayRefusalCode::WorldAddressMismatch,
                task_name,
                row_index,
                &ep.run,
                ep.world,
                format!(
                    "stored world {:?} differs from claimed world {:?}",
                    stored_ep.world, ep.world
                ),
            ));
        }

        if stored_ep.trace_digest != ep.trace_digest {
            return Err(DoorwayRefusal::row(
                DoorwayRefusalCode::TraceDigestMismatch,
                task_name,
                row_index,
                &ep.run,
                ep.world,
                format!(
                    "stored trace_digest `{}` differs from claimed trace_digest `{}`",
                    stored_ep.trace_digest, ep.trace_digest
                ),
            ));
        }

        if !frob_core::planted!(crate::planted::CATALOG, "rc2-06-skip-verdict-check")
            && stored_ep.verdict != ep.outcome.verdict
        {
            return Err(DoorwayRefusal::row(
                DoorwayRefusalCode::VerdictMismatch,
                task_name,
                row_index,
                &ep.run,
                ep.world,
                format!(
                    "stored verdict `{:?}` differs from claimed verdict `{:?}`",
                    stored_ep.verdict, ep.outcome.verdict
                ),
            ));
        }

        feed_len_str(&mut hasher, task_name);
        hasher.update(&(row_index as u64).to_le_bytes());
        feed_len_str(&mut hasher, run_key);
        hasher.update(&ep.world.run_seed.to_le_bytes());
        hasher.update(&ep.world.namespace.to_le_bytes());
        hasher.update(&ep.world.world.to_le_bytes());
        hasher.update(&ep.world.episode.to_le_bytes());
        hasher.update(&ep.world.fork.to_le_bytes());
        hasher.update(ep.trace_digest.as_bytes());
        hasher.update(&[verdict_tag(ep.outcome.verdict)]);
    }

    let executed = match executor {
        _ if capped_to_estimated => false,
        Some(executor) => {
            for (task_name, row_index, ep) in recorded.recorded_episodes() {
                let refuse = |code, detail: String| {
                    DoorwayRefusal::row(code, task_name, row_index, &ep.run, ep.world, detail)
                };
                let again = executor
                    .execute(&ep.run, ep.world)
                    .map_err(|e| refuse(DoorwayRefusalCode::ExecutionFailed, e.to_string()))?;
                if again.trace_digest != ep.trace_digest || again.verdict != ep.outcome.verdict {
                    let detail = format!(
                        "recorded trace_digest `{}` and verdict `{:?}`, but running it gives `{}` and `{:?}`",
                        ep.trace_digest, ep.outcome.verdict, again.trace_digest, again.verdict
                    );
                    return Err(refuse(DoorwayRefusalCode::NotReproduced, detail));
                }
            }
            true
        }
        None => frob_core::planted!(crate::planted::CATALOG, "rc2-06-trust-ledger"),
    };

    let digest = hasher.finalize();
    let scorecard = recorded.into_scorecard();
    let input_ref = InputRef::new(
        digest,
        format!("/arena/scorecard/{}", scorecard.battery_name),
    );
    let claim = if synthetic_origin {
        ClaimProduct::synthetic_leaf(
            ClaimKind::DesignComparison,
            input_ref,
            Scope::default(),
            tier,
            determinism,
            conditions,
        )
    } else if executed {
        ClaimProduct::tested(
            ClaimKind::DesignComparison,
            input_ref,
            Scope::default(),
            tier,
            determinism,
            RealityScope::NoClaim,
            conditions,
        )
    } else {
        ClaimProduct::estimated(
            ClaimKind::DesignComparison,
            input_ref,
            Scope::default(),
            tier,
            determinism,
            RealityScope::NoClaim,
            conditions,
        )
    };
    Ok(StudyRunVerdict { scorecard, claim })
}

/// Issue the `Tested` claim of a fixed-n pre-analysis (`N24b-06`, theorem card T-26).
///
/// What was tested is every outcome the study can have: the record enumerates them in exact arithmetic. The claim is
/// about that table and nothing else. It speaks about no run, no robot and no reality, and does not say that one of the
/// alternatives is true. Until a checker accepts T-26 it is not `Certified`.
///
/// Only a worked-out record is accepted: its fields are private, and `PreAnalysis::parse` works a stored one out again. So
/// numbers written by hand cannot get this class.
///
/// # Errors
/// If the record cannot be written in canonical form.
#[allow(deprecated)]
pub fn issue_tested_preanalysis_claim(record: &PreAnalysis) -> Result<ClaimProduct, CanonError> {
    Ok(ClaimProduct::tested(
        ClaimKind::KnownAnswer,
        InputRef::new(hash_blob(&record.to_bytes()?), "/result"),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        RealityScope::NoClaim,
        FlagSet::new(),
    ))
}

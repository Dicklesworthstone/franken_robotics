//! L-10 dependency-inversion port traits and null implementations (`N34-06`, §34.3, §34.12).
//!
//! Lower crates reach higher-layer services without introducing upward dependency edges
//! (rule L-1) or pulling ledgers and async runtimes down the stack (rule L-5):
//!
//! - [`EvidenceSink`] (`evidence-sink`, implemented by `frob-chronicle`)
//! - [`TraceSource`] (`trace-source`, implemented by `frob-chronicle`)
//! - [`JobContext`] (`job-context`, implemented by `frob-verbs` and `frob-cli`)
//! - [`CertificateSink`] (`certificate-sink`, implemented by `frob-lemma`)
//!
//! Standing rules enforced by this module:
//! 1. Small, typed, synchronous signatures over `frob-core` values only (identities,
//!    typed SI quantities, structured refusals).
//! 2. Refusals pass through unchanged; cancellation is explicit via [`Cancelled`].
//! 3. Null implementations in [`null`] provide defined "no store attached" behavior,
//!    never fabricate success for trace or certificate requests, and label evidence
//!    they touch as `synthetic`.
//! 4. No source file in this module names any refusal code: callers attach the
//!    structured [`Refusal`] they want returned.
//! 5. No policy, scheduling, memoization, or estimation logic lives here (rule L-11).
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::fmt;

use crate::evidence::{ClaimKind, DetClass, EvidenceClass};
use crate::graph_id::{EvidenceId, EvidenceKind, TraceId};
use crate::id::{Blake3, hash_blob};
use crate::proof::object::ProofObject;
use crate::qty::Time;
use crate::refusal::Refusal;

/// Label attached to evidence touched by the [`null`] port implementations.
pub const SYNTHETIC_LABEL: &str = "synthetic";

// ---------------------------------------------------------------------------
// Small port data types (layer-0 values only; no policy, no async runtime)
// ---------------------------------------------------------------------------

/// One evidence item handed to an [`EvidenceSink`].
///
/// Carries the closed [`EvidenceKind`], claim kind, evidence class, determinism class,
/// content-addressed input digests, seed, raw payload bytes, and whether the item was
/// produced or touched by a synthetic/null port. Never carries a [`TraceId`] or
/// wall-clock timestamp so identical content always yields one identical [`EvidenceId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvidenceRecord<'a> {
    pub kind: EvidenceKind,
    pub claim_kind: ClaimKind,
    pub evidence_class: EvidenceClass,
    pub det_class: DetClass,
    pub inputs: &'a [Blake3],
    pub seed: u64,
    pub payload: &'a [u8],
    pub synthetic: bool,
}

impl<'a> EvidenceRecord<'a> {
    /// Construct a non-synthetic evidence record from its semantic parts.
    #[must_use]
    pub const fn new(
        kind: EvidenceKind,
        claim_kind: ClaimKind,
        evidence_class: EvidenceClass,
        det_class: DetClass,
        inputs: &'a [Blake3],
        seed: u64,
        payload: &'a [u8],
    ) -> Self {
        Self {
            kind,
            claim_kind,
            evidence_class,
            det_class,
            inputs,
            seed,
            payload,
            synthetic: false,
        }
    }

    /// Return an identical record marked with the `synthetic` label.
    #[must_use]
    pub const fn as_synthetic(mut self) -> Self {
        self.synthetic = true;
        self
    }

    /// Whether this record carries the `synthetic` provenance label.
    #[must_use]
    pub const fn is_synthetic(&self) -> bool {
        self.synthetic
    }

    /// Compute the deterministic D0 BLAKE3 digest of this record's semantic fields.
    #[must_use]
    pub fn content_digest(&self) -> Blake3 {
        let mut buf = Vec::with_capacity(
            128 + self.inputs.len().saturating_mul(Blake3::LEN) + self.payload.len(),
        );
        buf.extend_from_slice(b"frob.ports.evidence-record/1\0");
        push_len_prefixed(&mut buf, self.kind.as_str().as_bytes());
        push_len_prefixed(&mut buf, self.claim_kind.as_str().as_bytes());
        push_len_prefixed(&mut buf, self.evidence_class.as_str().as_bytes());
        push_len_prefixed(&mut buf, self.det_class.as_str().as_bytes());
        buf.push(u8::from(self.synthetic));
        buf.extend_from_slice(&self.seed.to_le_bytes());
        buf.extend_from_slice(&(self.inputs.len() as u64).to_le_bytes());
        for input in self.inputs {
            buf.extend_from_slice(input.as_bytes());
        }
        push_len_prefixed(&mut buf, self.payload);
        hash_blob(&buf)
    }

    /// Derive the content-addressed [`EvidenceId`] under `frob.evidence/1`.
    #[must_use]
    pub fn evidence_id(&self) -> EvidenceId {
        EvidenceId::compute(self.kind, self.content_digest())
    }
}

fn push_len_prefixed(buf: &mut Vec<u8>, bytes: &[u8]) {
    buf.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    buf.extend_from_slice(bytes);
}

/// Content-addressed identifier of a recorded run queried through [`TraceSource`].
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RunRef(pub Blake3);

impl RunRef {
    #[must_use]
    pub const fn from_digest(digest: Blake3) -> Self {
        Self(digest)
    }

    #[must_use]
    pub const fn digest(self) -> Blake3 {
        self.0
    }
}

impl fmt::Debug for RunRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RunRef({})", self.0)
    }
}

impl fmt::Display for RunRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// Logical address of one world instance inside a recorded run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorldAddr(pub u64);

impl WorldAddr {
    #[must_use]
    pub const fn new(index: u64) -> Self {
        Self(index)
    }

    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl fmt::Display for WorldAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "world:{}", self.0)
    }
}

/// Monotonic discrete simulation tick index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Tick(pub u64);

impl Tick {
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl fmt::Display for Tick {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "tick:{}", self.0)
    }
}

/// Half-open tick range `[start, end)` queried through [`TraceSource::columns`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TickRange {
    pub start: Tick,
    pub end: Tick,
}

impl TickRange {
    #[must_use]
    pub const fn new(start: Tick, end: Tick) -> Self {
        Self { start, end }
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.start.0 >= self.end.0
    }

    #[must_use]
    pub const fn len(self) -> u64 {
        self.end.0.saturating_sub(self.start.0)
    }
}

/// Logical name of one committed telemetry stream (for example `"state.q"`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StreamRef(String);

impl StreamRef {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for StreamRef {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl From<String> for StreamRef {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl fmt::Display for StreamRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Handle to a committed world snapshot at or before the requested tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SnapshotRef {
    pub run: RunRef,
    pub world: WorldAddr,
    pub tick: Tick,
    pub state_digest: Blake3,
    pub det_class: DetClass,
}

/// One fixed logical chunk of committed column bytes yielded by [`ColumnCursor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnChunk {
    pub range: TickRange,
    pub chunk_digest: Blake3,
    pub payload: Vec<u8>,
}

/// Synchronous cursor over committed column chunks returned by [`TraceSource::columns`].
pub struct ColumnCursor<'a> {
    inner: Box<dyn Iterator<Item = Result<ColumnChunk, Refusal>> + Send + 'a>,
}

impl<'a> ColumnCursor<'a> {
    /// Construct an empty cursor yielding zero chunks.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            inner: Box::new(std::iter::empty()),
        }
    }

    /// Construct a cursor backed by any synchronous `Send` chunk iterator.
    #[must_use]
    pub fn from_chunks<I>(iter: I) -> Self
    where
        I: IntoIterator<Item = Result<ColumnChunk, Refusal>>,
        I::IntoIter: Send + 'a,
    {
        Self {
            inner: Box::new(iter.into_iter()),
        }
    }

    /// Fetch the next logical column chunk, propagating any service refusal unchanged.
    #[allow(clippy::result_large_err)]
    pub fn next_chunk(&mut self) -> Option<Result<ColumnChunk, Refusal>> {
        self.inner.next()
    }
}

impl Iterator for ColumnCursor<'_> {
    type Item = Result<ColumnChunk, Refusal>;

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next()
    }
}

impl fmt::Debug for ColumnCursor<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ColumnCursor").finish_non_exhaustive()
    }
}

/// Cooperative cancellation signal returned by [`JobContext::checkpoint`].
///
/// Observing `Cancelled` is a request to drain and finalize cleanly at a safe boundary,
/// never an error to log and ignore.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cancelled;

impl fmt::Display for Cancelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("job cancelled at safe boundary")
    }
}

impl std::error::Error for Cancelled {}

/// Remaining execution budget in typed SI seconds across the four envelope axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BudgetView {
    pub wall: Time,
    pub cpu_core: Time,
    pub device: Time,
    pub checker: Time,
}

impl BudgetView {
    /// Construct a budget with explicit wall, CPU-core, device, and checker seconds.
    #[must_use]
    pub const fn new(wall: Time, cpu_core: Time, device: Time, checker: Time) -> Self {
        Self {
            wall,
            cpu_core,
            device,
            checker,
        }
    }

    /// Construct an exhausted zero budget across all four axes.
    #[must_use]
    pub const fn zero() -> Self {
        let z = Time::new(0.0);
        Self {
            wall: z,
            cpu_core: z,
            device: z,
            checker: z,
        }
    }

    /// Construct a budget giving the same time allowance on all four axes.
    #[must_use]
    pub const fn uniform(seconds: Time) -> Self {
        Self {
            wall: seconds,
            cpu_core: seconds,
            device: seconds,
            checker: seconds,
        }
    }

    /// Construct a wall-clock-only budget (other axes zero).
    #[must_use]
    pub const fn wall_only(wall: Time) -> Self {
        let z = Time::new(0.0);
        Self {
            wall,
            cpu_core: z,
            device: z,
            checker: z,
        }
    }

    /// True when every axis is finite and `<= 0.0`.
    #[must_use]
    pub fn is_zero(&self) -> bool {
        let vals = [
            self.wall.value(),
            self.cpu_core.value(),
            self.device.value(),
            self.checker.value(),
        ];
        vals.iter().all(|v| v.is_finite() && *v <= 0.0)
    }

    /// Attempt to subtract `cost` across all four axes without partial mutation.
    ///
    /// Returns `None` when the remaining budget is already zero, when any budget or cost
    /// value is negative or non-finite, or when any axis in `cost` exceeds the remaining
    /// budget on that axis.
    #[must_use]
    pub fn checked_sub(self, cost: Cost) -> Option<Self> {
        if self.is_zero() {
            return None;
        }
        Some(Self {
            wall: sub_budget_axis(self.wall, cost.wall)?,
            cpu_core: sub_budget_axis(self.cpu_core, cost.cpu_core)?,
            device: sub_budget_axis(self.device, cost.device)?,
            checker: sub_budget_axis(self.checker, cost.checker)?,
        })
    }
}

fn sub_budget_axis(remaining: Time, charge: Time) -> Option<Time> {
    let rem = remaining.value();
    let chg = charge.value();
    if !rem.is_finite() || !chg.is_finite() || rem < 0.0 || chg < 0.0 || chg > rem {
        return None;
    }
    Some(Time::new(rem - chg))
}

/// Resource cost in typed SI seconds deducted through [`JobContext::charge`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cost {
    pub wall: Time,
    pub cpu_core: Time,
    pub device: Time,
    pub checker: Time,
}

impl Cost {
    /// Construct a cost across wall, CPU-core, device, and checker seconds.
    #[must_use]
    pub const fn new(wall: Time, cpu_core: Time, device: Time, checker: Time) -> Self {
        Self {
            wall,
            cpu_core,
            device,
            checker,
        }
    }

    /// Construct a zero cost across all four axes.
    #[must_use]
    pub const fn zero() -> Self {
        let z = Time::new(0.0);
        Self {
            wall: z,
            cpu_core: z,
            device: z,
            checker: z,
        }
    }

    /// Construct a wall-clock-only cost (other axes zero).
    #[must_use]
    pub const fn wall(wall: Time) -> Self {
        let z = Time::new(0.0);
        Self {
            wall,
            cpu_core: z,
            device: z,
            checker: z,
        }
    }

    /// Construct a uniform cost across all four axes.
    #[must_use]
    pub const fn uniform(seconds: Time) -> Self {
        Self {
            wall: seconds,
            cpu_core: seconds,
            device: seconds,
            checker: seconds,
        }
    }
}

/// Borrowed reference to a plain [`ProofObject`] submitted through [`CertificateSink`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProofObjectRef<'a>(&'a ProofObject);

impl<'a> ProofObjectRef<'a> {
    #[must_use]
    pub const fn new(proof: &'a ProofObject) -> Self {
        Self(proof)
    }

    #[must_use]
    pub const fn as_proof(&self) -> &'a ProofObject {
        self.0
    }

    #[must_use]
    pub fn canonical_digest(&self) -> Blake3 {
        self.0.canonical_digest()
    }
}

impl<'a> From<&'a ProofObject> for ProofObjectRef<'a> {
    fn from(proof: &'a ProofObject) -> Self {
        Self(proof)
    }
}

/// Content-addressed digest of an accepted certificate bundle returned by [`CertificateSink`].
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BundleRef(pub Blake3);

impl BundleRef {
    #[must_use]
    pub const fn from_digest(digest: Blake3) -> Self {
        Self(digest)
    }

    #[must_use]
    pub const fn digest(self) -> Blake3 {
        self.0
    }
}

impl fmt::Debug for BundleRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BundleRef({})", self.0)
    }
}

impl fmt::Display for BundleRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

// ---------------------------------------------------------------------------
// Four standing L-10 inversion traits owned by `frob-core`
// ---------------------------------------------------------------------------

/// Standing L-10 inversion for writing evidence records without depending on `frob-chronicle`.
// frob:inversion evidence-sink
pub trait EvidenceSink: Send + Sync {
    /// Record one evidence item and return its content-derived identifier.
    ///
    /// Never blocks a hot loop: callers hand over a record per result or per chunk,
    /// not per simulation step.
    #[allow(clippy::result_large_err)]
    fn record(&self, item: EvidenceRecord<'_>) -> Result<EvidenceId, Refusal>;
}

/// Standing L-10 inversion for reading committed snapshots and column chunks without
/// depending on `frob-chronicle`.
// frob:inversion trace-source
pub trait TraceSource: Send + Sync {
    /// Return a committed snapshot of one world at or before `tick`, with its state
    /// digest and determinism class.
    #[allow(clippy::result_large_err)]
    fn snapshot(&self, run: RunRef, world: WorldAddr, tick: Tick) -> Result<SnapshotRef, Refusal>;

    /// Stream committed columns of one telemetry stream over a tick range, in fixed
    /// logical chunks.
    #[allow(clippy::result_large_err)]
    fn columns(
        &self,
        run: RunRef,
        world: WorldAddr,
        stream: StreamRef,
        range: TickRange,
    ) -> Result<ColumnCursor<'_>, Refusal>;
}

/// Standing L-10 inversion for observing cancellation, remaining budget, and trace
/// identity without depending on the daemon or async runtime.
// frob:inversion job-context
pub trait JobContext: Send + Sync {
    /// Observe cooperative cancellation at a safe boundary.
    fn checkpoint(&self) -> Result<(), Cancelled>;

    /// Inspect remaining wall, CPU-core, device, and checker seconds.
    fn budget(&self) -> BudgetView;

    /// Deduct resource cost; returns a refusal unchanged when the budget is exhausted
    /// so the caller stops at a safe boundary and publishes nothing partial.
    #[allow(clippy::result_large_err)]
    fn charge(&self, cost: Cost) -> Result<(), Refusal>;

    /// Return the execution trace identifier for correlation (never hashed into content IDs).
    fn trace_id(&self) -> TraceId;
}

/// Standing L-10 inversion for submitting plain proof objects to the certificate bundle
/// writer without depending on `frob-lemma` or `frob-cert`.
// frob:inversion certificate-sink
pub trait CertificateSink: Send + Sync {
    /// Hand a plain proof object to the bundle writer; returns the bundle hash once the
    /// offline checker accepts.
    #[allow(clippy::result_large_err)]
    fn submit(&self, proof: ProofObjectRef<'_>) -> Result<BundleRef, Refusal>;
}

// ---------------------------------------------------------------------------
// Defined "no store attached" implementations for lower-crate tests & CPU-only runs
// ---------------------------------------------------------------------------

/// Defined "no store attached" implementations of the four [`crate::ports`] traits.
///
/// These are real implementations (not store mocks) used by lower-crate unit tests and
/// standalone runs with no attached daemon or ledger. Evidence touched by these types
/// carries the `synthetic` label, and refusal-bearing ports return the caller-supplied
/// [`Refusal`] unchanged without naming any refusal code in `frob_core::ports`.
pub mod null {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::{
        BudgetView, BundleRef, Cancelled, CertificateSink, ColumnCursor, Cost, EvidenceRecord,
        EvidenceSink, JobContext, ProofObjectRef, RunRef, SYNTHETIC_LABEL, SnapshotRef, StreamRef,
        Tick, TickRange, TraceSource, WorldAddr,
    };
    use crate::graph_id::{EvidenceId, TraceId};
    use crate::refusal::Refusal;

    /// No-store [`EvidenceSink`]: records nothing, labels touched items `synthetic`, and
    /// returns the deterministic content-derived [`EvidenceId`].
    #[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
    pub struct NullEvidence;

    impl NullEvidence {
        #[must_use]
        pub const fn new() -> Self {
            Self
        }

        #[must_use]
        pub const fn label(&self) -> &'static str {
            SYNTHETIC_LABEL
        }
    }

    impl EvidenceSink for NullEvidence {
        fn record(&self, item: EvidenceRecord<'_>) -> Result<EvidenceId, Refusal> {
            let synthetic_item = item.as_synthetic();
            Ok(synthetic_item.evidence_id())
        }
    }

    /// No-store [`TraceSource`]: refuses every snapshot and column request with the exact
    /// [`Refusal`] supplied at construction, never fabricating an empty success.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct NullTrace {
        refusal: Refusal,
    }

    impl NullTrace {
        #[must_use]
        pub const fn refusing(refusal: Refusal) -> Self {
            Self { refusal }
        }

        #[must_use]
        pub const fn refusal(&self) -> &Refusal {
            &self.refusal
        }

        #[must_use]
        pub const fn label(&self) -> &'static str {
            SYNTHETIC_LABEL
        }
    }

    impl TraceSource for NullTrace {
        fn snapshot(
            &self,
            _run: RunRef,
            _world: WorldAddr,
            _tick: Tick,
        ) -> Result<SnapshotRef, Refusal> {
            Err(self.refusal.clone())
        }

        fn columns(
            &self,
            _run: RunRef,
            _world: WorldAddr,
            _stream: StreamRef,
            _range: TickRange,
        ) -> Result<ColumnCursor<'_>, Refusal> {
            Err(self.refusal.clone())
        }
    }

    /// Fixed-budget, cancellable [`JobContext`] for standalone runs and unit tests.
    ///
    /// Tracks remaining budget across all four envelope axes, returns `on_exhausted`
    /// unchanged when a charge exceeds remaining budget (or when starting from a zero
    /// budget), and exposes [`Self::cancel`] so tests can observe [`Cancelled`] at
    /// [`JobContext::checkpoint`].
    #[derive(Debug)]
    pub struct FixedJob {
        remaining: Mutex<BudgetView>,
        on_exhausted: Refusal,
        cancelled: AtomicBool,
        trace_id: TraceId,
    }

    impl FixedJob {
        #[must_use]
        pub const fn new(budget: BudgetView, on_exhausted: Refusal) -> Self {
            Self {
                remaining: Mutex::new(budget),
                on_exhausted,
                cancelled: AtomicBool::new(false),
                trace_id: TraceId::from_raw(0),
            }
        }

        #[must_use]
        pub const fn with_trace_id(mut self, trace_id: TraceId) -> Self {
            self.trace_id = trace_id;
            self
        }

        /// Raise the cancellation flag observed by subsequent [`JobContext::checkpoint`] calls.
        pub fn cancel(&self) {
            self.cancelled.store(true, Ordering::Release);
        }

        /// Check whether cancellation has been requested.
        #[must_use]
        pub fn is_cancelled(&self) -> bool {
            self.cancelled.load(Ordering::Acquire)
        }

        #[must_use]
        pub const fn label(&self) -> &'static str {
            SYNTHETIC_LABEL
        }
    }

    impl JobContext for FixedJob {
        fn checkpoint(&self) -> Result<(), Cancelled> {
            if self.cancelled.load(Ordering::Acquire) {
                Err(Cancelled)
            } else {
                Ok(())
            }
        }

        fn budget(&self) -> BudgetView {
            let guard = self
                .remaining
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard
        }

        fn charge(&self, cost: Cost) -> Result<(), Refusal> {
            let mut guard = self
                .remaining
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match guard.checked_sub(cost) {
                Some(updated) => {
                    *guard = updated;
                    Ok(())
                }
                None => Err(self.on_exhausted.clone()),
            }
        }

        fn trace_id(&self) -> TraceId {
            self.trace_id
        }
    }

    /// No-store [`CertificateSink`]: refuses every proof submission with the exact
    /// [`Refusal`] supplied at construction.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct NullCertificates {
        refusal: Refusal,
    }

    impl NullCertificates {
        #[must_use]
        pub const fn refusing(refusal: Refusal) -> Self {
            Self { refusal }
        }

        #[must_use]
        pub const fn refusal(&self) -> &Refusal {
            &self.refusal
        }

        #[must_use]
        pub const fn label(&self) -> &'static str {
            SYNTHETIC_LABEL
        }
    }

    impl CertificateSink for NullCertificates {
        fn submit(&self, _proof: ProofObjectRef<'_>) -> Result<BundleRef, Refusal> {
            Err(self.refusal.clone())
        }
    }
}

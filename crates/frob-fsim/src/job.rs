//! The job protocol between the referee's client and a worker process (`N33c-10`, `ADR-SUITE-02`).
//!
//! The two sides exchange whole jobs and bounded chunks, never a call per link or per tick. A job is
//! named by the hash of its content, and its steps are cut into chunks by a rule that depends on the
//! job alone, so a restarted worker produces the same chunks and the client can continue after the last
//! one it holds. No FrankenSim type appears here: the module is the same in both build modes.
//!
//! [`content`] defines what a job's blocks contain. [`wire`] turns these values into frames. Everything is exact (class D0).

pub mod content;
#[cfg(test)]
mod tests;
pub mod wire;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::num::NonZeroU64;
use std::ops::Deref;

use frob_core::canon::{CanonError, CanonInt};
use frob_core::id::{Blake3, BlobHasher, hash_blob};
use frob_core::json::{self, Limits};
use frob_core::refusal::RefusalCode;

/// The protocol a worker announces in its first frame.
pub const PROTOCOL: &str = "frob.fsim-job/1";
/// Steps in a chunk unless the job says otherwise.
pub const DEFAULT_CHUNK_STEPS: NonZeroU64 = NonZeroU64::new(250).unwrap();

/// Bytes the protocol carries without reading them. They may come from a private scene, so `Debug` shows
/// their size and hash only.
#[derive(Clone, PartialEq, Eq)]
pub struct Block(pub Vec<u8>);

impl fmt::Debug for Block {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Block({} bytes, {})", self.0.len(), hash_blob(&self.0))
    }
}

impl Deref for Block {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

/// Everything a worker needs to run one rollout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The stack receipt the caller expects the referee to have been built under.
    pub stack_receipt: Blake3,
    /// The compiled referee model.
    pub model: Block,
    pub scene: Block,
    pub initial_states: Block,
    pub control: Control,
    /// Number of steps. Zero evaluates the outputs at the initial states.
    pub horizon: u64,
    pub cadence: Cadence,
    pub seeds: Vec<u64>,
    /// What each chunk contains, in this order. No output may appear twice.
    pub outputs: Vec<Output>,
}

impl Job {
    /// BLAKE3 of the canonical header without its `job_hash`, followed by the blocks.
    ///
    /// # Errors
    ///
    /// An output that appears twice or has an unusable column name.
    pub fn hash(&self) -> Result<Blake3, ProtocolError> {
        let mut hasher = BlobHasher::new();
        hasher.update(wire::job_header(self, None)?.as_bytes());
        for block in self.blocks() {
            hasher.update(block);
        }
        Ok(hasher.finalize())
    }

    #[must_use]
    pub fn partition(&self) -> Partition {
        Partition::new(self.horizon, self.cadence.chunk_steps)
    }

    /// The binary blocks in the order of their header members.
    fn blocks(&self) -> [&[u8]; 4] {
        [
            self.control.bytes(),
            &self.initial_states,
            &self.model,
            &self.scene,
        ]
    }

    fn check_outputs(&self) -> Result<(), ProtocolError> {
        let mut seen = BTreeSet::new();
        for output in &self.outputs {
            if let Output::State(column) = output {
                json::validate_identifier(column)
                    .map_err(|e| ProtocolError::Header(format!("state column: {e}")))?;
            }
            if !seen.insert(output) {
                return Err(ProtocolError::Header(format!(
                    "output `{output}` is listed twice"
                )));
            }
        }
        Ok(())
    }
}

/// Where the control inputs of a job come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Control {
    /// Inputs computed before the run.
    Schedule(Block),
    /// A controller that the worker evaluates.
    Program(Block),
}

impl Control {
    fn kind(&self) -> &'static str {
        match self {
            Self::Schedule(_) => "schedule",
            Self::Program(_) => "program",
        }
    }

    fn bytes(&self) -> &[u8] {
        match self {
            Self::Schedule(bytes) | Self::Program(bytes) => bytes,
        }
    }
}

/// The step size and how steps are grouped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cadence {
    dt: [NonZeroU64; 2],
    chunk_steps: NonZeroU64,
    sample_every: NonZeroU64,
}

impl Cadence {
    /// A step of `dt[0] / dt[1]` seconds, `chunk_steps` steps in a chunk, one sample every
    /// `sample_every` steps.
    ///
    /// # Errors
    ///
    /// `dt` is not reduced to lowest terms. It is never reduced silently, because the job's hash covers
    /// the pair as written.
    pub fn new(
        dt: [NonZeroU64; 2],
        chunk_steps: NonZeroU64,
        sample_every: NonZeroU64,
    ) -> Result<Self, ProtocolError> {
        let [num, den] = dt.map(|n| CanonInt::from_u64(n.get()));
        if !num.is_coprime_with(&den) {
            return Err(ProtocolError::Header(format!(
                "step of {}/{} s is not in lowest terms",
                dt[0], dt[1]
            )));
        }
        Ok(Self {
            dt,
            chunk_steps,
            sample_every,
        })
    }

    /// Numerator and denominator of the step in seconds.
    #[must_use]
    pub const fn dt(&self) -> [NonZeroU64; 2] {
        self.dt
    }

    #[must_use]
    pub const fn chunk_steps(&self) -> NonZeroU64 {
        self.chunk_steps
    }

    #[must_use]
    pub const fn sample_every(&self) -> NonZeroU64 {
        self.sample_every
    }
}

/// One thing a job asks for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Output {
    /// A named column of the state, in `f64`.
    State(String),
    Events,
    Digests,
    EnergyLedger,
}

impl fmt::Display for Output {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::State(column) => write!(f, "state:{column}"),
            Self::Events => f.write_str("events"),
            Self::Digests => f.write_str("digests"),
            Self::EnergyLedger => f.write_str("energy-ledger"),
        }
    }
}

impl Output {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "events" => Some(Self::Events),
            "digests" => Some(Self::Digests),
            "energy-ledger" => Some(Self::EnergyLedger),
            _ => text
                .strip_prefix("state:")
                .map(|column| Self::State(column.to_owned())),
        }
    }
}

/// The steps one chunk covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extent {
    pub index: u64,
    pub first_step: u64,
    pub steps: u64,
    /// The job ends with this chunk.
    pub is_final: bool,
}

impl Extent {
    /// The last step covered, or none for the chunk of a zero-step job.
    #[must_use]
    pub const fn last_step(&self) -> Option<u64> {
        match self.steps.checked_sub(1) {
            Some(more) => Some(self.first_step + more),
            None => None,
        }
    }
}

/// How a job's steps are cut into chunks: chunk `k` holds the steps from `k * chunk_steps` up to the
/// next chunk or the horizon. A zero-step job has one empty chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Partition {
    horizon: u64,
    chunk_steps: NonZeroU64,
}

impl Partition {
    #[must_use]
    pub const fn new(horizon: u64, chunk_steps: NonZeroU64) -> Self {
        Self {
            horizon,
            chunk_steps,
        }
    }

    /// Number of chunks, at least one.
    #[must_use]
    pub const fn count(&self) -> u64 {
        if self.horizon == 0 {
            1
        } else {
            self.horizon.div_ceil(self.chunk_steps.get())
        }
    }

    #[must_use]
    pub fn extent(&self, index: u64) -> Option<Extent> {
        let count = self.count();
        if index >= count {
            return None;
        }
        // Below the horizon for every index under the count, so this cannot overflow.
        let first_step = index * self.chunk_steps.get();
        Some(Extent {
            index,
            first_step,
            steps: (self.horizon - first_step).min(self.chunk_steps.get()),
            is_final: index + 1 == count,
        })
    }

    pub fn extents(&self) -> impl Iterator<Item = Extent> + use<> {
        let partition = *self;
        (0..self.count()).filter_map(move |index| partition.extent(index))
    }
}

/// The results of one extent. The digest binds them to the job and to their place in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    job_hash: Blake3,
    extent: Extent,
    columns: Block,
    events: Block,
    digest: Blake3,
}

impl Chunk {
    /// `columns` are little-endian and in the order of the job's outputs; `events` is a canonical JSON
    /// array, `[]` when there are none.
    ///
    /// # Errors
    ///
    /// `events` is something else.
    pub fn new(
        job_hash: Blake3,
        extent: Extent,
        columns: Block,
        events: Block,
    ) -> Result<Self, ProtocolError> {
        check_events(&events)?;
        let digest = chunk_digest(&job_hash, &extent, &columns, &events);
        Ok(Self {
            job_hash,
            extent,
            columns,
            events,
            digest,
        })
    }

    /// Accept the chunk as part of the job `job_hash` with this partition.
    ///
    /// # Errors
    ///
    /// The chunk belongs to another job, or its steps are not the ones the partition gives its index.
    /// A range chosen by the sender could overlap a chunk that is already held.
    pub fn check_place(
        &self,
        job_hash: &Blake3,
        partition: &Partition,
    ) -> Result<(), ProtocolError> {
        if self.job_hash != *job_hash {
            return Err(ProtocolError::OtherJob);
        }
        if frob_core::planted!(crate::planted::CATALOG, "sender-tick-range") {
            return Ok(());
        }
        if partition.extent(self.extent.index) != Some(self.extent) {
            return Err(ProtocolError::NotAnExtent(self.extent));
        }
        Ok(())
    }

    #[must_use]
    pub const fn job_hash(&self) -> &Blake3 {
        &self.job_hash
    }

    #[must_use]
    pub const fn extent(&self) -> Extent {
        self.extent
    }

    #[must_use]
    pub fn columns(&self) -> &[u8] {
        &self.columns
    }

    #[must_use]
    pub fn events(&self) -> &[u8] {
        &self.events
    }

    /// Equal for two runs exactly when their outputs are the same bits.
    #[must_use]
    pub const fn digest(&self) -> &Blake3 {
        &self.digest
    }
}

fn chunk_digest(job_hash: &Blake3, extent: &Extent, columns: &[u8], events: &[u8]) -> Blake3 {
    let mut hasher = BlobHasher::new();
    hasher.update(job_hash.as_bytes());
    if !frob_core::planted!(crate::planted::CATALOG, "digest-without-index") {
        hasher.update(&extent.index.to_le_bytes());
    }
    hasher.update(&extent.first_step.to_le_bytes());
    hasher.update(&extent.steps.to_le_bytes());
    hasher.update(columns);
    if !frob_core::planted!(crate::planted::CATALOG, "digest-without-events") {
        hasher.update(events);
    }
    hasher.finalize()
}

fn check_events(events: &[u8]) -> Result<(), ProtocolError> {
    let limits = Limits {
        max_bytes: wire::MAX_FRAME_BYTES as usize,
        ..Limits::default()
    };
    let bad = |what: String| ProtocolError::Header(format!("events: {what}"));
    let array = json::admit(events, &limits).map_err(|e| bad(e.to_string()))?;
    if array.value().as_array().is_none() {
        return Err(bad("not an array".to_owned()));
    }
    let canonical = array.into_canonical().map_err(|e| bad(e.to_string()))?;
    if canonical.as_bytes() != events {
        return Err(bad("not canonical".to_owned()));
    }
    Ok(())
}

/// How the worker's build was identified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptClass {
    /// Built from clean sibling trees.
    Gate,
    /// Built from trees with uncommitted changes. Its results can never support a passed gate.
    Development,
}

/// The first frame a worker sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    pub protocol: String,
    /// The stack receipt the worker was built under.
    pub stack_receipt: Blake3,
    pub receipt_class: ReceiptClass,
    /// Airlock groups the worker was compiled with.
    pub groups: BTreeSet<String>,
    /// Limits of the worker by name, such as `sustained_contact_capacity`.
    pub capacities: BTreeMap<String, u64>,
    pub pid: u32,
}

impl Hello {
    /// Check that this worker may be given jobs that expect `stack_receipt`.
    ///
    /// # Errors
    ///
    /// The worker speaks another protocol, or was built from another stack.
    pub fn check(&self, stack_receipt: &Blake3) -> Result<(), WrongWorker> {
        if self.protocol != PROTOCOL {
            return Err(WrongWorker::Protocol(self.protocol.clone()));
        }
        if self.stack_receipt != *stack_receipt {
            return Err(WrongWorker::Receipt {
                expected: *stack_receipt,
                worker: self.stack_receipt,
            });
        }
        Ok(())
    }
}

/// Why a worker cannot be used. The supervisor reports it as `FROB-REF-791`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WrongWorker {
    /// The protocol the worker speaks.
    Protocol(String),
    Receipt {
        expected: Blake3,
        worker: Blake3,
    },
}

impl fmt::Display for WrongWorker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Protocol(theirs) => write!(
                f,
                "the worker speaks `{theirs}` and this client `{PROTOCOL}`"
            ),
            Self::Receipt { expected, worker } => write!(
                f,
                "the worker was built under stack receipt {worker}, the job expects {expected}"
            ),
        }
    }
}

impl std::error::Error for WrongWorker {}

/// The worker will not run a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refuse {
    pub job_hash: Blake3,
    pub code: RefusalCode,
    /// FrankenSim's own reason, unchanged.
    pub upstream_reason: String,
}

/// Sent just before a resubmitted job: the client holds every chunk before `next_index`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resume {
    pub job_hash: Blake3,
    pub next_index: u64,
}

/// The client no longer wants a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancel {
    pub job_hash: Blake3,
}

/// Why a frame or a chunk was not accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    /// The stream ended between two frames.
    Closed,
    /// The stream or the frame ended too early.
    Truncated,
    Io(std::io::ErrorKind),
    /// Payload size in bytes, over [`wire::MAX_FRAME_BYTES`].
    TooLarge(u64),
    UnknownKind(u8),
    /// A frame of a known kind that the receiver does not take.
    Unexpected(u8),
    /// A header that cannot be read, or a value that cannot be written as one.
    Header(String),
    /// The header is not the one that belongs to the frame's content. The first difference is at this
    /// byte.
    Mismatch(usize),
    /// Bytes after the last block.
    TrailingBytes(usize),
    /// The chunk belongs to another job.
    OtherJob,
    /// The chunk's steps are not an extent of the job's partition.
    NotAnExtent(Extent),
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => f.write_str("the stream ended"),
            Self::Truncated => f.write_str("the frame is cut off"),
            Self::Io(kind) => write!(f, "reading or writing a frame failed: {kind}"),
            Self::TooLarge(bytes) => write!(
                f,
                "a payload of {bytes} bytes is over the limit of {}",
                wire::MAX_FRAME_BYTES
            ),
            Self::UnknownKind(kind) => write!(f, "unknown frame kind {kind}"),
            Self::Unexpected(kind) => write!(f, "a frame of kind {kind} does not belong here"),
            Self::Header(why) => write!(f, "bad frame header: {why}"),
            Self::Mismatch(at) => write!(
                f,
                "the header does not belong to the frame's content (first difference at byte {at})"
            ),
            Self::TrailingBytes(bytes) => write!(f, "{bytes} bytes after the last block"),
            Self::OtherJob => f.write_str("the chunk belongs to another job"),
            Self::NotAnExtent(e) => write!(
                f,
                "chunk {} with {} steps from step {} is not part of the job's partition",
                e.index, e.steps, e.first_step
            ),
        }
    }
}

impl std::error::Error for ProtocolError {}

impl From<CanonError> for ProtocolError {
    fn from(e: CanonError) -> Self {
        Self::Header(e.to_string())
    }
}

//! Fork vocabulary and the `ForkService` L-10 dependency-inversion trait (`N27a-01`, §27.3–§27.5, §34.3).
//!
//! Shared across three workspace layers without upward dependencies (rule L-1):
//! - Layer 0 (`frob-core`): defines the plain fork data types, canonical JSON codecs,
//!   deterministic child-address / child-key derivations, and [`ForkService`].
//! - Layer 4 (`frob-control`) and Layer 5 (`frob-autopsy`, `frob-nemesis`): consume
//!   `&dyn ForkService` beside `&dyn JobContext` without depending on Layer 6.
//! - Layer 6 (`frob-chronicle`): implements `ForkService` (`fork-service` row in
//!   `crates/xtask/src/inversions.rs`, authorized by `docs/adr/ADR-WS-07-fork-service-inversion.md`).
//!
//! Determinism class D0 (exact); zero `unsafe`; zero `serde`; zero stdout/stderr prints (L-7).

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use crate::canon::{
    CanonError, CanonInt, Canonical, CanonicalBytes, Object, Value as CanonValue, to_canonical,
};
use crate::id::{Blake3, EpisodeId, IdError, SchemaName, identity};
use crate::json::{AdmissionFault, FaultKind, INT53_MAX, INT53_MIN, Json, Limits, Spanned, admit};
use crate::ports::{JobContext, Tick};
use crate::proof::num::{ProofError, Ratio};
use crate::refusal::Refusal;

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Validation, encoding, or canonical JSON decoding error for fork vocabulary types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForkError {
    EmptyChangeSet,
    EmptyIdentifier {
        field: &'static str,
    },
    InvalidIdentifierChar {
        field: &'static str,
        code_point: u32,
    },
    InvalidPerturbationSize {
        detail: String,
    },
    RekeyStreamMismatch {
        detail: String,
    },
    InvalidNumber {
        detail: String,
    },
    InvalidCanonicalBytes {
        detail: String,
    },
    InvalidId(IdError),
    Canon(CanonError),
    JsonAdmission(AdmissionFault),
    JsonShape {
        field: String,
        detail: String,
    },
    Proof(ProofError),
}

impl fmt::Display for ForkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyChangeSet => f.write_str("cannot classify an empty set of fork classes"),
            Self::EmptyIdentifier { field } => {
                write!(f, "fork identifier `{field}` cannot be empty")
            }
            Self::InvalidIdentifierChar { field, code_point } => write!(
                f,
                "fork identifier `{field}` contains disallowed control code point U+{code_point:04X}"
            ),
            Self::InvalidPerturbationSize { detail } => {
                write!(f, "invalid perturbation size: {detail}")
            }
            Self::RekeyStreamMismatch { detail } => {
                write!(f, "rekey perturbation/stream-mode mismatch: {detail}")
            }
            Self::InvalidNumber { detail } => write!(f, "invalid canonical JSON number: {detail}"),
            Self::InvalidCanonicalBytes { detail } => {
                write!(f, "invalid canonical address bytes: {detail}")
            }
            Self::InvalidId(err) => fmt::Display::fmt(err, f),
            Self::Canon(err) => fmt::Display::fmt(err, f),
            Self::JsonAdmission(err) => fmt::Display::fmt(err, f),
            Self::JsonShape { field, detail } => {
                write!(f, "invalid fork JSON at `{field}`: {detail}")
            }
            Self::Proof(err) => fmt::Display::fmt(err, f),
        }
    }
}

impl std::error::Error for ForkError {}

impl From<IdError> for ForkError {
    fn from(value: IdError) -> Self {
        Self::InvalidId(value)
    }
}

impl From<CanonError> for ForkError {
    fn from(value: CanonError) -> Self {
        Self::Canon(value)
    }
}

impl From<AdmissionFault> for ForkError {
    fn from(value: AdmissionFault) -> Self {
        Self::JsonAdmission(value)
    }
}

impl From<ProofError> for ForkError {
    fn from(value: ProofError) -> Self {
        Self::Proof(value)
    }
}

// ---------------------------------------------------------------------------
// ForkClass (exactly five, ordered by how much checkpoint state survives)
// ---------------------------------------------------------------------------

/// The classification every requested change receives before anything is restored.
///
/// Exactly five variants exist, ordered by how much of the parent checkpoint survives:
/// `Continuation < Exogenous < Information < ContactAffecting < Structural`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ForkClass {
    /// Null fork, placebo, replay, or teleport: restored bit for bit.
    Continuation,
    /// Restart at the fork tick; nothing regenerated.
    Exogenous,
    /// Fork tick; packet queues and filter state re-initialized; may be labelled diagnostic.
    Information,
    /// Fork tick; contact memory discarded; first solve cold; labelled.
    ContactAffecting,
    /// Design parameters changed: authored initial condition, settled again.
    Structural,
}

impl ForkClass {
    /// Exact number of closed fork classes.
    pub const COUNT: usize = 5;

    /// All five fork classes in strict ascending order.
    pub const ALL: [Self; Self::COUNT] = [
        Self::Continuation,
        Self::Exogenous,
        Self::Information,
        Self::ContactAffecting,
        Self::Structural,
    ];

    /// Canonical wire string for JSON serialization.
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Continuation => "continuation",
            Self::Exogenous => "exogenous",
            Self::Information => "information",
            Self::ContactAffecting => "contact-affecting",
            Self::Structural => "structural",
        }
    }

    /// Alias of [`Self::wire_name`].
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.wire_name()
    }

    /// Parse one of the five fixed wire strings.
    pub fn parse_wire(s: &str) -> Result<Self, ForkError> {
        match s {
            "continuation" => Ok(Self::Continuation),
            "exogenous" => Ok(Self::Exogenous),
            "information" => Ok(Self::Information),
            "contact-affecting" => Ok(Self::ContactAffecting),
            "structural" => Ok(Self::Structural),
            other => Err(ForkError::JsonShape {
                field: "class".to_owned(),
                detail: format!("unknown fork class `{other}`"),
            }),
        }
    }

    /// Class of a non-empty change set: the maximum under the total order on [`ForkClass`].
    pub fn classify_set(classes: &[Self]) -> Result<Self, ForkError> {
        classes
            .iter()
            .copied()
            .max()
            .ok_or(ForkError::EmptyChangeSet)
    }

    /// Maximum class across an arbitrary iterator, returning `None` when empty.
    #[must_use]
    pub fn of_set(classes: impl IntoIterator<Item = Self>) -> Option<Self> {
        classes.into_iter().max()
    }

    /// Serialize to canonical JSON bytes.
    pub fn to_canonical_json(self) -> Result<CanonicalBytes, ForkError> {
        Ok(to_canonical(&self)?)
    }

    /// Decode from canonical JSON bytes.
    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        let s = expect_str(val, field)?;
        Self::parse_wire(s).map_err(|_| ForkError::JsonShape {
            field: field.to_owned(),
            detail: format!("unknown fork class `{s}`"),
        })
    }
}

impl fmt::Display for ForkClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.wire_name())
    }
}

impl FromStr for ForkClass {
    type Err = ForkError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse_wire(s)
    }
}

impl Canonical for ForkClass {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.str(self.wire_name());
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Validated string-backed path and identifier newtypes
// ---------------------------------------------------------------------------

fn validate_non_empty_ident(s: &str, field: &'static str) -> Result<(), ForkError> {
    if s.trim().is_empty() {
        return Err(ForkError::EmptyIdentifier { field });
    }
    for ch in s.chars() {
        let cp = ch as u32;
        if cp < 0x20 || cp == 0x7F {
            return Err(ForkError::InvalidIdentifierChar {
                field,
                code_point: cp,
            });
        }
    }
    Ok(())
}

macro_rules! define_string_ident {
    ($(#[doc = $doc:literal] $name:ident => $field:literal),+ $(,)?) => {$(
        #[doc = $doc]
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            /// Construct a validated non-empty identifier without ASCII control characters.
            pub fn new(value: impl Into<String>) -> Result<Self, ForkError> {
                let s = value.into();
                validate_non_empty_ident(&s, $field)?;
                Ok(Self(s))
            }

            /// Borrow the underlying string slice.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// Consume and return the owned string.
            #[must_use]
            pub fn into_inner(self) -> String {
                self.0
            }

            pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
                let s = expect_str(val, field)?;
                Self::new(s)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl FromStr for $name {
            type Err = ForkError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::new(s)
            }
        }

        impl Canonical for $name {
            fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
                w.str(&self.0);
                Ok(())
            }
        }
    )+};
}

define_string_ident! {
    #[doc = "Factor path inside a scene or model (e.g. `\"scene./floor/patch[galley-2]/film\"`, `\"model.joint[*.knee].gear_ratio\"`)."]
    FactorPath => "factor_path",
    #[doc = "Checkpoint field path (e.g. `\"checkpoint.contact.memory\"`)."]
    FieldPath => "field_path",
    #[doc = "Declared physical or informational mechanism identifier for an [`Intervention`]."]
    MechanismId => "mechanism_id",
    #[doc = "Simulation stage identifier named on a [`NullReplay::Mismatch`]."]
    StageId => "stage_id",
    #[doc = "State coordinate identifier named on a [`Perturbation::State`]."]
    CoordId => "coord_id",
    #[doc = "Named randomness stream identifier (e.g. `\"disturbance.push\"`)."]
    StreamId => "stream_id",
}

// ---------------------------------------------------------------------------
// Hash-backed identifiers: ForkId (`f:<hex>`) and ChildKey
// ---------------------------------------------------------------------------

/// Content-addressed fork identifier rendered as `f:<64 lower-case hex>`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ForkId(Blake3);

impl ForkId {
    pub const PREFIX: &'static str = "f:";

    #[must_use]
    pub const fn from_digest(digest: Blake3) -> Self {
        Self(digest)
    }

    #[must_use]
    pub const fn digest(self) -> Blake3 {
        self.0
    }

    pub fn parse(s: &str) -> Result<Self, IdError> {
        let hex = s
            .strip_prefix(Self::PREFIX)
            .ok_or_else(|| IdError::InvalidPrefix {
                expected: Self::PREFIX,
                input: s.to_owned(),
            })?;
        Ok(Self(Blake3::from_hex(hex)?))
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        let s = expect_str(val, field)?;
        Ok(Self::parse(s)?)
    }
}

impl fmt::Display for ForkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", Self::PREFIX, self.0)
    }
}

impl fmt::Debug for ForkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ForkId({}{})", Self::PREFIX, self.0)
    }
}

impl FromStr for ForkId {
    type Err = IdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Canonical for ForkId {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.str(&self.to_string());
        Ok(())
    }
}

/// Content-addressed key of one child specification within a fork.
///
/// Derived solely from the five specification fields of [`ChildSpec`] (`changes`,
/// `perturbation`, `series`, `index`, `streams`) — never from siblings, slot, arrival
/// order, or `horizon`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChildKey(Blake3);

impl ChildKey {
    #[must_use]
    pub const fn from_digest(digest: Blake3) -> Self {
        Self(digest)
    }

    #[must_use]
    pub const fn digest(self) -> Blake3 {
        self.0
    }

    #[must_use]
    pub fn to_hex(&self) -> String {
        self.0.to_hex()
    }

    pub fn from_hex(s: &str) -> Result<Self, IdError> {
        Ok(Self(Blake3::from_hex(s)?))
    }

    /// Derive the deterministic D0 [`ChildKey`] from the five specification fields of `spec`.
    ///
    /// Fails closed if `spec` fails validation (for example a mismatched rekey perturbation
    /// and stream mode).
    pub fn derive(spec: &ChildSpec) -> Result<Self, ForkError> {
        spec.validate()?;
        let changes_schema = SchemaName::new("fork.change-set", 1)?;
        let changes_canon = to_canonical(&ChangesList(&spec.changes))?;
        let changes_hash = identity(&changes_schema, &changes_canon);

        let key_schema = SchemaName::new("fork.child-key", 1)?;
        let key_payload = ChildKeyPayload {
            changes_hash,
            perturbation: &spec.perturbation,
            series: spec.series,
            index: spec.index,
            streams: &spec.streams,
        };
        let payload_canon = to_canonical(&key_payload)?;
        Ok(Self(identity(&key_schema, &payload_canon)))
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        let s = expect_str(val, field)?;
        Ok(Self::from_hex(s)?)
    }
}

impl fmt::Display for ChildKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl fmt::Debug for ChildKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChildKey({})", self.0)
    }
}

impl FromStr for ChildKey {
    type Err = IdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_hex(s)
    }
}

impl Canonical for ChildKey {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.str(&self.to_hex());
        Ok(())
    }
}

struct ChangesList<'a>(&'a [Intervention]);

impl Canonical for ChangesList<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.array(|a| {
            for item in self.0 {
                a.push_term(item)?;
            }
            Ok(())
        })
    }
}

struct ChildKeyPayload<'a> {
    changes_hash: Blake3,
    perturbation: &'a Perturbation,
    series: SeriesTag,
    index: u32,
    streams: &'a StreamMode,
}

impl Canonical for ChildKeyPayload<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("changes_hash", &self.changes_hash.to_hex())?;
            o.int53("index", i64::from(self.index))?;
            o.member_term("perturbation", self.perturbation)?;
            o.member_term("series", &self.series)?;
            o.member_term("streams", self.streams)?;
            Ok(())
        })
    }
}

// ---------------------------------------------------------------------------
// Addresses: WorldAddr, ForkStep, ForkPath, ChildAddr
// ---------------------------------------------------------------------------

/// Address of an ordinary simulated world: `(run_seed, world, episode)`.
///
/// Canonical byte encoding is 24 little-endian bytes:
/// `run_seed (8 B) || world (8 B) || episode (8 B)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorldAddr {
    pub run_seed: u64,
    pub world: u64,
    pub episode: u64,
}

impl WorldAddr {
    /// Byte length of [`Self::canonical_bytes`].
    pub const CANONICAL_BYTE_LEN: usize = 24;

    #[must_use]
    pub const fn new(run_seed: u64, world: u64, episode: u64) -> Self {
        Self {
            run_seed,
            world,
            episode,
        }
    }

    /// Deterministic D0 canonical byte encoding of `(run_seed, world, episode)`.
    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::CANONICAL_BYTE_LEN);
        out.extend_from_slice(&self.run_seed.to_le_bytes());
        out.extend_from_slice(&self.world.to_le_bytes());
        out.extend_from_slice(&self.episode.to_le_bytes());
        out
    }

    /// Decode a [`WorldAddr`] from its exact 24-byte canonical encoding.
    pub fn decode_canonical_bytes(bytes: &[u8]) -> Result<Self, ForkError> {
        if bytes.len() != Self::CANONICAL_BYTE_LEN {
            return Err(ForkError::InvalidCanonicalBytes {
                detail: format!(
                    "expected {} bytes for WorldAddr, got {}",
                    Self::CANONICAL_BYTE_LEN,
                    bytes.len()
                ),
            });
        }
        let run_seed = u64::from_le_bytes(bytes[0..8].try_into().unwrap_or([0; 8]));
        let world = u64::from_le_bytes(bytes[8..16].try_into().unwrap_or([0; 8]));
        let episode = u64::from_le_bytes(bytes[16..24].try_into().unwrap_or([0; 8]));
        Ok(Self {
            run_seed,
            world,
            episode,
        })
    }

    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        expect_exact_keys(val, field, &["episode", "run_seed", "world"])?;
        let run_seed = get_u64str(val, field, "run_seed")?;
        let world = get_u64str(val, field, "world")?;
        let episode = get_u64str(val, field, "episode")?;
        Ok(Self {
            run_seed,
            world,
            episode,
        })
    }
}

impl Canonical for WorldAddr {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.u64str("episode", self.episode)?;
            o.u64str("run_seed", self.run_seed)?;
            o.u64str("world", self.world)?;
            Ok(())
        })
    }
}

/// One nesting step in a [`ForkPath`]: `(fork, child)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ForkStep {
    pub fork: ForkId,
    pub child: ChildKey,
}

impl ForkStep {
    /// Fixed byte length of one encoded step (`32 B ForkId + 32 B ChildKey`).
    pub const CANONICAL_BYTE_LEN: usize = Blake3::LEN * 2;

    #[must_use]
    pub const fn new(fork: ForkId, child: ChildKey) -> Self {
        Self { fork, child }
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        expect_exact_keys(val, field, &["child", "fork"])?;
        let fork = ForkId::from_json(req_field(val, field, "fork")?, &format!("{field}.fork"))?;
        let child =
            ChildKey::from_json(req_field(val, field, "child")?, &format!("{field}.child"))?;
        Ok(Self { fork, child })
    }
}

impl Canonical for ForkStep {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.member_term("child", &self.child)?;
            o.member_term("fork", &self.fork)?;
            Ok(())
        })
    }
}

/// Sequence of fork steps from a base [`WorldAddr`] to a child world.
///
/// Empty for an ordinary (unforked) world.
///
/// Canonical byte encoding:
/// - Empty path: `0` bytes (so `ChildAddr { base, path: ForkPath::empty() }` encodes
///   byte-for-byte identically to `base`).
/// - Non-empty path of `k >= 1` steps: `k` as `u64` little-endian (`8` bytes) followed by
///   `k` fixed-width `64`-byte steps (`fork.digest() || child.digest()`).
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ForkPath(pub Vec<ForkStep>);

impl ForkPath {
    #[must_use]
    pub const fn empty() -> Self {
        Self(Vec::new())
    }

    #[must_use]
    pub const fn new(steps: Vec<ForkStep>) -> Self {
        Self(steps)
    }

    #[must_use]
    pub fn steps(&self) -> &[ForkStep] {
        &self.0
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Return a new [`ForkPath`] extended by one nested step.
    #[must_use]
    pub fn push_step(&self, step: ForkStep) -> Self {
        let mut next = self.0.clone();
        next.push(step);
        Self(next)
    }

    /// Deterministic, injective canonical byte encoding of this fork path.
    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        if self.0.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(8 + self.0.len() * ForkStep::CANONICAL_BYTE_LEN);
        out.extend_from_slice(&(self.0.len() as u64).to_le_bytes());
        for step in &self.0 {
            out.extend_from_slice(step.fork.digest().as_bytes());
            out.extend_from_slice(step.child.digest().as_bytes());
        }
        out
    }

    /// Exact inverse of [`Self::canonical_bytes`].
    pub fn decode_canonical_bytes(bytes: &[u8]) -> Result<Self, ForkError> {
        if bytes.is_empty() {
            return Ok(Self::empty());
        }
        if bytes.len() < 8 {
            return Err(ForkError::InvalidCanonicalBytes {
                detail: format!("truncated ForkPath header: {} bytes", bytes.len()),
            });
        }
        let count_u64 = u64::from_le_bytes(bytes[0..8].try_into().unwrap_or([0; 8]));
        if count_u64 == 0 {
            return Err(ForkError::InvalidCanonicalBytes {
                detail: "non-empty ForkPath buffer cannot encode step count 0".to_owned(),
            });
        }
        let count = usize::try_from(count_u64).map_err(|_| ForkError::InvalidCanonicalBytes {
            detail: format!("ForkPath step count {count_u64} exceeds usize"),
        })?;
        let expected_len = count
            .checked_mul(ForkStep::CANONICAL_BYTE_LEN)
            .and_then(|n| n.checked_add(8))
            .ok_or_else(|| ForkError::InvalidCanonicalBytes {
                detail: "ForkPath byte length overflow".to_owned(),
            })?;
        if bytes.len() != expected_len {
            return Err(ForkError::InvalidCanonicalBytes {
                detail: format!(
                    "ForkPath expected {expected_len} bytes for {count} steps, got {}",
                    bytes.len()
                ),
            });
        }
        let mut steps = Vec::with_capacity(count);
        let mut offset = 8;
        for _ in 0..count {
            let mut fork_bytes = [0u8; Blake3::LEN];
            fork_bytes.copy_from_slice(&bytes[offset..offset + Blake3::LEN]);
            offset += Blake3::LEN;
            let mut child_bytes = [0u8; Blake3::LEN];
            child_bytes.copy_from_slice(&bytes[offset..offset + Blake3::LEN]);
            offset += Blake3::LEN;
            steps.push(ForkStep {
                fork: ForkId::from_digest(Blake3::from_bytes(fork_bytes)),
                child: ChildKey::from_digest(Blake3::from_bytes(child_bytes)),
            });
        }
        Ok(Self(steps))
    }

    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        let items = expect_array(val, field)?;
        let mut steps = Vec::with_capacity(items.len());
        for (i, item) in items.iter().enumerate() {
            steps.push(ForkStep::from_json(&item.value, &format!("{field}[{i}]"))?);
        }
        Ok(Self(steps))
    }
}

impl Canonical for ForkPath {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.array(|a| {
            for step in &self.0 {
                a.push_term(step)?;
            }
            Ok(())
        })
    }
}

/// Full address of an ordinary or forked world: base [`WorldAddr`] plus [`ForkPath`].
///
/// When `path` is empty, [`Self::canonical_bytes`] returns the exact bytes of `base`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChildAddr {
    pub base: WorldAddr,
    pub path: ForkPath,
}

impl ChildAddr {
    #[must_use]
    pub const fn ordinary(base: WorldAddr) -> Self {
        Self {
            base,
            path: ForkPath::empty(),
        }
    }

    #[must_use]
    pub const fn new(base: WorldAddr, path: ForkPath) -> Self {
        Self { base, path }
    }

    /// Extend this address by one nested fork step.
    #[must_use]
    pub fn child(&self, step: ForkStep) -> Self {
        Self {
            base: self.base,
            path: self.path.push_step(step),
        }
    }

    /// Deterministic, injective canonical byte encoding.
    ///
    /// Identical to `self.base.canonical_bytes()` when `self.path.is_empty()`.
    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut out = self.base.canonical_bytes();
        out.extend_from_slice(&self.path.canonical_bytes());
        out
    }

    /// Exact inverse of [`Self::canonical_bytes`].
    pub fn decode_canonical_bytes(bytes: &[u8]) -> Result<Self, ForkError> {
        if bytes.len() < WorldAddr::CANONICAL_BYTE_LEN {
            return Err(ForkError::InvalidCanonicalBytes {
                detail: format!(
                    "ChildAddr requires at least {} bytes, got {}",
                    WorldAddr::CANONICAL_BYTE_LEN,
                    bytes.len()
                ),
            });
        }
        let base = WorldAddr::decode_canonical_bytes(&bytes[..WorldAddr::CANONICAL_BYTE_LEN])?;
        let path = ForkPath::decode_canonical_bytes(&bytes[WorldAddr::CANONICAL_BYTE_LEN..])?;
        Ok(Self { base, path })
    }

    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        expect_exact_keys(val, field, &["base", "path"])?;
        let base = WorldAddr::from_json(req_field(val, field, "base")?, &format!("{field}.base"))?;
        let path = ForkPath::from_json(req_field(val, field, "path")?, &format!("{field}.path"))?;
        Ok(Self { base, path })
    }
}

impl Canonical for ChildAddr {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.member_term("base", &self.base)?;
            o.member_term("path", &self.path)?;
            Ok(())
        })
    }
}

// ---------------------------------------------------------------------------
// Owned canonical JSON Value for Intervention::value
// ---------------------------------------------------------------------------

/// Canonical JSON number used inside [`Value`]: either an exact `int53` or a finite
/// IEEE-754 binary64 whose shortest decimal representation is not an `int53` integer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum JsonNumber {
    Int(i64),
    FloatBits(u64),
}

impl JsonNumber {
    /// Construct an exact `int53` JSON number (`-(2^53 - 1)..=(2^53 - 1)`).
    pub fn from_int53(n: i64) -> Result<Self, ForkError> {
        if !(INT53_MIN..=INT53_MAX).contains(&n) {
            return Err(ForkError::InvalidNumber {
                detail: format!("integer {n} is outside int53 bounds"),
            });
        }
        Ok(Self::Int(n))
    }

    /// Construct from a finite IEEE-754 binary64, normalizing `-0.0` to `0` and promoting
    /// exact `int53`-formatted values to [`Self::Int`] so canonical JSON round-trips cleanly.
    pub fn from_f64(x: f64) -> Result<Self, ForkError> {
        if !x.is_finite() {
            return Err(ForkError::InvalidNumber {
                detail: "non-finite float is forbidden in canonical JSON".to_owned(),
            });
        }
        let normalized = if x == 0.0 { 0.0 } else { x };
        let canon = to_canonical(&F64Term(normalized))?;
        let s = canon.as_str();
        if !s.contains(['.', 'e', 'E'])
            && let Ok(n) = s.parse::<i64>()
            && (INT53_MIN..=INT53_MAX).contains(&n)
        {
            return Ok(Self::Int(n));
        }
        Ok(Self::FloatBits(normalized.to_bits()))
    }

    /// Return the exact `int53` value if this number is an integer.
    #[must_use]
    pub const fn as_int53(self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(n),
            Self::FloatBits(_) => None,
        }
    }

    /// Return this number as a finite `f64`.
    #[must_use]
    pub fn as_f64(self) -> f64 {
        match self {
            Self::Int(n) => n as f64,
            Self::FloatBits(bits) => f64::from_bits(bits),
        }
    }
}

struct F64Term(f64);

impl Canonical for F64Term {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.f64_shortest(self.0)
    }
}

impl Canonical for JsonNumber {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        match *self {
            Self::Int(n) => w.int53(n),
            Self::FloatBits(bits) => w.f64_shortest(f64::from_bits(bits)),
        }
    }
}

/// Owned, deterministic D0 canonical JSON value carried by an [`Intervention`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Value {
    Null,
    Bool(bool),
    Number(JsonNumber),
    Str(String),
    Array(Vec<Value>),
    Object(BTreeMap<String, Value>),
}

impl Value {
    #[must_use]
    pub const fn null() -> Self {
        Self::Null
    }

    #[must_use]
    pub const fn bool(b: bool) -> Self {
        Self::Bool(b)
    }

    pub fn int(n: i64) -> Result<Self, ForkError> {
        Ok(Self::Number(JsonNumber::from_int53(n)?))
    }

    pub fn float(x: f64) -> Result<Self, ForkError> {
        Ok(Self::Number(JsonNumber::from_f64(x)?))
    }

    #[must_use]
    pub fn str(s: impl Into<String>) -> Self {
        Self::Str(s.into())
    }

    #[must_use]
    pub const fn array(items: Vec<Value>) -> Self {
        Self::Array(items)
    }

    #[must_use]
    pub const fn object(members: BTreeMap<String, Value>) -> Self {
        Self::Object(members)
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        match val {
            Json::Null => Ok(Self::Null),
            Json::Bool(b) => Ok(Self::Bool(*b)),
            Json::Num(lexeme) => {
                if !lexeme.contains(['.', 'e', 'E']) && *lexeme != "-0" {
                    match val.as_int53() {
                        Ok(n) => Ok(Self::Number(JsonNumber::from_int53(n)?)),
                        Err(fault) if fault.kind == FaultKind::Int53Range => {
                            let (_, x) = val.as_f64_lexeme()?;
                            Ok(Self::Number(JsonNumber::from_f64(x)?))
                        }
                        Err(fault) => Err(fault.into()),
                    }
                } else {
                    let (_, x) = val.as_f64_lexeme()?;
                    Ok(Self::Number(JsonNumber::from_f64(x)?))
                }
            }
            Json::Str(s) => Ok(Self::Str(s.clone())),
            Json::Arr(items) => {
                let mut out = Vec::with_capacity(items.len());
                for (i, item) in items.iter().enumerate() {
                    out.push(Self::from_json(&item.value, &format!("{field}[{i}]"))?);
                }
                Ok(Self::Array(out))
            }
            Json::Obj(members) => {
                let mut map = BTreeMap::new();
                for member in members {
                    let child =
                        Self::from_json(&member.value.value, &format!("{field}.{}", member.name))?;
                    map.insert(member.name.clone(), child);
                }
                Ok(Self::Object(map))
            }
        }
    }
}

impl Canonical for Value {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        match self {
            Self::Null => {
                w.null();
                Ok(())
            }
            Self::Bool(b) => {
                w.bool(*b);
                Ok(())
            }
            Self::Number(n) => n.write(w),
            Self::Str(s) => {
                w.str(s);
                Ok(())
            }
            Self::Array(items) => w.array(|a| {
                for item in items {
                    a.push_term(item)?;
                }
                Ok(())
            }),
            Self::Object(members) => w.object(|o| {
                for (k, v) in members {
                    o.member_term(k, v)?;
                }
                Ok(())
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// Intervention, NullReplay, ForkLabel, Sign, Perturbation
// ---------------------------------------------------------------------------

/// `do(factor := value)`. One declared mechanism; the model difference digest is stored
/// with the fork.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Intervention {
    pub factor: FactorPath,
    pub value: Value,
    pub mechanism: MechanismId,
    pub model_diff: Blake3,
}

impl Intervention {
    #[must_use]
    pub const fn new(
        factor: FactorPath,
        value: Value,
        mechanism: MechanismId,
        model_diff: Blake3,
    ) -> Self {
        Self {
            factor,
            value,
            mechanism,
            model_diff,
        }
    }

    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        expect_exact_keys(val, field, &["factor", "mechanism", "model_diff", "value"])?;
        let factor =
            FactorPath::from_json(req_field(val, field, "factor")?, &format!("{field}.factor"))?;
        let value = Value::from_json(req_field(val, field, "value")?, &format!("{field}.value"))?;
        let mechanism = MechanismId::from_json(
            req_field(val, field, "mechanism")?,
            &format!("{field}.mechanism"),
        )?;
        let model_diff_s = expect_str(
            req_field(val, field, "model_diff")?,
            &format!("{field}.model_diff"),
        )?;
        let model_diff = Blake3::from_hex(model_diff_s)?;
        Ok(Self {
            factor,
            value,
            mechanism,
            model_diff,
        })
    }
}

impl Canonical for Intervention {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.member_term("factor", &self.factor)?;
            o.member_term("mechanism", &self.mechanism)?;
            o.str("model_diff", &self.model_diff.to_hex())?;
            o.member_term("value", &self.value)?;
            Ok(())
        })
    }
}

/// Outcome of the null-fork replay soundness check at a fork point.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NullReplay {
    Bitwise,
    Mismatch {
        first_tick: Tick,
        stage: Option<StageId>,
    },
    NotRun,
}

impl NullReplay {
    /// Fixed wire name (`"bitwise"`, `"mismatch"`, `"not-run"`).
    #[must_use]
    pub const fn wire_name(&self) -> &'static str {
        match self {
            Self::Bitwise => "bitwise",
            Self::Mismatch { .. } => "mismatch",
            Self::NotRun => "not-run",
        }
    }

    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        let status = expect_str(req_field(val, field, "status")?, &format!("{field}.status"))?;
        match status {
            "bitwise" => {
                expect_exact_keys(val, field, &["status"])?;
                Ok(Self::Bitwise)
            }
            "not-run" => {
                expect_exact_keys(val, field, &["status"])?;
                Ok(Self::NotRun)
            }
            "mismatch" => {
                expect_exact_keys(val, field, &["first_tick", "stage", "status"])?;
                let first_tick = Tick::new(get_u64str(val, field, "first_tick")?);
                let stage_val = req_field(val, field, "stage")?;
                let stage = if stage_val.is_null() {
                    None
                } else {
                    Some(StageId::from_json(stage_val, &format!("{field}.stage"))?)
                };
                Ok(Self::Mismatch { first_tick, stage })
            }
            other => Err(ForkError::JsonShape {
                field: format!("{field}.status"),
                detail: format!("unknown null-replay status `{other}`"),
            }),
        }
    }
}

impl Canonical for NullReplay {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("status", self.wire_name())?;
            if let Self::Mismatch { first_tick, stage } = self {
                o.u64str("first_tick", first_tick.as_u64())?;
                match stage {
                    Some(st) => o.member_term("stage", st)?,
                    None => o.null("stage")?,
                }
            }
            Ok(())
        })
    }
}

/// Machine-readable labels attached to a classified fork.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ForkLabel {
    ContactMemoryDiscarded,
    ColdFirstSolve { iteration_cap: u32 },
    InterventionFromTick,
    Diagnostic,
    ForcedFork,
}

impl ForkLabel {
    /// Fixed wire name (`"contact-memory-discarded"`, `"cold-first-solve"`,
    /// `"intervention-from-tick"`, `"diagnostic"`, `"forced-fork"`).
    #[must_use]
    pub const fn wire_name(&self) -> &'static str {
        match self {
            Self::ContactMemoryDiscarded => "contact-memory-discarded",
            Self::ColdFirstSolve { .. } => "cold-first-solve",
            Self::InterventionFromTick => "intervention-from-tick",
            Self::Diagnostic => "diagnostic",
            Self::ForcedFork => "forced-fork",
        }
    }

    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        let kind = expect_str(req_field(val, field, "kind")?, &format!("{field}.kind"))?;
        match kind {
            "contact-memory-discarded" => {
                expect_exact_keys(val, field, &["kind"])?;
                Ok(Self::ContactMemoryDiscarded)
            }
            "cold-first-solve" => {
                expect_exact_keys(val, field, &["iteration_cap", "kind"])?;
                let cap_i64 = get_int53(val, field, "iteration_cap")?;
                let iteration_cap = u32::try_from(cap_i64).map_err(|_| ForkError::JsonShape {
                    field: format!("{field}.iteration_cap"),
                    detail: format!("iteration_cap `{cap_i64}` out of u32 range"),
                })?;
                Ok(Self::ColdFirstSolve { iteration_cap })
            }
            "intervention-from-tick" => {
                expect_exact_keys(val, field, &["kind"])?;
                Ok(Self::InterventionFromTick)
            }
            "diagnostic" => {
                expect_exact_keys(val, field, &["kind"])?;
                Ok(Self::Diagnostic)
            }
            "forced-fork" => {
                expect_exact_keys(val, field, &["kind"])?;
                Ok(Self::ForcedFork)
            }
            other => Err(ForkError::JsonShape {
                field: format!("{field}.kind"),
                detail: format!("unknown fork label `{other}`"),
            }),
        }
    }
}

impl Canonical for ForkLabel {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("kind", self.wire_name())?;
            if let Self::ColdFirstSolve { iteration_cap } = *self {
                o.int53("iteration_cap", i64::from(iteration_cap))?;
            }
            Ok(())
        })
    }
}

/// Sign of a single-coordinate state perturbation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sign {
    Plus,
    Minus,
}

impl Sign {
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Plus => "plus",
            Self::Minus => "minus",
        }
    }

    pub fn parse_wire(s: &str) -> Result<Self, ForkError> {
        match s {
            "plus" => Ok(Self::Plus),
            "minus" => Ok(Self::Minus),
            other => Err(ForkError::JsonShape {
                field: "sign".to_owned(),
                detail: format!("unknown sign `{other}`"),
            }),
        }
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        let s = expect_str(val, field)?;
        Self::parse_wire(s).map_err(|_| ForkError::JsonShape {
            field: field.to_owned(),
            detail: format!("unknown sign `{s}`"),
        })
    }
}

impl fmt::Display for Sign {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.wire_name())
    }
}

impl Canonical for Sign {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.str(self.wire_name());
        Ok(())
    }
}

/// Exact rational base scale for placebo perturbations (`1 / 10^12`).
#[must_use]
pub fn placebo_epsilon() -> Ratio {
    Ratio::new(1, 1_000_000_000_000).expect("1/10^12 fits in i128")
}

/// Exact rational base scale for replicate perturbations (`1 / 10^7`).
#[must_use]
pub fn replicate_epsilon() -> Ratio {
    Ratio::new(1, 10_000_000).expect("1/10^7 fits in i128")
}

/// Compute exact rational `u * eps` for a caller-drawn size factor `u` in `[1, 2)` and a
/// strictly positive base scale `eps` (typically [`placebo_epsilon`] or [`replicate_epsilon`]).
pub fn scaled_perturbation_size(u: Ratio, eps: Ratio) -> Result<Ratio, ForkError> {
    if u < Ratio::one() || u >= Ratio::from_int(2) {
        return Err(ForkError::InvalidPerturbationSize {
            detail: format!("size factor u={u} must lie in [1, 2)"),
        });
    }
    if eps <= Ratio::zero() {
        return Err(ForkError::InvalidPerturbationSize {
            detail: format!("base scale eps={eps} must be strictly positive"),
        });
    }
    let num =
        u.numer()
            .checked_mul(eps.numer())
            .ok_or_else(|| ForkError::InvalidPerturbationSize {
                detail: format!("numerator overflow computing {u} * {eps}"),
            })?;
    let den_u128 =
        u.denom()
            .checked_mul(eps.denom())
            .ok_or_else(|| ForkError::InvalidPerturbationSize {
                detail: format!("denominator overflow computing {u} * {eps}"),
            })?;
    let den = i128::try_from(den_u128).map_err(|_| ForkError::InvalidPerturbationSize {
        detail: format!("denominator {den_u128} exceeds i128 range"),
    })?;
    Ok(Ratio::new(num, den)?)
}

/// What a replicate changes beyond its intervention: nothing, one state coordinate, or one
/// randomness stream key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Perturbation {
    None,
    State {
        coord: CoordId,
        /// Exact rational `u * eps` of the coordinate's class scale (`eps` is `10^-12` or
        /// `10^-7`, `u in [1, 2)`).
        relative: Ratio,
        sign: Sign,
    },
    Rekey {
        stream: StreamId,
    },
}

impl Perturbation {
    /// Construct a validated [`Self::State`] perturbation with strictly positive exact
    /// rational `relative` size.
    pub fn state(coord: CoordId, relative: Ratio, sign: Sign) -> Result<Self, ForkError> {
        if relative <= Ratio::zero() {
            return Err(ForkError::InvalidPerturbationSize {
                detail: format!("state perturbation relative size `{relative}` must be > 0"),
            });
        }
        Ok(Self::State {
            coord,
            relative,
            sign,
        })
    }

    /// Construct a [`Self::Rekey`] perturbation naming one randomness stream.
    #[must_use]
    pub const fn rekey(stream: StreamId) -> Self {
        Self::Rekey { stream }
    }

    /// Validate perturbation invariants (`State.relative > 0`).
    pub fn validate(&self) -> Result<(), ForkError> {
        if let Self::State { relative, .. } = self
            && *relative <= Ratio::zero()
        {
            return Err(ForkError::InvalidPerturbationSize {
                detail: format!("state perturbation relative size `{relative}` must be > 0"),
            });
        }
        Ok(())
    }

    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        self.validate()?;
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        let kind = expect_str(req_field(val, field, "kind")?, &format!("{field}.kind"))?;
        match kind {
            "none" => {
                expect_exact_keys(val, field, &["kind"])?;
                Ok(Self::None)
            }
            "state" => {
                expect_exact_keys(val, field, &["coord", "kind", "relative", "sign"])?;
                let coord =
                    CoordId::from_json(req_field(val, field, "coord")?, &format!("{field}.coord"))?;
                let relative = parse_ratio_json(
                    req_field(val, field, "relative")?,
                    &format!("{field}.relative"),
                )?;
                let sign =
                    Sign::from_json(req_field(val, field, "sign")?, &format!("{field}.sign"))?;
                Self::state(coord, relative, sign)
            }
            "rekey" => {
                expect_exact_keys(val, field, &["kind", "stream"])?;
                let stream = StreamId::from_json(
                    req_field(val, field, "stream")?,
                    &format!("{field}.stream"),
                )?;
                Ok(Self::Rekey { stream })
            }
            other => Err(ForkError::JsonShape {
                field: format!("{field}.kind"),
                detail: format!("unknown perturbation kind `{other}`"),
            }),
        }
    }
}

impl Canonical for Perturbation {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| match self {
            Self::None => o.str("kind", "none"),
            Self::State {
                coord,
                relative,
                sign,
            } => {
                o.member_term("coord", coord)?;
                o.str("kind", "state")?;
                write_ratio_member(o, "relative", *relative)?;
                o.member_term("sign", sign)?;
                Ok(())
            }
            Self::Rekey { stream } => {
                o.str("kind", "rekey")?;
                o.member_term("stream", stream)?;
                Ok(())
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Classified, Fork, ForkAt, ForkRequest
// ---------------------------------------------------------------------------

/// Classification result for one requested [`Intervention`].
///
/// `earliest_valid_tick` and `forced_by` are always present (rule 5).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Classified {
    pub change: Intervention,
    pub class: ForkClass,
    pub earliest_valid_tick: Tick,
    pub exogenous_until: Option<Tick>,
    pub forced_by: Vec<FieldPath>,
    pub labels: Vec<ForkLabel>,
}

impl Classified {
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        expect_exact_keys(
            val,
            field,
            &[
                "change",
                "class",
                "earliest_valid_tick",
                "exogenous_until",
                "forced_by",
                "labels",
            ],
        )?;
        let change =
            Intervention::from_json(req_field(val, field, "change")?, &format!("{field}.change"))?;
        let class =
            ForkClass::from_json(req_field(val, field, "class")?, &format!("{field}.class"))?;
        let earliest_valid_tick = Tick::new(get_u64str(val, field, "earliest_valid_tick")?);
        let exo_val = req_field(val, field, "exogenous_until")?;
        let exogenous_until = if exo_val.is_null() {
            None
        } else {
            Some(Tick::new(exo_val.as_u64str()?))
        };
        let forced_items = expect_array(
            req_field(val, field, "forced_by")?,
            &format!("{field}.forced_by"),
        )?;
        let mut forced_by = Vec::with_capacity(forced_items.len());
        for (i, item) in forced_items.iter().enumerate() {
            forced_by.push(FieldPath::from_json(
                &item.value,
                &format!("{field}.forced_by[{i}]"),
            )?);
        }
        let label_items =
            expect_array(req_field(val, field, "labels")?, &format!("{field}.labels"))?;
        let mut labels = Vec::with_capacity(label_items.len());
        for (i, item) in label_items.iter().enumerate() {
            labels.push(ForkLabel::from_json(
                &item.value,
                &format!("{field}.labels[{i}]"),
            )?);
        }
        Ok(Self {
            change,
            class,
            earliest_valid_tick,
            exogenous_until,
            forced_by,
            labels,
        })
    }
}

impl Canonical for Classified {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.member_term("change", &self.change)?;
            o.member_term("class", &self.class)?;
            o.u64str("earliest_valid_tick", self.earliest_valid_tick.as_u64())?;
            match self.exogenous_until {
                Some(t) => o.u64str("exogenous_until", t.as_u64())?,
                None => o.null("exogenous_until")?,
            }
            o.array("forced_by", |a| {
                for path in &self.forced_by {
                    a.push_term(path)?;
                }
                Ok(())
            })?;
            o.array("labels", |a| {
                for label in &self.labels {
                    a.push_term(label)?;
                }
                Ok(())
            })?;
            Ok(())
        })
    }
}

/// A recorded fork: parent episode, fork tick, change set, assigned class, forcing
/// provenance, extended child address, and null-replay check. Never mutates its parent.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fork {
    pub parent: EpisodeId,
    pub tick: Tick,
    pub changes: Vec<Intervention>,
    pub class: ForkClass,
    pub earliest_valid_tick: Tick,
    pub forced_by: Vec<FieldPath>,
    pub addr: ChildAddr,
    pub null_replay: NullReplay,
}

impl Fork {
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        expect_exact_keys(
            val,
            field,
            &[
                "addr",
                "changes",
                "class",
                "earliest_valid_tick",
                "forced_by",
                "null_replay",
                "parent",
                "tick",
            ],
        )?;
        let parent_s = expect_str(req_field(val, field, "parent")?, &format!("{field}.parent"))?;
        let parent = EpisodeId::parse(parent_s)?;
        let tick = Tick::new(get_u64str(val, field, "tick")?);
        let change_items = expect_array(
            req_field(val, field, "changes")?,
            &format!("{field}.changes"),
        )?;
        let mut changes = Vec::with_capacity(change_items.len());
        for (i, item) in change_items.iter().enumerate() {
            changes.push(Intervention::from_json(
                &item.value,
                &format!("{field}.changes[{i}]"),
            )?);
        }
        let class =
            ForkClass::from_json(req_field(val, field, "class")?, &format!("{field}.class"))?;
        let earliest_valid_tick = Tick::new(get_u64str(val, field, "earliest_valid_tick")?);
        let forced_items = expect_array(
            req_field(val, field, "forced_by")?,
            &format!("{field}.forced_by"),
        )?;
        let mut forced_by = Vec::with_capacity(forced_items.len());
        for (i, item) in forced_items.iter().enumerate() {
            forced_by.push(FieldPath::from_json(
                &item.value,
                &format!("{field}.forced_by[{i}]"),
            )?);
        }
        let addr = ChildAddr::from_json(req_field(val, field, "addr")?, &format!("{field}.addr"))?;
        let null_replay = NullReplay::from_json(
            req_field(val, field, "null_replay")?,
            &format!("{field}.null_replay"),
        )?;
        Ok(Self {
            parent,
            tick,
            changes,
            class,
            earliest_valid_tick,
            forced_by,
            addr,
            null_replay,
        })
    }
}

impl Canonical for Fork {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.member_term("addr", &self.addr)?;
            o.array("changes", |a| {
                for change in &self.changes {
                    a.push_term(change)?;
                }
                Ok(())
            })?;
            o.member_term("class", &self.class)?;
            o.u64str("earliest_valid_tick", self.earliest_valid_tick.as_u64())?;
            o.array("forced_by", |a| {
                for path in &self.forced_by {
                    a.push_term(path)?;
                }
                Ok(())
            })?;
            o.member_term("null_replay", &self.null_replay)?;
            o.str("parent", &self.parent.to_string())?;
            o.u64str("tick", self.tick.as_u64())?;
            Ok(())
        })
    }
}

/// Requested location of a fork: an explicit tick or a lead before failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ForkAt {
    Tick(Tick),
    BeforeFailure { lead: u64 },
}

impl ForkAt {
    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        let kind = expect_str(req_field(val, field, "kind")?, &format!("{field}.kind"))?;
        match kind {
            "tick" => {
                expect_exact_keys(val, field, &["kind", "tick"])?;
                Ok(Self::Tick(Tick::new(get_u64str(val, field, "tick")?)))
            }
            "before-failure" => {
                expect_exact_keys(val, field, &["kind", "lead"])?;
                Ok(Self::BeforeFailure {
                    lead: get_u64str(val, field, "lead")?,
                })
            }
            other => Err(ForkError::JsonShape {
                field: format!("{field}.kind"),
                detail: format!("unknown fork location kind `{other}`"),
            }),
        }
    }
}

impl Canonical for ForkAt {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| match *self {
            Self::Tick(tick) => {
                o.str("kind", "tick")?;
                o.u64str("tick", tick.as_u64())?;
                Ok(())
            }
            Self::BeforeFailure { lead } => {
                o.str("kind", "before-failure")?;
                o.u64str("lead", lead)?;
                Ok(())
            }
        })
    }
}

/// Caller request submitted to [`ForkService::classify`] and [`ForkService::open`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ForkRequest {
    pub parent: EpisodeId,
    pub world: WorldAddr,
    pub at: ForkAt,
    pub changes: Vec<Intervention>,
    pub classify_only: bool,
    /// Checkpoint fields the caller asks to keep across the change (empty by default;
    /// requesting an invalidated field fails with `FROB-REF-582` at the service layer).
    pub reuse: Vec<FieldPath>,
}

impl ForkRequest {
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        expect_exact_keys(
            val,
            field,
            &["at", "changes", "classify_only", "parent", "reuse", "world"],
        )?;
        let parent_s = expect_str(req_field(val, field, "parent")?, &format!("{field}.parent"))?;
        let parent = EpisodeId::parse(parent_s)?;
        let world =
            WorldAddr::from_json(req_field(val, field, "world")?, &format!("{field}.world"))?;
        let at = ForkAt::from_json(req_field(val, field, "at")?, &format!("{field}.at"))?;
        let change_items = expect_array(
            req_field(val, field, "changes")?,
            &format!("{field}.changes"),
        )?;
        let mut changes = Vec::with_capacity(change_items.len());
        for (i, item) in change_items.iter().enumerate() {
            changes.push(Intervention::from_json(
                &item.value,
                &format!("{field}.changes[{i}]"),
            )?);
        }
        let classify_only = expect_bool(
            req_field(val, field, "classify_only")?,
            &format!("{field}.classify_only"),
        )?;
        let reuse_items = expect_array(req_field(val, field, "reuse")?, &format!("{field}.reuse"))?;
        let mut reuse = Vec::with_capacity(reuse_items.len());
        for (i, item) in reuse_items.iter().enumerate() {
            reuse.push(FieldPath::from_json(
                &item.value,
                &format!("{field}.reuse[{i}]"),
            )?);
        }
        Ok(Self {
            parent,
            world,
            at,
            changes,
            classify_only,
            reuse,
        })
    }
}

impl Canonical for ForkRequest {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.member_term("at", &self.at)?;
            o.array("changes", |a| {
                for change in &self.changes {
                    a.push_term(change)?;
                }
                Ok(())
            })?;
            o.bool("classify_only", self.classify_only)?;
            o.str("parent", &self.parent.to_string())?;
            o.array("reuse", |a| {
                for path in &self.reuse {
                    a.push_term(path)?;
                }
                Ok(())
            })?;
            o.member_term("world", &self.world)?;
            Ok(())
        })
    }
}

// ---------------------------------------------------------------------------
// SeriesTag, StreamMode, Horizon, ChildSpec
// ---------------------------------------------------------------------------

/// The experimental series a child belongs to (paired with perturbation size).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SeriesTag {
    Null,
    Placebo,
    Replicate,
}

impl SeriesTag {
    /// Fixed wire name (`"null"`, `"placebo"`, `"replicate"`).
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Placebo => "placebo",
            Self::Replicate => "replicate",
        }
    }

    pub fn parse_wire(s: &str) -> Result<Self, ForkError> {
        match s {
            "null" => Ok(Self::Null),
            "placebo" => Ok(Self::Placebo),
            "replicate" => Ok(Self::Replicate),
            other => Err(ForkError::JsonShape {
                field: "series".to_owned(),
                detail: format!("unknown series tag `{other}`"),
            }),
        }
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        let s = expect_str(val, field)?;
        Self::parse_wire(s).map_err(|_| ForkError::JsonShape {
            field: field.to_owned(),
            detail: format!("unknown series tag `{s}`"),
        })
    }
}

impl fmt::Display for SeriesTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.wire_name())
    }
}

impl FromStr for SeriesTag {
    type Err = ForkError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse_wire(s)
    }
}

impl Canonical for SeriesTag {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.str(self.wire_name());
        Ok(())
    }
}

/// Randomness stream mode for a forked child (behaviour owned by `N27a-04`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StreamMode {
    Shared,
    Rekey { stream: StreamId },
    RekeyDisturbances,
}

impl StreamMode {
    /// Fixed wire name (`"shared"`, `"rekey"`, `"rekey-disturbances"`).
    #[must_use]
    pub const fn wire_name(&self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::Rekey { .. } => "rekey",
            Self::RekeyDisturbances => "rekey-disturbances",
        }
    }

    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        let mode = expect_str(req_field(val, field, "mode")?, &format!("{field}.mode"))?;
        match mode {
            "shared" => {
                expect_exact_keys(val, field, &["mode"])?;
                Ok(Self::Shared)
            }
            "rekey-disturbances" => {
                expect_exact_keys(val, field, &["mode"])?;
                Ok(Self::RekeyDisturbances)
            }
            "rekey" => {
                expect_exact_keys(val, field, &["mode", "stream"])?;
                let stream = StreamId::from_json(
                    req_field(val, field, "stream")?,
                    &format!("{field}.stream"),
                )?;
                Ok(Self::Rekey { stream })
            }
            other => Err(ForkError::JsonShape {
                field: format!("{field}.mode"),
                detail: format!("unknown stream mode `{other}`"),
            }),
        }
    }
}

impl Canonical for StreamMode {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("mode", self.wire_name())?;
            if let Self::Rekey { stream } = self {
                o.member_term("stream", stream)?;
            }
            Ok(())
        })
    }
}

/// How far a forked child runs from its fork point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Horizon {
    UntilTick(Tick),
    Steps(u64),
    EndOfEpisode,
}

impl Horizon {
    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        let kind = expect_str(req_field(val, field, "kind")?, &format!("{field}.kind"))?;
        match kind {
            "until-tick" => {
                expect_exact_keys(val, field, &["kind", "tick"])?;
                Ok(Self::UntilTick(Tick::new(get_u64str(val, field, "tick")?)))
            }
            "steps" => {
                expect_exact_keys(val, field, &["kind", "steps"])?;
                Ok(Self::Steps(get_u64str(val, field, "steps")?))
            }
            "end-of-episode" => {
                expect_exact_keys(val, field, &["kind"])?;
                Ok(Self::EndOfEpisode)
            }
            other => Err(ForkError::JsonShape {
                field: format!("{field}.kind"),
                detail: format!("unknown horizon kind `{other}`"),
            }),
        }
    }
}

impl Canonical for Horizon {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| match *self {
            Self::UntilTick(tick) => {
                o.str("kind", "until-tick")?;
                o.u64str("tick", tick.as_u64())?;
                Ok(())
            }
            Self::Steps(steps) => {
                o.str("kind", "steps")?;
                o.u64str("steps", steps)?;
                Ok(())
            }
            Self::EndOfEpisode => o.str("kind", "end-of-episode"),
        })
    }
}

/// Everything that makes one child: the five fields [`ChildKey`] hashes (`changes`,
/// `perturbation`, `series`, `index`, `streams`) plus how far it runs (`horizon`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChildSpec {
    pub changes: Vec<Intervention>,
    pub perturbation: Perturbation,
    pub series: SeriesTag,
    pub index: u32,
    pub streams: StreamMode,
    pub horizon: Horizon,
}

impl ChildSpec {
    /// Construct and validate a [`ChildSpec`].
    pub fn new(
        changes: Vec<Intervention>,
        perturbation: Perturbation,
        series: SeriesTag,
        index: u32,
        streams: StreamMode,
        horizon: Horizon,
    ) -> Result<Self, ForkError> {
        let spec = Self {
            changes,
            perturbation,
            series,
            index,
            streams,
            horizon,
        };
        spec.validate()?;
        Ok(spec)
    }

    /// Enforce rule 9 invariants:
    /// - `Perturbation::State.relative > 0`.
    /// - `Perturbation::Rekey { stream }` and `StreamMode::Rekey { stream }` are one fact:
    ///   a specification carries both naming the exact same stream, or neither.
    /// - `StreamMode::RekeyDisturbances` may accompany `Perturbation::None` or `State`.
    pub fn validate(&self) -> Result<(), ForkError> {
        self.perturbation.validate()?;
        match (&self.perturbation, &self.streams) {
            (Perturbation::Rekey { stream: p }, StreamMode::Rekey { stream: s }) => {
                if p != s {
                    return Err(ForkError::RekeyStreamMismatch {
                        detail: format!(
                            "Perturbation::Rekey names stream `{p}` but StreamMode::Rekey names `{s}`"
                        ),
                    });
                }
            }
            (Perturbation::Rekey { stream: p }, other) => {
                return Err(ForkError::RekeyStreamMismatch {
                    detail: format!(
                        "Perturbation::Rekey({p}) requires StreamMode::Rekey({p}), got `{}`",
                        other.wire_name()
                    ),
                });
            }
            (_, StreamMode::Rekey { stream: s }) => {
                return Err(ForkError::RekeyStreamMismatch {
                    detail: format!("StreamMode::Rekey({s}) requires Perturbation::Rekey({s})"),
                });
            }
            (
                Perturbation::None | Perturbation::State { .. },
                StreamMode::Shared | StreamMode::RekeyDisturbances,
            ) => {}
        }
        Ok(())
    }

    /// Derive the deterministic [`ChildKey`] from the five specification fields of this child.
    pub fn child_key(&self) -> Result<ChildKey, ForkError> {
        ChildKey::derive(self)
    }

    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        self.validate()?;
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        expect_exact_keys(
            val,
            field,
            &[
                "changes",
                "horizon",
                "index",
                "perturbation",
                "series",
                "streams",
            ],
        )?;
        let change_items = expect_array(
            req_field(val, field, "changes")?,
            &format!("{field}.changes"),
        )?;
        let mut changes = Vec::with_capacity(change_items.len());
        for (i, item) in change_items.iter().enumerate() {
            changes.push(Intervention::from_json(
                &item.value,
                &format!("{field}.changes[{i}]"),
            )?);
        }
        let perturbation = Perturbation::from_json(
            req_field(val, field, "perturbation")?,
            &format!("{field}.perturbation"),
        )?;
        let series =
            SeriesTag::from_json(req_field(val, field, "series")?, &format!("{field}.series"))?;
        let index_i64 = get_int53(val, field, "index")?;
        let index = u32::try_from(index_i64).map_err(|_| ForkError::JsonShape {
            field: format!("{field}.index"),
            detail: format!("replicate index `{index_i64}` out of u32 range"),
        })?;
        let streams = StreamMode::from_json(
            req_field(val, field, "streams")?,
            &format!("{field}.streams"),
        )?;
        let horizon = Horizon::from_json(
            req_field(val, field, "horizon")?,
            &format!("{field}.horizon"),
        )?;
        Self::new(changes, perturbation, series, index, streams, horizon)
    }
}

impl Canonical for ChildSpec {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("changes", |a| {
                for change in &self.changes {
                    a.push_term(change)?;
                }
                Ok(())
            })?;
            o.member_term("horizon", &self.horizon)?;
            o.int53("index", i64::from(self.index))?;
            o.member_term("perturbation", &self.perturbation)?;
            o.member_term("series", &self.series)?;
            o.member_term("streams", &self.streams)?;
            Ok(())
        })
    }
}

// ---------------------------------------------------------------------------
// Service handles & outcome records (rule 6: plain layer-0 records, no physics)
// ---------------------------------------------------------------------------

/// Opened fork point handle returned by [`ForkService::open`] after null-replay check.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ForkPoint {
    pub fork: ForkId,
    pub parent: EpisodeId,
    pub parent_world: WorldAddr,
    pub tick: Tick,
    pub class: ForkClass,
    pub earliest_valid_tick: Tick,
    pub forced_by: Vec<FieldPath>,
    pub labels: Vec<ForkLabel>,
    pub null_replay: NullReplay,
    pub snapshot_digest: Blake3,
}

impl ForkPoint {
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        expect_exact_keys(
            val,
            field,
            &[
                "class",
                "earliest_valid_tick",
                "forced_by",
                "fork",
                "labels",
                "null_replay",
                "parent",
                "parent_world",
                "snapshot_digest",
                "tick",
            ],
        )?;
        let fork = ForkId::from_json(req_field(val, field, "fork")?, &format!("{field}.fork"))?;
        let parent_s = expect_str(req_field(val, field, "parent")?, &format!("{field}.parent"))?;
        let parent = EpisodeId::parse(parent_s)?;
        let parent_world = WorldAddr::from_json(
            req_field(val, field, "parent_world")?,
            &format!("{field}.parent_world"),
        )?;
        let tick = Tick::new(get_u64str(val, field, "tick")?);
        let class =
            ForkClass::from_json(req_field(val, field, "class")?, &format!("{field}.class"))?;
        let earliest_valid_tick = Tick::new(get_u64str(val, field, "earliest_valid_tick")?);
        let forced_items = expect_array(
            req_field(val, field, "forced_by")?,
            &format!("{field}.forced_by"),
        )?;
        let mut forced_by = Vec::with_capacity(forced_items.len());
        for (i, item) in forced_items.iter().enumerate() {
            forced_by.push(FieldPath::from_json(
                &item.value,
                &format!("{field}.forced_by[{i}]"),
            )?);
        }
        let label_items =
            expect_array(req_field(val, field, "labels")?, &format!("{field}.labels"))?;
        let mut labels = Vec::with_capacity(label_items.len());
        for (i, item) in label_items.iter().enumerate() {
            labels.push(ForkLabel::from_json(
                &item.value,
                &format!("{field}.labels[{i}]"),
            )?);
        }
        let null_replay = NullReplay::from_json(
            req_field(val, field, "null_replay")?,
            &format!("{field}.null_replay"),
        )?;
        let digest_s = expect_str(
            req_field(val, field, "snapshot_digest")?,
            &format!("{field}.snapshot_digest"),
        )?;
        let snapshot_digest = Blake3::from_hex(digest_s)?;
        Ok(Self {
            fork,
            parent,
            parent_world,
            tick,
            class,
            earliest_valid_tick,
            forced_by,
            labels,
            null_replay,
            snapshot_digest,
        })
    }
}

impl Canonical for ForkPoint {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.member_term("class", &self.class)?;
            o.u64str("earliest_valid_tick", self.earliest_valid_tick.as_u64())?;
            o.array("forced_by", |a| {
                for path in &self.forced_by {
                    a.push_term(path)?;
                }
                Ok(())
            })?;
            o.member_term("fork", &self.fork)?;
            o.array("labels", |a| {
                for label in &self.labels {
                    a.push_term(label)?;
                }
                Ok(())
            })?;
            o.member_term("null_replay", &self.null_replay)?;
            o.str("parent", &self.parent.to_string())?;
            o.member_term("parent_world", &self.parent_world)?;
            o.str("snapshot_digest", &self.snapshot_digest.to_hex())?;
            o.u64str("tick", self.tick.as_u64())?;
            Ok(())
        })
    }
}

/// Handle to a batch of spawned children returned by [`ForkService::spawn`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChildBatch {
    pub fork: ForkId,
    pub children: Vec<ChildAddr>,
}

impl ChildBatch {
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        expect_exact_keys(val, field, &["children", "fork"])?;
        let fork = ForkId::from_json(req_field(val, field, "fork")?, &format!("{field}.fork"))?;
        let items = expect_array(
            req_field(val, field, "children")?,
            &format!("{field}.children"),
        )?;
        let mut children = Vec::with_capacity(items.len());
        for (i, item) in items.iter().enumerate() {
            children.push(ChildAddr::from_json(
                &item.value,
                &format!("{field}.children[{i}]"),
            )?);
        }
        Ok(Self { fork, children })
    }
}

impl Canonical for ChildBatch {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("children", |a| {
                for addr in &self.children {
                    a.push_term(addr)?;
                }
                Ok(())
            })?;
            o.member_term("fork", &self.fork)?;
            Ok(())
        })
    }
}

/// Verdict of one completed child episode read by `frob-autopsy` and `frob-nemesis`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChildVerdict {
    Pass,
    Fail,
    Refused,
    Cancelled,
}

impl ChildVerdict {
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Refused => "refused",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse_wire(s: &str) -> Result<Self, ForkError> {
        match s {
            "pass" => Ok(Self::Pass),
            "fail" => Ok(Self::Fail),
            "refused" => Ok(Self::Refused),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(ForkError::JsonShape {
                field: "verdict".to_owned(),
                detail: format!("unknown child verdict `{other}`"),
            }),
        }
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        let s = expect_str(val, field)?;
        Self::parse_wire(s).map_err(|_| ForkError::JsonShape {
            field: field.to_owned(),
            detail: format!("unknown child verdict `{s}`"),
        })
    }
}

impl fmt::Display for ChildVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.wire_name())
    }
}

impl Canonical for ChildVerdict {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.str(self.wire_name());
        Ok(())
    }
}

/// Plain outcome record returned by [`ForkService::outcomes`] for `frob-autopsy` and
/// `frob-nemesis`: verdict, failure class, binding atom, failure tick, and chained state digest.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChildOutcome {
    pub addr: ChildAddr,
    pub key: ChildKey,
    pub verdict: ChildVerdict,
    pub failure_class: Option<String>,
    pub binding_atom: Option<String>,
    pub failure_tick: Option<Tick>,
    pub state_digest: Blake3,
}

impl ChildOutcome {
    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, ForkError> {
        Ok(to_canonical(self)?)
    }

    pub fn from_canonical_json(bytes: &[u8]) -> Result<Self, ForkError> {
        let admitted = admit(bytes, &Limits::default())?;
        Self::from_json(admitted.value(), "$")
    }

    pub(crate) fn from_json(val: &Json<'_>, field: &str) -> Result<Self, ForkError> {
        expect_exact_keys(
            val,
            field,
            &[
                "addr",
                "binding_atom",
                "failure_class",
                "failure_tick",
                "key",
                "state_digest",
                "verdict",
            ],
        )?;
        let addr = ChildAddr::from_json(req_field(val, field, "addr")?, &format!("{field}.addr"))?;
        let key = ChildKey::from_json(req_field(val, field, "key")?, &format!("{field}.key"))?;
        let verdict = ChildVerdict::from_json(
            req_field(val, field, "verdict")?,
            &format!("{field}.verdict"),
        )?;
        let failure_class = opt_str(
            req_field(val, field, "failure_class")?,
            &format!("{field}.failure_class"),
        )?;
        let binding_atom = opt_str(
            req_field(val, field, "binding_atom")?,
            &format!("{field}.binding_atom"),
        )?;
        let tick_val = req_field(val, field, "failure_tick")?;
        let failure_tick = if tick_val.is_null() {
            None
        } else {
            Some(Tick::new(tick_val.as_u64str()?))
        };
        let digest_s = expect_str(
            req_field(val, field, "state_digest")?,
            &format!("{field}.state_digest"),
        )?;
        let state_digest = Blake3::from_hex(digest_s)?;
        Ok(Self {
            addr,
            key,
            verdict,
            failure_class,
            binding_atom,
            failure_tick,
            state_digest,
        })
    }
}

impl Canonical for ChildOutcome {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.member_term("addr", &self.addr)?;
            match &self.binding_atom {
                Some(atom) => o.str("binding_atom", atom)?,
                None => o.null("binding_atom")?,
            }
            match &self.failure_class {
                Some(cls) => o.str("failure_class", cls)?,
                None => o.null("failure_class")?,
            }
            match self.failure_tick {
                Some(t) => o.u64str("failure_tick", t.as_u64())?,
                None => o.null("failure_tick")?,
            }
            o.member_term("key", &self.key)?;
            o.str("state_digest", &self.state_digest.to_hex())?;
            o.member_term("verdict", &self.verdict)?;
            Ok(())
        })
    }
}

// ---------------------------------------------------------------------------
// L-10 dependency inversion trait: ForkService
// ---------------------------------------------------------------------------

// frob:inversion fork-service
pub trait ForkService: Send + Sync {
    /// Classify every change in `req` without touching simulator or store state.
    #[allow(clippy::result_large_err)]
    fn classify(&self, req: &ForkRequest) -> Result<Vec<Classified>, Refusal>;

    /// Open a fork point and execute its null-replay check under `cx`.
    #[allow(clippy::result_large_err)]
    fn open(&self, req: &ForkRequest, cx: &dyn JobContext) -> Result<ForkPoint, Refusal>;

    /// Spawn child worlds from an opened [`ForkPoint`] under `cx`.
    #[allow(clippy::result_large_err)]
    fn spawn(
        &self,
        point: &ForkPoint,
        children: &[ChildSpec],
        cx: &dyn JobContext,
    ) -> Result<ChildBatch, Refusal>;

    /// Collect outcome records for a spawned [`ChildBatch`] under `cx`.
    #[allow(clippy::result_large_err)]
    fn outcomes(
        &self,
        batch: &ChildBatch,
        cx: &dyn JobContext,
    ) -> Result<Vec<ChildOutcome>, Refusal>;
}

// ---------------------------------------------------------------------------
// Internal JSON & Ratio helpers
// ---------------------------------------------------------------------------

fn write_ratio_member(o: &mut Object<'_>, name: &str, r: Ratio) -> Result<(), CanonError> {
    let p = CanonInt::from_i128(r.numer());
    let q = CanonInt::from_u128(r.denom());
    o.rational_slash(name, &p, &q)
}

fn parse_ratio_json(val: &Json<'_>, field: &str) -> Result<Ratio, ForkError> {
    let s = expect_str(val, field)?;
    let (p_str, q_str) = match s.split_once('/') {
        Some((p, q)) => (p, q),
        None => (s, "1"),
    };
    let p_canon = CanonInt::parse_decimal(p_str)?;
    let q_canon = CanonInt::parse_decimal(q_str)?;
    let _ = p_canon;
    if !q_canon.is_positive() {
        return Err(ForkError::JsonShape {
            field: field.to_owned(),
            detail: format!("rational `{s}` has non-positive denominator"),
        });
    }
    let num: i128 = p_str.parse().map_err(|_| ForkError::JsonShape {
        field: field.to_owned(),
        detail: format!("rational numerator `{p_str}` out of i128 range"),
    })?;
    let den: i128 = q_str.parse().map_err(|_| ForkError::JsonShape {
        field: field.to_owned(),
        detail: format!("rational denominator `{q_str}` out of i128 range"),
    })?;
    let reduced = Ratio::new(num, den)?;
    if reduced.numer() != num || reduced.denom() != den as u128 {
        return Err(ForkError::JsonShape {
            field: field.to_owned(),
            detail: format!("rational `{s}` is not in canonical reduced form `{reduced}`"),
        });
    }
    if reduced.to_string() != s {
        return Err(ForkError::JsonShape {
            field: field.to_owned(),
            detail: format!("rational `{s}` does not match canonical spelling `{reduced}`"),
        });
    }
    Ok(reduced)
}

fn expect_exact_keys(val: &Json<'_>, field: &str, expected: &[&str]) -> Result<(), ForkError> {
    let Some(members) = val.as_object() else {
        return Err(ForkError::JsonShape {
            field: field.to_owned(),
            detail: "expected JSON object".to_owned(),
        });
    };
    for member in members {
        if !expected.contains(&member.name.as_str()) {
            return Err(ForkError::JsonShape {
                field: format!("{field}.{}", member.name),
                detail: format!("unexpected object member `{}`", member.name),
            });
        }
    }
    for key in expected {
        if val.get(key).is_none() {
            return Err(ForkError::JsonShape {
                field: format!("{field}.{key}"),
                detail: format!("missing required object member `{key}`"),
            });
        }
    }
    Ok(())
}

fn req_field<'a>(val: &'a Json<'a>, field: &str, key: &str) -> Result<&'a Json<'a>, ForkError> {
    val.get(key)
        .map(|s| &s.value)
        .ok_or_else(|| ForkError::JsonShape {
            field: format!("{field}.{key}"),
            detail: format!("missing required object member `{key}`"),
        })
}

fn expect_str<'a>(val: &'a Json<'a>, field: &str) -> Result<&'a str, ForkError> {
    val.as_str().ok_or_else(|| ForkError::JsonShape {
        field: field.to_owned(),
        detail: "expected JSON string".to_owned(),
    })
}

fn opt_str(val: &Json<'_>, field: &str) -> Result<Option<String>, ForkError> {
    if val.is_null() {
        Ok(None)
    } else {
        Ok(Some(expect_str(val, field)?.to_owned()))
    }
}

fn expect_bool(val: &Json<'_>, field: &str) -> Result<bool, ForkError> {
    val.as_bool().ok_or_else(|| ForkError::JsonShape {
        field: field.to_owned(),
        detail: "expected JSON boolean".to_owned(),
    })
}

fn expect_array<'a>(val: &'a Json<'a>, field: &str) -> Result<&'a [Spanned<'a>], ForkError> {
    val.as_array().ok_or_else(|| ForkError::JsonShape {
        field: field.to_owned(),
        detail: "expected JSON array".to_owned(),
    })
}

fn get_u64str(val: &Json<'_>, field: &str, key: &str) -> Result<u64, ForkError> {
    let member = req_field(val, field, key)?;
    Ok(member.as_u64str()?)
}

fn get_int53(val: &Json<'_>, field: &str, key: &str) -> Result<i64, ForkError> {
    let member = req_field(val, field, key)?;
    Ok(member.as_int53()?)
}

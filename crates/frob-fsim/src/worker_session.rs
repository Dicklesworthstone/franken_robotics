#![forbid(unsafe_code)]

//! Session-typed IPC state machine for the out-of-process pinned FrankenSim referee worker
//! (`RCB-11`, `BD-038`, `INT-FSIM-18`, Lever M13 §5.2/§5.12).
//!
//! Encodes the linear protocol `Session<Init> -> Session<Stepping> -> Session<Draining> -> Session<Closed>`
//! using zero-cost phantom typestates so out-of-order steps, double-acks, and post-cancel writes
//! fail at compile time:
//!
//! ```compile_fail,E0599
//! use frob_fsim::worker_session::{Closed, Draining, Init, Session, StepPayload};
//! let s = Session::new("job-1", 42);
//! let s = s.handshake_ack("08e9195c").unwrap();
//! let s = s.begin_drain();
//! // Post-cancel/post-drain step MUST fail to compile!
//! let _ = s.record_step(StepPayload { step: 1, q: 1.0, p: 0.0, state_digest: [0u8; 32] });
//! ```
//!
//! ```compile_fail,E0599
//! use frob_fsim::worker_session::{Session, StepPayload};
//! let s = Session::new("job-2", 7);
//! // Stepping before handshake_ack MUST fail to compile!
//! let _ = s.record_step(StepPayload { step: 1, q: 1.0, p: 0.0, state_digest: [0u8; 32] });
//! ```
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr (rule L-7).

use std::fmt;
use std::marker::PhantomData;

/// Protocol magic framing tag for length-prefixed worker frames (`frob.worker.ipc/1`).
pub const WORKER_IPC_MAGIC: [u8; 4] = *b"FIPC";

/// Maximum permitted frame payload length (1 MiB) preventing unbounded allocations on corrupt frames.
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

/// Typestate marker: session created, awaiting pinned worker handshake acknowledgment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Init;

/// Typestate marker: handshake verified, accepting monotonic simulation steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stepping;

/// Typestate marker: drain/cancel requested, no further steps permitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Draining;

/// Typestate marker: terminal closed session carrying final verified digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Closed;

/// Canonical simulation state payload exchanged per referee step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StepPayload {
    pub step: u64,
    pub q: f64,
    pub p: f64,
    pub state_digest: [u8; 32],
}

/// Deterministic session or framing error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    EmptyPinRevision,
    NonMonotonicStep {
        expected: u64,
        observed: u64,
    },
    NonFiniteState {
        step: u64,
    },
    DigestMismatch {
        step: u64,
    },
    TruncatedFrame {
        expected_len: usize,
        observed_len: usize,
    },
    InvalidMagic,
    OversizedFrame {
        len: usize,
    },
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPinRevision => f.write_str("worker handshake returned empty pin revision"),
            Self::NonMonotonicStep { expected, observed } => {
                write!(
                    f,
                    "non-monotonic worker step: expected {expected}, got {observed}"
                )
            }
            Self::NonFiniteState { step } => {
                write!(f, "non-finite worker state at step {step}")
            }
            Self::DigestMismatch { step } => {
                write!(f, "BLAKE3 worker state digest mismatch at step {step}")
            }
            Self::TruncatedFrame {
                expected_len,
                observed_len,
            } => write!(
                f,
                "truncated IPC frame: expected {expected_len} bytes, observed {observed_len}"
            ),
            Self::InvalidMagic => f.write_str("invalid worker IPC frame magic header"),
            Self::OversizedFrame { len } => {
                write!(
                    f,
                    "worker IPC frame length {len} exceeds limit {MAX_FRAME_BYTES}"
                )
            }
        }
    }
}

impl std::error::Error for SessionError {}

/// Compute canonical 32-byte BLAKE3 digest for a single referee step `(step, q, p)`.
#[must_use]
pub fn compute_step_digest(step: u64, q: f64, p: f64) -> [u8; 32] {
    let mut buf = [0u8; 24];
    buf[0..8].copy_from_slice(&step.to_le_bytes());
    buf[8..16].copy_from_slice(&q.to_bits().to_le_bytes());
    buf[16..24].copy_from_slice(&p.to_bits().to_le_bytes());
    *fs_blake3::hash_bytes(&buf).as_bytes()
}

/// Encode a `StepPayload` into a canonical length-prefixed binary IPC frame (`4 + 4 + 56 = 64` bytes).
#[must_use]
pub fn encode_step_frame(payload: &StepPayload) -> Vec<u8> {
    let body_len: u32 = 8 + 8 + 8 + 32;
    let mut out = Vec::with_capacity(8 + body_len as usize);
    out.extend_from_slice(&WORKER_IPC_MAGIC);
    out.extend_from_slice(&body_len.to_le_bytes());
    out.extend_from_slice(&payload.step.to_le_bytes());
    out.extend_from_slice(&payload.q.to_bits().to_le_bytes());
    out.extend_from_slice(&payload.p.to_bits().to_le_bytes());
    out.extend_from_slice(&payload.state_digest);
    out
}

/// Decode and integrity-check a length-prefixed `StepPayload` IPC frame.
pub fn decode_step_frame(bytes: &[u8]) -> Result<StepPayload, SessionError> {
    if bytes.len() < 8 {
        return Err(SessionError::TruncatedFrame {
            expected_len: 8,
            observed_len: bytes.len(),
        });
    }
    if bytes[0..4] != WORKER_IPC_MAGIC {
        return Err(SessionError::InvalidMagic);
    }
    let body_len = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    if body_len > MAX_FRAME_BYTES {
        return Err(SessionError::OversizedFrame { len: body_len });
    }
    let total = 8 + body_len;
    if body_len != 56 || bytes.len() != total {
        return Err(SessionError::TruncatedFrame {
            expected_len: 64,
            observed_len: bytes.len(),
        });
    }
    let step = u64::from_le_bytes([
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
    ]);
    let q = f64::from_bits(u64::from_le_bytes([
        bytes[16], bytes[17], bytes[18], bytes[19], bytes[20], bytes[21], bytes[22], bytes[23],
    ]));
    let p = f64::from_bits(u64::from_le_bytes([
        bytes[24], bytes[25], bytes[26], bytes[27], bytes[28], bytes[29], bytes[30], bytes[31],
    ]));
    let mut state_digest = [0u8; 32];
    state_digest.copy_from_slice(&bytes[32..64]);
    if !q.is_finite() || !p.is_finite() {
        return Err(SessionError::NonFiniteState { step });
    }
    let expected_digest = compute_step_digest(step, q, p);
    if state_digest != expected_digest {
        return Err(SessionError::DigestMismatch { step });
    }
    Ok(StepPayload {
        step,
        q,
        p,
        state_digest,
    })
}

/// Linear/affine typestate worker session enforcing `Init -> Stepping -> Draining -> Closed`.
#[derive(Debug, Clone, PartialEq)]
pub struct Session<State> {
    job_id: String,
    seed: u64,
    pin_rev: Option<String>,
    steps_completed: u64,
    last_payload: Option<StepPayload>,
    _state: PhantomData<State>,
}

impl Session<Init> {
    /// Start a fresh worker session in `Init` state.
    #[must_use]
    pub fn new(job_id: impl Into<String>, seed: u64) -> Self {
        Self {
            job_id: job_id.into(),
            seed,
            pin_rev: None,
            steps_completed: 0,
            last_payload: None,
            _state: PhantomData,
        }
    }

    /// Consume `Session<Init>` and transition to `Session<Stepping>` once handshake pin is confirmed.
    pub fn handshake_ack(
        self,
        pin_rev: impl Into<String>,
    ) -> Result<Session<Stepping>, SessionError> {
        let rev = pin_rev.into();
        if rev.trim().is_empty() {
            return Err(SessionError::EmptyPinRevision);
        }
        Ok(Session {
            job_id: self.job_id,
            seed: self.seed,
            pin_rev: Some(rev),
            steps_completed: 0,
            last_payload: None,
            _state: PhantomData,
        })
    }
}

impl Session<Stepping> {
    /// Record one verified monotonic step payload while in `Stepping` state.
    pub fn record_step(&mut self, payload: StepPayload) -> Result<(), SessionError> {
        let expected = self.steps_completed + 1;
        if payload.step != expected {
            return Err(SessionError::NonMonotonicStep {
                expected,
                observed: payload.step,
            });
        }
        if !payload.q.is_finite() || !payload.p.is_finite() {
            return Err(SessionError::NonFiniteState { step: payload.step });
        }
        let expected_digest = compute_step_digest(payload.step, payload.q, payload.p);
        if payload.state_digest != expected_digest {
            return Err(SessionError::DigestMismatch { step: payload.step });
        }
        self.steps_completed = payload.step;
        self.last_payload = Some(payload);
        Ok(())
    }

    /// Consume `Session<Stepping>` and transition into `Session<Draining>` (forbids further steps).
    #[must_use]
    pub fn begin_drain(self) -> Session<Draining> {
        Session {
            job_id: self.job_id,
            seed: self.seed,
            pin_rev: self.pin_rev,
            steps_completed: self.steps_completed,
            last_payload: self.last_payload,
            _state: PhantomData,
        }
    }
}

impl Session<Draining> {
    /// Consume `Session<Draining>` and finalize the session into `Session<Closed>`.
    #[must_use]
    pub fn finish_close(self) -> Session<Closed> {
        Session {
            job_id: self.job_id,
            seed: self.seed,
            pin_rev: self.pin_rev,
            steps_completed: self.steps_completed,
            last_payload: self.last_payload,
            _state: PhantomData,
        }
    }
}

impl<S> Session<S> {
    #[must_use]
    pub fn job_id(&self) -> &str {
        &self.job_id
    }

    #[must_use]
    pub const fn seed(&self) -> u64 {
        self.seed
    }

    #[must_use]
    pub fn pin_rev(&self) -> Option<&str> {
        self.pin_rev.as_deref()
    }

    #[must_use]
    pub const fn steps_completed(&self) -> u64 {
        self.steps_completed
    }

    #[must_use]
    pub const fn last_payload(&self) -> Option<StepPayload> {
        self.last_payload
    }
}

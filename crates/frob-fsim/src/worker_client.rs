#![forbid(unsafe_code)]

//! Framed worker client, deterministic referee parity stepper, and seeded virtual-clock
//! fault-injection transport for `KILL-FSIM` / `BD-038` (`RCB-11`, `RCB-T01`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr (rule L-7).

use std::fmt;

use crate::FRANKENSIM_PIN_REV;
use crate::worker_session::{
    Closed, Session, SessionError, StepPayload, compute_step_digest, decode_step_frame,
    encode_step_frame,
};

/// Single-step Stormer–Verlet harmonic oscillator reference (`F(q) = -q`) matching `smoke_fs_time`
/// with exact IEEE-754 operations (`q_{n+1}`, `p_{n+1}`) for bit-exact worker parity verification.
#[must_use]
pub fn referee_verlet_step(q: f64, p: f64, dt: f64) -> (f64, f64) {
    let f0 = -q;
    let p_half = p + 0.5 * dt * f0;
    let q_next = q + dt * p_half;
    let f1 = -q_next;
    let p_next = p_half + 0.5 * dt * f1;
    (q_next, p_next)
}

/// Fault classes injected during Deterministic Simulation Testing (`dst_worker.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerFault {
    SigKill { step: u64 },
    TruncatedFrame { step: u64, cut_bytes: usize },
    EAgain { step: u64 },
    ClockSkewMs { delta_ms: i64 },
}

/// Errors surfaced by `WorkerClient` on transport/session faults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerError {
    Session(SessionError),
    WorkerKilled { step: u64 },
    TransientEAgain { step: u64 },
    RetryBudgetExhausted { step: u64, attempts: usize },
}

impl fmt::Display for WorkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Session(e) => write!(f, "worker session error: {e}"),
            Self::WorkerKilled { step } => write!(f, "worker killed by SIGKILL at step {step}"),
            Self::TransientEAgain { step } => write!(f, "transient EAGAIN at step {step}"),
            Self::RetryBudgetExhausted { step, attempts } => {
                write!(
                    f,
                    "worker retry budget exhausted at step {step} after {attempts} attempts"
                )
            }
        }
    }
}

impl std::error::Error for WorkerError {}

impl From<SessionError> for WorkerError {
    fn from(err: SessionError) -> Self {
        Self::Session(err)
    }
}

/// Transport abstraction allowing deterministic virtual-clock / fault-injection DST alongside
/// real framed-IPC worker connections.
pub trait WorkerTransport {
    /// Perform pinned worker handshake and return the worker's `FD-FSIM` revision string.
    fn handshake(&mut self) -> Result<String, WorkerError>;

    /// Execute one simulation step `(q, p, dt)` and return a raw length-prefixed IPC frame.
    fn send_step_frame(
        &mut self,
        step: u64,
        q: f64,
        p: f64,
        dt: f64,
    ) -> Result<Vec<u8>, WorkerError>;

    /// Respawn a killed worker cleanly at the last verified checkpoint (zero orphan processes).
    fn respawn_from_checkpoint(&mut self, step: u64, q: f64, p: f64) -> Result<(), WorkerError>;

    /// Count of clean respawns performed on this transport.
    fn respawn_count(&self) -> usize;
}

/// Framed in-process referee transport emitting canonical `FIPC` frames for exact parity testing.
#[derive(Debug, Clone)]
pub struct FramedRefereeTransport {
    pin_rev: String,
    respawns: usize,
    killed: bool,
    injected_faults: Vec<WorkerFault>,
    eagain_served: Vec<u64>,
    virtual_clock_ms: i64,
}

impl FramedRefereeTransport {
    /// Construct a clean framed referee transport with zero faults.
    #[must_use]
    pub fn clean() -> Self {
        Self {
            pin_rev: FRANKENSIM_PIN_REV.to_owned(),
            respawns: 0,
            killed: false,
            injected_faults: Vec::new(),
            eagain_served: Vec::new(),
            virtual_clock_ms: 0,
        }
    }

    /// Construct a deterministic fault-injecting transport for DST schedules.
    #[must_use]
    pub fn with_faults(faults: Vec<WorkerFault>) -> Self {
        let mut t = Self::clean();
        t.injected_faults = faults;
        t
    }

    /// Current deterministic virtual clock in milliseconds.
    #[must_use]
    pub const fn virtual_clock_ms(&self) -> i64 {
        self.virtual_clock_ms
    }

    /// True if the worker is currently in a simulated killed state prior to respawn.
    #[must_use]
    pub const fn is_killed(&self) -> bool {
        self.killed
    }
}

impl WorkerTransport for FramedRefereeTransport {
    fn handshake(&mut self) -> Result<String, WorkerError> {
        self.killed = false;
        Ok(self.pin_rev.clone())
    }

    fn send_step_frame(
        &mut self,
        step: u64,
        q: f64,
        p: f64,
        dt: f64,
    ) -> Result<Vec<u8>, WorkerError> {
        self.virtual_clock_ms = self.virtual_clock_ms.saturating_add(1);
        for fault in &self.injected_faults {
            match *fault {
                WorkerFault::ClockSkewMs { delta_ms } if step == 1 => {
                    self.virtual_clock_ms = self.virtual_clock_ms.saturating_add(delta_ms);
                }
                WorkerFault::SigKill { step: target } if target == step && self.respawns == 0 => {
                    // ubs:ignore (Unix SIGKILL fault, not a cryptographic signature)
                    self.killed = true;
                    return Err(WorkerError::WorkerKilled { step });
                }
                WorkerFault::EAgain { step: target }
                    if target == step && !self.eagain_served.contains(&step) =>
                {
                    self.eagain_served.push(step);
                    return Err(WorkerError::TransientEAgain { step });
                }
                WorkerFault::TruncatedFrame {
                    step: target,
                    cut_bytes,
                } if target == step && self.respawns == 0 => {
                    let (qn, pn) = referee_verlet_step(q, p, dt);
                    let frame = encode_step_frame(&StepPayload {
                        step,
                        q: qn,
                        p: pn,
                        state_digest: compute_step_digest(step, qn, pn),
                    });
                    let keep = cut_bytes.min(frame.len().saturating_sub(1));
                    return Ok(frame[..keep].to_vec());
                }
                _ => {}
            }
        }
        let (qn, pn) = referee_verlet_step(q, p, dt);
        let payload = StepPayload {
            step,
            q: qn,
            p: pn,
            state_digest: compute_step_digest(step, qn, pn),
        };
        Ok(encode_step_frame(&payload))
    }

    fn respawn_from_checkpoint(&mut self, _step: u64, _q: f64, _p: f64) -> Result<(), WorkerError> {
        self.killed = false;
        self.respawns = self.respawns.saturating_add(1);
        Ok(())
    }

    fn respawn_count(&self) -> usize {
        self.respawns
    }
}

/// Summary of a completed framed worker rollout.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkerRolloutSummary {
    pub closed_session: Session<Closed>,
    pub step_digests: Vec<[u8; 32]>,
    pub final_q: f64,
    pub final_p: f64,
    pub respawns: usize,
    pub eagain_retries: usize,
}

/// Execute `total_steps` over `transport` using linear session typestates, automatically
/// retrying transient `EAGAIN` and deterministically respawning on mid-job `SIGKILL` or
/// truncated frames without corrupting step ordering or state digests.
#[allow(clippy::too_many_arguments)]
pub fn run_framed_worker_rollout<T: WorkerTransport>(
    transport: &mut T,
    job_id: &str,
    seed: u64,
    initial_q: f64,
    initial_p: f64,
    dt: f64,
    total_steps: u64,
    max_retries_per_step: usize,
) -> Result<WorkerRolloutSummary, WorkerError> {
    if !initial_q.is_finite() || !initial_p.is_finite() || !dt.is_finite() || dt <= 0.0 {
        return Err(WorkerError::Session(SessionError::NonFiniteState {
            step: 0,
        }));
    }
    let pin_rev = transport.handshake()?;
    let mut session = Session::new(job_id, seed).handshake_ack(pin_rev)?;
    let mut q = initial_q;
    let mut p = initial_p;
    let mut digests = Vec::with_capacity(total_steps as usize);
    let mut eagain_retries = 0usize;

    for step in 1..=total_steps {
        let mut attempts = 0usize;
        let payload = loop {
            attempts += 1;
            if attempts > max_retries_per_step.max(1) {
                return Err(WorkerError::RetryBudgetExhausted { step, attempts });
            }
            match transport.send_step_frame(step, q, p, dt) {
                Ok(raw_frame) => match decode_step_frame(&raw_frame) {
                    Ok(decoded) => break decoded,
                    Err(SessionError::TruncatedFrame { .. }) => {
                        transport.respawn_from_checkpoint(step - 1, q, p)?;
                    }
                    Err(e) => return Err(WorkerError::Session(e)),
                },
                Err(WorkerError::TransientEAgain { .. }) => {
                    eagain_retries += 1;
                }
                Err(WorkerError::WorkerKilled { .. }) => {
                    transport.respawn_from_checkpoint(step - 1, q, p)?;
                }
                Err(other) => return Err(other),
            }
        };
        session.record_step(payload)?;
        q = payload.q;
        p = payload.p;
        digests.push(payload.state_digest);
    }

    let closed_session = session.begin_drain().finish_close();
    Ok(WorkerRolloutSummary {
        closed_session,
        step_digests: digests,
        final_q: q,
        final_p: p,
        respawns: transport.respawn_count(),
        eagain_retries,
    })
}

//! The worker's side of the job protocol (`N33c-12`, `ADR-SUITE-02`).
//!
//! [`serve`] announces the build in a `hello`, then runs one job at a time and sends its chunks. State
//! is not kept between processes: a restarted worker computes a resubmitted job from step 0 and leaves
//! out the chunks the client already holds. The rules for the client:
//!
//! - A `resume` comes before the job it belongs to.
//! - A `cancel` stops the job at the next step. Nothing more is sent for it, not even a confirmation.
//! - A frame that cannot be read, or that a worker does not take, ends the connection with an error.
//! - Closing the worker's input ends the process at once, whatever it is doing.

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use frob_core::id::Blake3;
use frob_core::refusal::RefusalCode;
use frob_core::stack::BUILT_UNDER;

use crate::groups::BUILT_WITH;
use crate::job::wire::{Frame, decode, encode};
use crate::job::{Hello, Job, PROTOCOL, ProtocolError, ReceiptClass, Refuse, WrongWorker};

/// What a worker says about its own build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Build {
    pub stack_receipt: Blake3,
    pub receipt_class: ReceiptClass,
}

impl Build {
    /// `verified` is the stack receipt, in hex, that was checked just before this build. Only a build
    /// that has one, and whose libraries were built under the same, counts as a gate build. `None` if
    /// `verified` is not a hash.
    #[must_use]
    pub fn new(verified: Option<&str>) -> Option<Self> {
        let built_under = BUILT_UNDER.receipt.digest();
        let stack_receipt = match verified {
            Some(hex) => Blake3::from_hex(hex).ok()?,
            None => built_under,
        };
        let is_gate = verified.is_some() && stack_receipt == built_under && !BUILT_UNDER.dev;
        Some(Self {
            stack_receipt,
            receipt_class: if is_gate {
                ReceiptClass::Gate
            } else {
                ReceiptClass::Development
            },
        })
    }

    fn hello(self) -> Hello {
        Hello {
            protocol: PROTOCOL.to_owned(),
            stack_receipt: self.stack_receipt,
            receipt_class: self.receipt_class,
            groups: BUILT_WITH.iter().map(|g| g.as_str().to_owned()).collect(),
            capacities: capacities(),
            pid: std::process::id(),
        }
    }
}

/// Limits of the engine, read from its own constants.
fn capacities() -> BTreeMap<String, u64> {
    #[cfg(feature = "referee")]
    let limits = [
        (
            "sustained_contact_capacity",
            fs_contact::sustained::solve::MAX_CONTACTS,
        ),
        ("scene_bodies", fs_contact::broad_phase::MAX_SWEEP_ITEMS),
    ];
    #[cfg(not(feature = "referee"))]
    let limits: [(&str, usize); 0] = [];
    limits
        .into_iter()
        .map(|(name, limit)| (name.to_owned(), limit as u64))
        .collect()
}

/// Serve one client until it closes `input`, which ends the process.
///
/// # Errors
///
/// A frame could not be read or written, or was not one a worker takes. The connection is then of no
/// further use.
pub fn serve(
    build: Build,
    mut input: impl Read + Send + 'static,
    output: &mut impl Write,
) -> Result<(), ProtocolError> {
    send(&Frame::Hello(build.hello()), output)?;

    let (to_inbox, frames) = mpsc::channel();
    // A thread of its own notices the end of the input while a step runs or while the client leaves
    // the output unread.
    thread::spawn(move || {
        loop {
            let frame = decode(&mut input);
            if frame == Err(ProtocolError::Closed) {
                std::process::exit(0);
            }
            let is_last = frame.is_err();
            if to_inbox.send(frame).is_err() || is_last {
                return;
            }
        }
    });

    let mut inbox = Inbox {
        frames,
        waiting: VecDeque::new(),
    };
    let mut resume = None;
    loop {
        match inbox.next()? {
            Frame::Resume(r) => resume = Some(r),
            Frame::Job(job) => {
                let job_hash = job.hash()?;
                let first = match resume.take() {
                    Some(r) if r.job_hash != job_hash => return Err(ProtocolError::OtherJob),
                    Some(r) if !ignores_resume() => r.next_index,
                    _ => 0,
                };
                run(build, &job, job_hash, first, &mut inbox, output)?;
            }
            // Its job has already ended.
            Frame::Cancel(_) => {}
            other @ (Frame::Hello(_) | Frame::Chunk(_) | Frame::Refuse(_)) => {
                return Err(ProtocolError::Unexpected(other.kind()));
            }
        }
    }
}

fn ignores_resume() -> bool {
    frob_core::planted!(crate::planted::CATALOG, "ignore-resume")
}

fn send(frame: &Frame, output: &mut impl Write) -> Result<(), ProtocolError> {
    encode(frame, output)?;
    output.flush().map_err(|e| ProtocolError::Io(e.kind()))
}

/// Frames that arrived, in order.
struct Inbox {
    frames: Receiver<Result<Frame, ProtocolError>>,
    waiting: VecDeque<Frame>,
}

impl Inbox {
    fn next(&mut self) -> Result<Frame, ProtocolError> {
        match self.waiting.pop_front() {
            Some(frame) => Ok(frame),
            None => self.frames.recv().unwrap_or(Err(ProtocolError::Closed)),
        }
    }

    /// Whether the client has withdrawn the job.
    fn cancels(&mut self, job_hash: Blake3) -> Result<bool, ProtocolError> {
        loop {
            match self.frames.try_recv() {
                Ok(frame) => self.waiting.push_back(frame?),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Err(ProtocolError::Closed),
            }
        }
        let cancel = |f: &Frame| matches!(f, Frame::Cancel(c) if c.job_hash == job_hash);
        let at = self.waiting.iter().position(cancel);
        Ok(at.is_some_and(|at| self.waiting.remove(at).is_some()))
    }
}

/// Run one job and send its chunks from `first` on, or say why not.
fn run(
    build: Build,
    job: &Job,
    job_hash: Blake3,
    first: u64,
    inbox: &mut Inbox,
    output: &mut impl Write,
) -> Result<(), ProtocolError> {
    let refusal = if job.stack_receipt == build.stack_receipt {
        match compute(job, job_hash, first, inbox, output)? {
            Ok(()) => return Ok(()),
            Err(refusal) => refusal,
        }
    } else {
        let wrong = WrongWorker::Receipt {
            expected: job.stack_receipt,
            worker: build.stack_receipt,
        };
        (RefusalCode::FrobRef791, wrong.to_string())
    };
    let (code, upstream_reason) = refusal;
    let refuse = Refuse {
        job_hash,
        code,
        upstream_reason,
    };
    send(&Frame::Refuse(refuse), output)
}

type Refused = (RefusalCode, String);

#[cfg(feature = "referee")]
fn compute(
    job: &Job,
    job_hash: Blake3,
    first: u64,
    inbox: &mut Inbox,
    output: &mut impl Write,
) -> Result<Result<(), Refused>, ProtocolError> {
    use crate::rollout::Rollout;

    let mut rollout = match Rollout::start(job) {
        Ok(rollout) => rollout,
        Err(refusal) => return Ok(Err(convert(refusal))),
    };
    while !rollout.is_finished() && !inbox.cancels(job_hash)? {
        match rollout.advance() {
            Ok(Some(chunk)) if chunk.extent().index >= first => {
                send(&Frame::Chunk(chunk), output)?;
            }
            Ok(_) => {}
            Err(refusal) => return Ok(Err(convert(refusal))),
        }
    }
    Ok(Ok(()))
}

/// The engine's reason under a registered code. `N33a-13` splits these cases further.
#[cfg(feature = "referee")]
fn convert(refusal: crate::referee::RefereeRefusal) -> Refused {
    use crate::referee::RefereeRefusalKind as Kind;

    let code = match refusal.kind {
        Kind::NonFinite { .. }
        | Kind::LengthMismatch { .. }
        | Kind::InvalidStep
        | Kind::Import { .. }
        | Kind::UnknownName { .. }
        | Kind::InvalidParameter { .. } => RefusalCode::FrobRef802,
        Kind::Upstream | Kind::Capacity { .. } | Kind::ContactPair { .. } => {
            RefusalCode::FrobRef792
        }
    };
    (code, refusal.reason)
}

#[cfg(not(feature = "referee"))]
fn compute(
    _: &Job,
    _: Blake3,
    _: u64,
    _: &mut Inbox,
    _: &mut impl Write,
) -> Result<Result<(), Refused>, ProtocolError> {
    let absent = crate::groups::GroupAbsent::new(crate::groups::Group::Referee);
    Ok(Err((RefusalCode::FrobRef790, absent.to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_verified_receipt_of_these_libraries_makes_a_gate_build() {
        let own = BUILT_UNDER.receipt.digest();
        let class = |hex: Option<&str>| Build::new(hex).map(|b| (b.stack_receipt, b.receipt_class));
        let gate = if BUILT_UNDER.dev {
            ReceiptClass::Development
        } else {
            ReceiptClass::Gate
        };
        assert_eq!(class(Some(&own.to_hex())), Some((own, gate)));
        assert_eq!(class(None), Some((own, ReceiptClass::Development)));
        let other = "7".repeat(64);
        let expected = Blake3::from_hex(&other).unwrap();
        assert_eq!(
            class(Some(&other)),
            Some((expected, ReceiptClass::Development))
        );
        assert_eq!(class(Some(&other[1..])), None);
    }
}

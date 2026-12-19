//! Closed-loop reductions licensed by acquired sensor and world geometry.
//! A linear representation alone cannot authorize a controller.

use frob_algebra::AlgebraError;
use frob_core::refusal::{Refusal, RefusalCode, Repair, RetryPolicy};
use std::fmt;

pub mod allocation;
mod context_id;
pub mod equivariance;
pub mod event;
pub mod fixtures;
pub mod parity;
pub mod patch;
pub mod reduce;
mod representation;
mod spectrum;
pub mod stance;
pub mod use_group;

/// Keep observation refusals, context refusals and numerical errors
/// distinguishable so callers cannot turn a denied request into a command.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    Invalid(&'static str),
    Refused(Box<Refusal>),
    Algebra(AlgebraError),
    Revoked(frob_algebra::group::context::Breaker),
}

impl From<AlgebraError> for Error {
    fn from(err: AlgebraError) -> Self {
        Self::Algebra(err)
    }
}

impl From<Box<Refusal>> for Error {
    fn from(err: Box<Refusal>) -> Self {
        Self::Refused(err)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(msg) => f.write_str(msg),
            Self::Refused(r) => r.fmt(f),
            Self::Algebra(a) => a.fmt(f),
            Self::Revoked(why) => write!(f, "controller permission revoked by {why:?}"),
        }
    }
}

impl std::error::Error for Error {}

fn refused(pointer: String, observed: String, required: String) -> Error {
    Error::Refused(refusal(pointer, observed, required))
}

fn refusal(pointer: String, observed: String, required: String) -> Box<Refusal> {
    Box::new(Refusal::new(
        RefusalCode::FrobRef461,
        "A symmetric reduction was requested under a group not contained in Γ_use",
        pointer,
        observed,
        required,
        "group-element",
        RetryPolicy::AfterChange,
        vec![
            Repair::new("Use Γ_use"),
            Repair::new("Remove the asymmetry with the restoring edit proposed by analysis A-03"),
        ],
    ))
}

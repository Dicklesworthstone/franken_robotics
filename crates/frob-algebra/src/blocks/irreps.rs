//! Exact character tables from signed generators (BD-048).
//!
//! The table is derived independently of the aligned bases in the learning
//! layer. Breadth-first words also specify how to extend any channel action
//! supplied on those generators. Element zero is always the identity.

mod character;
mod closure;
mod projector;
mod report;
mod split;

use super::{
    Presentation, SignedPermOp,
    exact::{Field, MAX_PERIOD},
    orbit,
};
use crate::AlgebraError;
pub use character::{Character, Characters, RootSum};
pub use closure::{Class, Group};
pub use projector::{Projector, RationalMatrix};
pub use report::{Constituent, Count, Space};

pub const MAX_ORDER: usize = 256;
pub const MAX_CHANNELS: usize = 1024;
pub const MAX_GENERATORS: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    Invalid(String),
    Unsupported {
        order: usize,
        reason: &'static str,
    },
    Quaternionic {
        order: usize,
        row: usize,
        degree: usize,
        indicator: i8,
    },
    Budget {
        expression: &'static str,
        bits: u32,
        limit: u32,
    },
    Inconsistent(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(s) => write!(f, "invalid representation: {s}"),
            Self::Unsupported { order, reason } => {
                write!(f, "FROB-REF-214: {reason} (order {order})")
            }
            Self::Quaternionic {
                order,
                row,
                degree,
                indicator,
            } => write!(
                f,
                "FROB-REF-214: group of order {order}, character {row} of degree {degree} has indicator {indicator}"
            ),
            Self::Budget {
                expression,
                bits,
                limit,
            } => write!(
                f,
                "FROB-REF-215: {expression} requires {bits} bits (cap {limit})"
            ),
            Self::Inconsistent(s) => write!(f, "exact representation check failed: {s}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<AlgebraError> for Error {
    fn from(e: AlgebraError) -> Self {
        match e {
            AlgebraError::ExactBudget { expression, bits } => Self::Budget {
                expression,
                bits: bits + 1,
                limit: bits,
            },
            _ => Self::Invalid(e.to_string()),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

fn check_dim(dim: usize) -> Result<()> {
    if dim == 0 {
        return Err(Error::Invalid("empty channel space".into()));
    }
    if dim > MAX_CHANNELS {
        return Err(Error::Budget {
            expression: "signed channel index",
            bits: (dim - 1).bit_width(),
            limit: (MAX_CHANNELS - 1).bit_width(),
        });
    }
    Ok(())
}

#![forbid(unsafe_code)]

//! Requirement syntax tree, unit/clock checker, and bounded temporal window AST
//! (`ADR-ARENA-02`..`06`, `N24a-04`, `RCB-07D`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr (L-7).

/// Atomic scalar comparison operator over dimensionless normalized signal margins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompareOp {
    Le,
    Lt,
    Ge,
    Gt,
}

/// Typed requirement AST (`frob.spec.ast/1`) supporting boolean connectives and bounded
/// discrete-time temporal operators `Always[a, b]` and `Eventually[a, b]`.
#[derive(Debug, Clone, PartialEq)]
pub enum ReqExpr {
    /// Atomic predicate `signal <op> bound` (margin positive when satisfied).
    Atom {
        signal: String,
        op: CompareOp,
        bound: f64,
    },
    /// Logical conjunction (`min` over margins).
    And(Vec<ReqExpr>),
    /// Logical disjunction (`max` over margins).
    Or(Vec<ReqExpr>),
    /// Logical negation (`-margin`).
    Not(Box<ReqExpr>),
    /// Bounded discrete-tick `Always[start_tick, end_tick]` (`G_[a,b]`).
    Always {
        start_tick: usize,
        end_tick: usize,
        inner: Box<ReqExpr>,
    },
    /// Bounded discrete-tick `Eventually[start_tick, end_tick]` (`F_[a,b]`).
    Eventually {
        start_tick: usize,
        end_tick: usize,
        inner: Box<ReqExpr>,
    },
}

/// Structural AST validation errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AstError {
    EmptySignalName,
    NonFiniteBound { signal: String },
    EmptyConnective,
    InvertedWindow { start_tick: usize, end_tick: usize },
}

impl ReqExpr {
    /// Validate that every atomic bound is finite, signal names are non-empty,
    /// connectives are non-empty, and temporal windows satisfy `start_tick <= end_tick`.
    pub fn validate(&self) -> Result<(), AstError> {
        match self {
            Self::Atom { signal, bound, .. } => {
                if signal.trim().is_empty() {
                    return Err(AstError::EmptySignalName);
                }
                if !bound.is_finite() {
                    return Err(AstError::NonFiniteBound {
                        signal: signal.clone(),
                    });
                }
                Ok(())
            }
            Self::And(children) | Self::Or(children) => {
                if children.is_empty() {
                    return Err(AstError::EmptyConnective);
                }
                for child in children {
                    child.validate()?;
                }
                Ok(())
            }
            Self::Not(inner) => inner.validate(),
            Self::Always {
                start_tick,
                end_tick,
                inner,
            }
            | Self::Eventually {
                start_tick,
                end_tick,
                inner,
            } => {
                if start_tick > end_tick {
                    return Err(AstError::InvertedWindow {
                        start_tick: *start_tick,
                        end_tick: *end_tick,
                    });
                }
                inner.validate()
            }
        }
    }
}

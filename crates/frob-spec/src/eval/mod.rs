#![forbid(unsafe_code)]

//! Offline 3-valued Kleene requirement evaluator with signed robustness margins
//! (`ADR-ARENA-04`, `ADR-ARENA-05`, `BD-121`, `RCB-07D`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr (L-7).

use std::collections::BTreeMap;

use crate::ast::{CompareOp, ReqExpr};

/// Three-valued Kleene satisfaction truth value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThreeValued {
    Satisfied,
    Violated,
    Unknown,
}

/// Evaluation outcome pairing 3-valued truth with signed robustness margin
/// (`> 0` satisfied, `< 0` violated, `None` when unknown/missing signal).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvalOutcome {
    pub truth: ThreeValued,
    pub margin: Option<f64>,
}

/// Discrete-time trace table mapping signal names to equal-length tick series.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SignalTrace {
    signals: BTreeMap<String, Vec<f64>>,
    ticks: usize,
}

impl SignalTrace {
    #[must_use]
    pub fn new(ticks: usize) -> Self {
        Self {
            signals: BTreeMap::new(),
            ticks,
        }
    }

    pub fn insert_signal(&mut self, name: impl Into<String>, values: Vec<f64>) -> bool {
        if values.len() != self.ticks {
            return false;
        }
        self.signals.insert(name.into(), values);
        true
    }

    #[must_use]
    pub const fn ticks(&self) -> usize {
        self.ticks
    }

    #[must_use]
    pub fn sample(&self, name: &str, tick: usize) -> Option<f64> {
        let val = *self.signals.get(name)?.get(tick)?;
        if val.is_finite() { Some(val) } else { None }
    }
}

/// Evaluate `expr` on `trace` starting at discrete tick `t` under 3-valued Kleene semantics.
#[must_use]
pub fn eval_expr(expr: &ReqExpr, trace: &SignalTrace, t: usize) -> EvalOutcome {
    match expr {
        ReqExpr::Atom { signal, op, bound } => {
            if !bound.is_finite() {
                return EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                };
            }
            let Some(v) = trace.sample(signal, t) else {
                return EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                };
            };
            let (sat, margin) = match op {
                CompareOp::Le => (v <= *bound, *bound - v),
                CompareOp::Lt => (v < *bound, *bound - v),
                CompareOp::Ge => (v >= *bound, v - *bound),
                CompareOp::Gt => (v > *bound, v - *bound),
            };
            EvalOutcome {
                truth: if sat {
                    ThreeValued::Satisfied
                } else {
                    ThreeValued::Violated
                },
                margin: margin.is_finite().then_some(margin),
            }
        }
        ReqExpr::Not(inner) => {
            let r = eval_expr(inner, trace, t);
            let truth = match r.truth {
                ThreeValued::Satisfied => ThreeValued::Violated,
                ThreeValued::Violated => ThreeValued::Satisfied,
                ThreeValued::Unknown => ThreeValued::Unknown,
            };
            EvalOutcome {
                truth,
                margin: r.margin.map(|m| -m),
            }
        }
        ReqExpr::And(children) => {
            if children.is_empty() {
                return EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                };
            }
            let mut any_violated = false;
            let mut any_unknown = false;
            let mut min_margin: Option<f64> = None;
            for child in children {
                let r = eval_expr(child, trace, t);
                if let Some(m) = r.margin {
                    min_margin = Some(match min_margin {
                        Some(cur) => cur.min(m),
                        None => m,
                    });
                }
                match r.truth {
                    ThreeValued::Violated => any_violated = true,
                    ThreeValued::Unknown => any_unknown = true,
                    ThreeValued::Satisfied => {}
                }
            }
            EvalOutcome {
                truth: if any_violated {
                    ThreeValued::Violated
                } else if any_unknown {
                    ThreeValued::Unknown
                } else {
                    ThreeValued::Satisfied
                },
                margin: min_margin,
            }
        }
        ReqExpr::Or(children) => {
            if children.is_empty() {
                return EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                };
            }
            let mut any_satisfied = false;
            let mut any_unknown = false;
            let mut max_margin: Option<f64> = None;
            for child in children {
                let r = eval_expr(child, trace, t);
                if let Some(m) = r.margin {
                    max_margin = Some(match max_margin {
                        Some(cur) => cur.max(m),
                        None => m,
                    });
                }
                match r.truth {
                    ThreeValued::Satisfied => any_satisfied = true,
                    ThreeValued::Unknown => any_unknown = true,
                    ThreeValued::Violated => {}
                }
            }
            EvalOutcome {
                truth: if any_satisfied {
                    ThreeValued::Satisfied
                } else if any_unknown {
                    ThreeValued::Unknown
                } else {
                    ThreeValued::Violated
                },
                margin: max_margin,
            }
        }
        ReqExpr::Always {
            start_tick,
            end_tick,
            inner,
        } => {
            if start_tick > end_tick {
                return EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                };
            }
            let lo = t.saturating_add(*start_tick);
            let hi = t.saturating_add(*end_tick);
            if lo >= trace.ticks() {
                return EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                };
            }
            let mut any_violated = false;
            let mut any_unknown = hi >= trace.ticks();
            let last = hi.min(trace.ticks().saturating_sub(1));
            let mut min_margin: Option<f64> = None;
            for k in lo..=last {
                let r = eval_expr(inner, trace, k);
                if let Some(m) = r.margin {
                    min_margin = Some(match min_margin {
                        Some(cur) => cur.min(m),
                        None => m,
                    });
                }
                match r.truth {
                    ThreeValued::Violated => any_violated = true,
                    ThreeValued::Unknown => any_unknown = true,
                    ThreeValued::Satisfied => {}
                }
            }
            EvalOutcome {
                truth: if any_violated {
                    ThreeValued::Violated
                } else if any_unknown {
                    ThreeValued::Unknown
                } else {
                    ThreeValued::Satisfied
                },
                margin: min_margin,
            }
        }
        ReqExpr::Eventually {
            start_tick,
            end_tick,
            inner,
        } => {
            if start_tick > end_tick {
                return EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                };
            }
            let lo = t.saturating_add(*start_tick);
            let hi = t.saturating_add(*end_tick);
            if lo >= trace.ticks() {
                return EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                };
            }
            let mut any_satisfied = false;
            let mut any_unknown = hi >= trace.ticks();
            let last = hi.min(trace.ticks().saturating_sub(1));
            let mut max_margin: Option<f64> = None;
            for k in lo..=last {
                let r = eval_expr(inner, trace, k);
                if let Some(m) = r.margin {
                    max_margin = Some(match max_margin {
                        Some(cur) => cur.max(m),
                        None => m,
                    });
                }
                match r.truth {
                    ThreeValued::Satisfied => any_satisfied = true,
                    ThreeValued::Unknown => any_unknown = true,
                    ThreeValued::Violated => {}
                }
            }
            EvalOutcome {
                truth: if any_satisfied {
                    ThreeValued::Satisfied
                } else if any_unknown {
                    ThreeValued::Unknown
                } else {
                    ThreeValued::Violated
                },
                margin: max_margin,
            }
        }
    }
}

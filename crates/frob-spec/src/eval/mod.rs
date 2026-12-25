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
            let mut any_all_nonfinite = false;
            let mut any_violated_nonfinite = false;
            let mut min_all: Option<f64> = None;
            let mut min_violated: Option<f64> = None;
            for child in children {
                let r = eval_expr(child, trace, t);
                match r.margin {
                    Some(m) => min_all = Some(min_all.map_or(m, |cur| cur.min(m))),
                    None => any_all_nonfinite = true,
                }
                match r.truth {
                    ThreeValued::Violated => {
                        any_violated = true;
                        match r.margin {
                            Some(m) => {
                                min_violated = Some(min_violated.map_or(m, |cur| cur.min(m)));
                            }
                            None => any_violated_nonfinite = true,
                        }
                    }
                    ThreeValued::Unknown => any_unknown = true,
                    ThreeValued::Satisfied => {}
                }
            }
            if any_violated {
                EvalOutcome {
                    truth: ThreeValued::Violated,
                    margin: if any_violated_nonfinite {
                        None
                    } else {
                        min_violated
                    },
                }
            } else if any_unknown {
                EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                }
            } else {
                EvalOutcome {
                    truth: ThreeValued::Satisfied,
                    margin: if any_all_nonfinite { None } else { min_all },
                }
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
            let mut any_all_nonfinite = false;
            let mut any_satisfied_nonfinite = false;
            let mut max_all: Option<f64> = None;
            let mut max_satisfied: Option<f64> = None;
            for child in children {
                let r = eval_expr(child, trace, t);
                match r.margin {
                    Some(m) => max_all = Some(max_all.map_or(m, |cur| cur.max(m))),
                    None => any_all_nonfinite = true,
                }
                match r.truth {
                    ThreeValued::Satisfied => {
                        any_satisfied = true;
                        match r.margin {
                            Some(m) => {
                                max_satisfied = Some(max_satisfied.map_or(m, |cur| cur.max(m)));
                            }
                            None => any_satisfied_nonfinite = true,
                        }
                    }
                    ThreeValued::Unknown => any_unknown = true,
                    ThreeValued::Violated => {}
                }
            }
            if any_satisfied {
                EvalOutcome {
                    truth: ThreeValued::Satisfied,
                    margin: if any_satisfied_nonfinite {
                        None
                    } else {
                        max_satisfied
                    },
                }
            } else if any_unknown {
                EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                }
            } else {
                EvalOutcome {
                    truth: ThreeValued::Violated,
                    margin: if any_all_nonfinite { None } else { max_all },
                }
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
            let Some(lo) = t.checked_add(*start_tick) else {
                return EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                };
            };
            if lo >= trace.ticks() {
                return EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                };
            }
            let hi = t.checked_add(*end_tick);
            let mut any_violated = false;
            let mut any_unknown = hi.is_none_or(|h| h >= trace.ticks());
            let last = hi.map_or(trace.ticks().saturating_sub(1), |h| {
                h.min(trace.ticks().saturating_sub(1))
            });
            let mut any_all_nonfinite = false;
            let mut any_violated_nonfinite = false;
            let mut min_all: Option<f64> = None;
            let mut min_violated: Option<f64> = None;
            for k in lo..=last {
                let r = eval_expr(inner, trace, k);
                match r.margin {
                    Some(m) => min_all = Some(min_all.map_or(m, |cur| cur.min(m))),
                    None => any_all_nonfinite = true,
                }
                match r.truth {
                    ThreeValued::Violated => {
                        any_violated = true;
                        match r.margin {
                            Some(m) => {
                                min_violated = Some(min_violated.map_or(m, |cur| cur.min(m)));
                            }
                            None => any_violated_nonfinite = true,
                        }
                    }
                    ThreeValued::Unknown => any_unknown = true,
                    ThreeValued::Satisfied => {}
                }
            }
            if any_violated {
                EvalOutcome {
                    truth: ThreeValued::Violated,
                    margin: if any_violated_nonfinite {
                        None
                    } else {
                        min_violated
                    },
                }
            } else if any_unknown {
                EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                }
            } else {
                EvalOutcome {
                    truth: ThreeValued::Satisfied,
                    margin: if any_all_nonfinite { None } else { min_all },
                }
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
            let Some(lo) = t.checked_add(*start_tick) else {
                return EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                };
            };
            if lo >= trace.ticks() {
                return EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                };
            }
            let hi = t.checked_add(*end_tick);
            let mut any_satisfied = false;
            let mut any_unknown = hi.is_none_or(|h| h >= trace.ticks());
            let last = hi.map_or(trace.ticks().saturating_sub(1), |h| {
                h.min(trace.ticks().saturating_sub(1))
            });
            let mut any_all_nonfinite = false;
            let mut any_satisfied_nonfinite = false;
            let mut max_all: Option<f64> = None;
            let mut max_satisfied: Option<f64> = None;
            for k in lo..=last {
                let r = eval_expr(inner, trace, k);
                match r.margin {
                    Some(m) => max_all = Some(max_all.map_or(m, |cur| cur.max(m))),
                    None => any_all_nonfinite = true,
                }
                match r.truth {
                    ThreeValued::Satisfied => {
                        any_satisfied = true;
                        match r.margin {
                            Some(m) => {
                                max_satisfied = Some(max_satisfied.map_or(m, |cur| cur.max(m)));
                            }
                            None => any_satisfied_nonfinite = true,
                        }
                    }
                    ThreeValued::Unknown => any_unknown = true,
                    ThreeValued::Violated => {}
                }
            }
            if any_satisfied {
                EvalOutcome {
                    truth: ThreeValued::Satisfied,
                    margin: if any_satisfied_nonfinite {
                        None
                    } else {
                        max_satisfied
                    },
                }
            } else if any_unknown {
                EvalOutcome {
                    truth: ThreeValued::Unknown,
                    margin: None,
                }
            } else {
                EvalOutcome {
                    truth: ThreeValued::Violated,
                    margin: if any_all_nonfinite { None } else { max_all },
                }
            }
        }
    }
}

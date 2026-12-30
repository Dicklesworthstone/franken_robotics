#![forbid(unsafe_code)]

//! Offline 3-valued Kleene requirement evaluator with signed robustness margins
//! (`ADR-ARENA-04`, `ADR-ARENA-05`, `BD-121`, `RCB-07D`).
//!
//! [`eval_expr`] follows the definitions and reads the whole trace. [`online::Monitor`] gives the same answers during a run
//! and keeps no trace; this evaluator is its test.
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr (L-7).

pub mod online;

use std::collections::BTreeMap;

use crate::ast::{CompareOp, ReqExpr};

/// Three-valued Kleene satisfaction truth value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThreeValued {
    Satisfied,
    Violated,
    Unknown,
}

impl std::ops::Not for ThreeValued {
    type Output = Self;

    fn not(self) -> Self {
        match self {
            Self::Satisfied => Self::Violated,
            Self::Violated => Self::Satisfied,
            Self::Unknown => Self::Unknown,
        }
    }
}

/// The atom and the tick that an outcome rests on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decider {
    /// Counted from the left of the formula, from 0.
    pub atom: usize,
    pub tick: usize,
    /// From the signal to its bound, in the unit of the signal; above zero when the atom holds.
    pub distance: f64,
}

/// Evaluation outcome pairing 3-valued truth with signed robustness margin
/// (`> 0` satisfied, `< 0` violated, `None` when unknown/missing signal).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvalOutcome {
    pub truth: ThreeValued,
    pub margin: Option<f64>,
    /// `None` for an unknown outcome, except where the atom held or failed by less than its signal may change between ticks.
    pub decider: Option<Decider>,
}

const NO_SAMPLE: EvalOutcome = EvalOutcome {
    truth: ThreeValued::Unknown,
    margin: None,
    decider: None,
};

impl EvalOutcome {
    /// Inside a formula a margin that overflows counts as the largest number, so that no milder one hides it. Outside it
    /// is none, because its size is not known.
    fn reported(mut self) -> Self {
        self.margin = self.margin.filter(|m| m.abs() < f64::MAX);
        self
    }
}

/// The value of a signal at a tick, and how far it can have been from there since the tick before.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub value: f64,
    /// 0 for a signal that is constant over a step, like a force, and for one that is known between ticks.
    pub change: f64,
}

impl Sample {
    fn is_known(&self) -> bool {
        self.value.is_finite() && self.change >= 0.
    }
}

/// Discrete-time trace table mapping signal names to equal-length tick series.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SignalTrace {
    signals: BTreeMap<String, Vec<Sample>>,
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

    /// A signal that does not change between ticks.
    pub fn insert_signal(&mut self, name: impl Into<String>, values: Vec<f64>) -> bool {
        let samples = values
            .into_iter()
            .map(|value| Sample { value, change: 0. })
            .collect();
        self.insert_samples(name, samples)
    }

    pub fn insert_samples(&mut self, name: impl Into<String>, samples: Vec<Sample>) -> bool {
        if samples.len() != self.ticks {
            return false;
        }
        self.signals.insert(name.into(), samples);
        true
    }

    #[must_use]
    pub const fn ticks(&self) -> usize {
        self.ticks
    }

    #[must_use]
    pub fn sample(&self, name: &str, tick: usize) -> Option<Sample> {
        self.signals.get(name)?.get(tick).copied()
    }
}

/// On which side of the bound a small margin proves nothing. Between two ticks a signal may cross its bound and come back.
/// "Always" cannot rest on an atom that held only just. "Eventually" cannot be denied by one that failed only just, while
/// one tick at which it held is proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Doubt {
    Held,
    Failed,
}

impl Doubt {
    const fn under(always: bool) -> Option<Self> {
        Some(if always { Self::Held } else { Self::Failed })
    }

    fn negated(doubt: Option<Self>) -> Option<Self> {
        doubt.map(|d| match d {
            Self::Held => Self::Failed,
            Self::Failed => Self::Held,
        })
    }
}

/// One atom at one tick.
fn eval_atom(
    (op, bound, scale): (CompareOp, f64, f64),
    sample: Option<Sample>,
    doubt: Option<Doubt>,
    (atom, tick): (usize, usize),
) -> EvalOutcome {
    let Some(Sample { value: v, change }) = sample.filter(Sample::is_known) else {
        return NO_SAMPLE;
    };
    if !(bound.is_finite() && scale.is_finite() && scale > 0.) {
        return NO_SAMPLE;
    }
    let (holds, distance) = match op {
        CompareOp::Le => (v <= bound, bound - v),
        CompareOp::Lt => (v < bound, bound - v),
        CompareOp::Ge => (v >= bound, v - bound),
        CompareOp::Gt => (v > bound, v - bound),
    };
    let decider = Some(Decider {
        atom,
        tick,
        distance,
    });
    let open = match doubt {
        Some(Doubt::Held) => holds && distance < change,
        Some(Doubt::Failed) => !holds && -distance < change,
        None => false,
    };
    if open {
        return EvalOutcome {
            truth: ThreeValued::Unknown,
            margin: None,
            decider,
        };
    }
    let scale = if frob_core::planted!(crate::planted::CATALOG, "nc-2904") {
        1.
    } else {
        scale
    };
    EvalOutcome {
        truth: if holds {
            ThreeValued::Satisfied
        } else {
            ThreeValued::Violated
        },
        margin: Some((distance / scale).clamp(-f64::MAX, f64::MAX)),
        decider,
    }
}

fn negate(r: EvalOutcome) -> EvalOutcome {
    EvalOutcome {
        truth: !r.truth,
        margin: r.margin.map(|m| -m),
        decider: r.decider,
    }
}

/// Whether `a` weighs more than `b` where all of them have to hold (`all`), or one of them. Equal ones keep their order.
fn outweighs(all: bool, a: &EvalOutcome, b: &EvalOutcome) -> bool {
    let (Some(x), Some(y)) = (a.margin, b.margin) else {
        return false;
    };
    let first = if all {
        ThreeValued::Violated
    } else {
        ThreeValued::Satisfied
    };
    let ahead = if all { x < y } else { x > y };
    ahead || (x == y && a.truth == first && b.truth != first)
}

/// Several outcomes that all have to hold, or one of them.
struct Gathered {
    all: bool,
    heaviest: Option<EvalOutcome>,
    unknown: Option<EvalOutcome>,
}

impl Gathered {
    const fn new(all: bool) -> Self {
        Self {
            all,
            heaviest: None,
            unknown: None,
        }
    }

    fn add(&mut self, r: EvalOutcome) {
        if r.truth == ThreeValued::Unknown {
            self.unknown = Some(r);
        } else if self.heaviest.is_none_or(|h| outweighs(self.all, &r, &h)) {
            self.heaviest = Some(r);
        }
    }

    /// What is known decides if it settles the matter whatever the unknown ones are.
    fn outcome(self) -> EvalOutcome {
        let settles = if self.all {
            ThreeValued::Violated
        } else {
            ThreeValued::Satisfied
        };
        match (self.heaviest, self.unknown) {
            (Some(h), _) if h.truth == settles => h,
            (_, Some(u)) => u,
            (Some(h), None) => h,
            (None, None) => NO_SAMPLE,
        }
    }
}

/// Evaluate `expr` on `trace` starting at discrete tick `t` under 3-valued Kleene semantics.
#[must_use]
pub fn eval_expr(expr: &ReqExpr, trace: &SignalTrace, t: usize) -> EvalOutcome {
    eval(expr, trace, t, None, &mut 0).reported()
}

/// `atom` is the number of the next atom, so that every one keeps its own.
fn eval(
    expr: &ReqExpr,
    trace: &SignalTrace,
    t: usize,
    doubt: Option<Doubt>,
    atom: &mut usize,
) -> EvalOutcome {
    match expr {
        ReqExpr::Atom {
            signal,
            op,
            bound,
            scale,
        } => {
            let number = *atom;
            *atom += 1;
            let sample = trace.sample(signal, t);
            eval_atom((*op, *bound, *scale), sample, doubt, (number, t))
        }
        ReqExpr::Not(inner) => negate(eval(inner, trace, t, Doubt::negated(doubt), atom)),
        ReqExpr::And(children) | ReqExpr::Or(children) => {
            let mut found = Gathered::new(matches!(expr, ReqExpr::And(_)));
            for child in children {
                found.add(eval(child, trace, t, doubt, atom));
            }
            found.outcome()
        }
        ReqExpr::Always {
            start_tick,
            end_tick,
            inner,
        }
        | ReqExpr::Eventually {
            start_tick,
            end_tick,
            inner,
        } => {
            let always = matches!(expr, ReqExpr::Always { .. });
            let first = *atom;
            let window = t.checked_add(*start_tick).zip(t.checked_add(*end_tick));
            let mut found = Gathered::new(always);
            if let Some((from, to)) = window.filter(|(from, to)| from <= to) {
                for k in from..=to.min(trace.ticks().saturating_sub(1)) {
                    *atom = first;
                    found.add(eval(inner, trace, k, Doubt::under(always), atom));
                }
                if to >= trace.ticks() {
                    found.add(NO_SAMPLE);
                }
            }
            *atom = first + atoms(inner);
            found.outcome()
        }
    }
}

fn atoms(expr: &ReqExpr) -> usize {
    match expr {
        ReqExpr::Atom { .. } => 1,
        ReqExpr::Not(inner) | ReqExpr::Always { inner, .. } | ReqExpr::Eventually { inner, .. } => {
            atoms(inner)
        }
        ReqExpr::And(children) | ReqExpr::Or(children) => children.iter().map(atoms).sum(),
    }
}

//! The answers of [`eval_expr`](super::eval_expr) at tick 0, one tick at a time.
//!
//! Every part of a formula hands on its outcome for a tick as soon as nothing later can change it. An operator keeps the
//! outcomes that a later window can still need: one, when it is asked at a single tick, like every operator that stands
//! under no other; else at most as many as its window is long. The length of the run does not matter.

use std::collections::VecDeque;

use super::{Doubt, EvalOutcome, Gathered, NO_SAMPLE, Sample, ThreeValued, eval_atom, negate};
use crate::ast::{AstError, CompareOp, ReqExpr};

/// The farthest that a formula may look ahead.
pub const MAX_LOOK_AHEAD: usize = 1 << 24;

/// A formula that is judged while its trace is being made.
#[derive(Debug, Clone)]
pub struct Monitor {
    root: Node,
    signals: Vec<String>,
    tick: usize,
    outcome: Option<EvalOutcome>,
}

/// One part of a formula, with the ticks at which the part above asks for it.
#[derive(Debug, Clone)]
struct Node {
    next: usize,
    last: usize,
    part: Part,
}

#[derive(Debug, Clone)]
enum Part {
    Atom {
        number: usize,
        law: (CompareOp, f64, f64),
        doubt: Option<Doubt>,
    },
    Not(Box<Node>),
    /// "And" or "or": the outcomes of each child that still wait for the same tick of the others.
    Each {
        all: bool,
        children: Vec<(Node, VecDeque<EvalOutcome>)>,
    },
    Over {
        always: bool,
        window: (usize, usize),
        inner: Box<Node>,
        /// The next tick of `inner`.
        at: usize,
        /// Known outcomes that a window can still rest on, the heaviest first.
        waiting: VecDeque<(usize, EvalOutcome)>,
        unknown: Option<(usize, EvalOutcome)>,
    },
}

impl Node {
    fn new(
        expr: &ReqExpr,
        (next, last): (usize, usize),
        doubt: Option<Doubt>,
        signals: &mut Vec<String>,
    ) -> Result<Self, AstError> {
        let asked = (next, last);
        let part = match expr {
            ReqExpr::Atom {
                signal,
                op,
                bound,
                scale,
            } => {
                signals.push(signal.clone());
                Part::Atom {
                    number: signals.len() - 1,
                    law: (*op, *bound, *scale),
                    doubt,
                }
            }
            ReqExpr::Not(inner) => Part::Not(Box::new(Self::new(
                inner,
                asked,
                Doubt::negated(doubt),
                signals,
            )?)),
            ReqExpr::And(parts) | ReqExpr::Or(parts) => {
                let mut children = Vec::with_capacity(parts.len());
                for part in parts {
                    children.push((Self::new(part, asked, doubt, signals)?, VecDeque::new()));
                }
                Part::Each {
                    all: matches!(expr, ReqExpr::And(_)),
                    children,
                }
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
                let far = last.checked_add(*end_tick).filter(|t| *t < MAX_LOOK_AHEAD);
                let Some(far) = far else {
                    return Err(AstError::TooFarAhead {
                        end_tick: *end_tick,
                    });
                };
                let at = next + start_tick;
                Part::Over {
                    always,
                    window: (*start_tick, *end_tick),
                    inner: Box::new(Self::new(inner, (at, far), Doubt::under(always), signals)?),
                    at,
                    waiting: VecDeque::new(),
                    unknown: None,
                }
            }
        };
        Ok(Self { next, last, part })
    }

    /// Takes the samples of the next tick, one for each atom, and returns the outcome for the tick `self.next` if this
    /// settles it.
    fn step(&mut self, tick: usize, samples: &[Option<Sample>]) -> Option<EvalOutcome> {
        if self.next > self.last {
            return None;
        }
        let outcome = match &mut self.part {
            Part::Atom { number, law, doubt } => {
                if tick < self.next {
                    return None;
                }
                let sample = samples.get(*number).copied().flatten();
                eval_atom(*law, sample, *doubt, (*number, tick))
            }
            Part::Not(inner) => negate(inner.step(tick, samples)?),
            Part::Each { all, children } => {
                for (child, queue) in children.iter_mut() {
                    queue.extend(child.step(tick, samples));
                }
                if children.iter().any(|(_, queue)| queue.is_empty()) {
                    return None;
                }
                let mut found = Gathered::new(*all);
                for (_, queue) in children {
                    if let Some(r) = queue.pop_front() {
                        found.add(r);
                    }
                }
                found.outcome()
            }
            Part::Over {
                always,
                window: (from, to),
                inner,
                at,
                waiting,
                unknown,
            } => {
                let r = inner.step(tick, samples)?;
                let now = *at;
                *at += 1;
                if r.truth == ThreeValued::Unknown {
                    *unknown = Some((now, r));
                } else {
                    while waiting
                        .back()
                        .is_some_and(|(_, held)| super::outweighs(*always, &r, held))
                    {
                        waiting.pop_back();
                    }
                    // One that lies in every window to come and weighs as much makes this one useless.
                    if waiting.back().is_none_or(|(k, _)| *k < self.last + *from) {
                        waiting.push_back((now, r));
                    }
                }
                if now < self.next + *to {
                    return None;
                }
                let first = self.next + *from;
                while waiting.front().is_some_and(|(k, _)| *k < first) {
                    waiting.pop_front();
                }
                gathered(*always, waiting, unknown.filter(|(k, _)| *k >= first))
            }
        };
        self.next += 1;
        Some(outcome)
    }

    /// The truth at the one tick this part is asked at, if no later sample can change it.
    fn settled(&self) -> Option<ThreeValued> {
        match &self.part {
            Part::Atom { .. } => None,
            Part::Not(inner) => inner.settled().map(|t| !t),
            Part::Each { all, children } => {
                let decides = decisive(*all);
                let truths: Vec<_> = children
                    .iter()
                    .map(|(child, queue)| {
                        queue
                            .front()
                            .map_or_else(|| child.settled(), |r| Some(r.truth))
                    })
                    .collect();
                if truths.contains(&Some(decides)) {
                    return Some(decides);
                }
                if truths.contains(&None) {
                    return None;
                }
                Some(if truths.contains(&Some(ThreeValued::Unknown)) {
                    ThreeValued::Unknown
                } else {
                    !decides
                })
            }
            Part::Over {
                always, waiting, ..
            } => waiting
                .front()
                .map(|(_, r)| r.truth)
                .filter(|t| *t == decisive(*always)),
        }
    }

    /// The outcome if every window that stands under no other ended with the last sample.
    fn so_far(&self) -> EvalOutcome {
        match &self.part {
            Part::Atom { .. } => NO_SAMPLE,
            Part::Not(inner) => negate(inner.so_far()),
            Part::Each { all, children } => {
                let mut found = Gathered::new(*all);
                for (child, queue) in children {
                    found.add(queue.front().copied().unwrap_or_else(|| child.so_far()));
                }
                found.outcome()
            }
            Part::Over {
                always,
                waiting,
                unknown,
                ..
            } => gathered(*always, waiting, *unknown),
        }
    }

    fn held(&self) -> usize {
        match &self.part {
            Part::Atom { .. } => 0,
            Part::Not(inner) => inner.held(),
            Part::Each { children, .. } => children.iter().map(|(c, q)| q.len() + c.held()).sum(),
            Part::Over { inner, waiting, .. } => waiting.len() + inner.held(),
        }
    }
}

/// The outcome that settles "and" or "always" (`all`), or "or" or "eventually", whatever the others are.
const fn decisive(all: bool) -> ThreeValued {
    if all {
        ThreeValued::Violated
    } else {
        ThreeValued::Satisfied
    }
}

fn gathered(
    all: bool,
    waiting: &VecDeque<(usize, EvalOutcome)>,
    unknown: Option<(usize, EvalOutcome)>,
) -> EvalOutcome {
    let mut found = Gathered::new(all);
    for (_, r) in waiting.front().into_iter().chain(&unknown) {
        found.add(*r);
    }
    found.outcome()
}

impl Monitor {
    /// # Errors
    /// A formula that [`ReqExpr::validate`] refuses, or one that looks more than [`MAX_LOOK_AHEAD`] ticks ahead.
    pub fn new(expr: &ReqExpr) -> Result<Self, AstError> {
        expr.validate()?;
        let mut signals = Vec::new();
        let root = Node::new(expr, (0, 0), None, &mut signals)?;
        Ok(Self {
            root,
            signals,
            tick: 0,
            outcome: None,
        })
    }

    /// The signal of each atom, from the left of the formula.
    #[must_use]
    pub fn signals(&self) -> &[String] {
        &self.signals
    }

    /// Takes the next tick: one sample for each atom, in the order of [`Self::signals`]. Returns the outcome once the whole
    /// formula has it. Further ticks change nothing.
    pub fn step(&mut self, samples: &[Option<Sample>]) -> Option<EvalOutcome> {
        if self.outcome.is_none() {
            let outcome = self.root.step(self.tick, samples);
            self.outcome = outcome.map(EvalOutcome::reported);
            self.tick += 1;
        }
        self.outcome
    }

    /// The truth, if it can no longer change. The margin can.
    #[must_use]
    pub fn settled(&self) -> Option<ThreeValued> {
        self.outcome
            .map_or_else(|| self.root.settled(), |r| Some(r.truth))
    }

    /// The outcome if every window that stands under no other ended with the last tick.
    #[must_use]
    pub fn so_far(&self) -> EvalOutcome {
        self.outcome
            .unwrap_or_else(|| self.root.so_far().reported())
    }

    /// The outcome if no further tick comes: a window that is still open has samples that nobody knows.
    #[must_use]
    pub fn finish(mut self) -> EvalOutcome {
        loop {
            if let Some(r) = self.step(&[]) {
                return r;
            }
        }
    }

    /// How many outcomes are kept at the moment.
    #[must_use]
    pub fn held(&self) -> usize {
        self.root.held()
    }
}

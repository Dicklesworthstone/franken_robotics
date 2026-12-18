//! Deterministic cell worklist scheduling (`N25a-01`, `INV-AUGUR-10`, `RCB-07E`).
//!
//! Scheduling heuristics determine work order and cost only; verdicts depend solely on
//! checked proof obligations (`INV-AUGUR-10`).

use std::collections::VecDeque;

use crate::kernel::{CellStatus, PartitionCell};

/// Worklist priority policy metadata for cell refinement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorklistPolicy {
    BreadthFirst,
    UnresolvedMarginFirst,
}

/// Deterministic FIFO/width-ordered worklist for unresolved partition cells (`D0`).
#[derive(Debug, Clone)]
pub struct CellWorklist {
    policy: WorklistPolicy,
    queue: VecDeque<PartitionCell>,
}

impl CellWorklist {
    #[must_use]
    pub fn new(policy: WorklistPolicy) -> Self {
        Self {
            policy,
            queue: VecDeque::new(),
        }
    }

    pub fn push(&mut self, cell: PartitionCell) {
        if cell.status == CellStatus::Unresolved {
            self.queue.push_back(cell);
        }
    }

    /// Pop the next unresolved cell deterministically according to `self.policy`.
    pub fn pop_next(&mut self) -> Option<PartitionCell> {
        match self.policy {
            WorklistPolicy::BreadthFirst => self.queue.pop_front(),
            WorklistPolicy::UnresolvedMarginFirst => {
                let best_idx = self
                    .queue
                    .iter()
                    .enumerate()
                    .max_by(|(_, a), (_, b)| {
                        let wa = cell_width_num_den(a);
                        let wb = cell_width_num_den(b);
                        wa.0.saturating_mul(wb.1)
                            .cmp(&wb.0.saturating_mul(wa.1))
                            .then_with(|| b.cell_id.cmp(&a.cell_id))
                    })
                    .map(|(i, _)| i)?;
                self.queue.remove(best_idx)
            }
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

fn cell_width_num_den(c: &PartitionCell) -> (i128, i128) {
    let ud = i128::try_from(c.upper.denom()).unwrap_or(1).max(1);
    let ld = i128::try_from(c.lower.denom()).unwrap_or(1).max(1);
    let num = c
        .upper
        .numer()
        .saturating_mul(ld)
        .saturating_sub(c.lower.numer().saturating_mul(ud));
    let den = ud.saturating_mul(ld).max(1);
    (num.max(0), den)
}

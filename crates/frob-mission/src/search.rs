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
                        cmp_cell_width(a, b).then_with(|| b.cell_id.cmp(&a.cell_id))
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

fn cell_width_num_den(c: &PartitionCell) -> Option<(u128, u128)> {
    if c.upper <= c.lower {
        return Some((0, 1));
    }
    let ud = i128::try_from(c.upper.denom()).ok()?;
    let ld = i128::try_from(c.lower.denom()).ok()?;
    let num = c
        .upper
        .numer()
        .checked_mul(ld)?
        .checked_sub(c.lower.numer().checked_mul(ud)?)?;
    let den = c.upper.denom().checked_mul(c.lower.denom())?;
    let num_u = u128::try_from(num).ok()?;
    Some((num_u, den))
}

fn cell_width_f64(c: &PartitionCell) -> f64 {
    if c.upper <= c.lower {
        return 0.0;
    }
    let hi = (c.upper.numer() as f64) / (c.upper.denom() as f64);
    let lo = (c.lower.numer() as f64) / (c.lower.denom() as f64);
    (hi - lo).max(0.0)
}

fn cmp_cell_width(a: &PartitionCell, b: &PartitionCell) -> std::cmp::Ordering {
    if let (Some((na, da)), Some((nb, db))) = (cell_width_num_den(a), cell_width_num_den(b))
        && let (Some(lhs), Some(rhs)) = (na.checked_mul(db), nb.checked_mul(da))
    {
        return lhs.cmp(&rhs);
    }
    cell_width_f64(a).total_cmp(&cell_width_f64(b))
}

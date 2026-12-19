//! Public mission answer artifacts (`a:...`), partition invariants, and withdrawals
//! (`N25a-01`, `N25a-05`, `RCB-07E`).

use frob_core::auth::NoAuthorization;
use frob_core::id::{Blake3, hash_blob};

use crate::kernel::{CellStatus, PartitionCell};

/// Base public metadata attached to every mission answer (`INV-AUGUR-09`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnswerEnvelope {
    pub authorization: NoAuthorization,
}

impl Default for AnswerEnvelope {
    fn default() -> Self {
        Self {
            authorization: NoAuthorization::new(),
        }
    }
}

/// Partition summary verifying `INV-AUGUR-02` (disjoint Inner / Excluded / Unresolved sets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionAnswer {
    pub answer_id: String,
    pub envelope: AnswerEnvelope,
    pub inner_cells: usize,
    pub excluded_cells: usize,
    pub unresolved_cells: usize,
    pub withdrawn: bool,
}

impl MissionAnswer {
    /// Build a content-addressed mission answer over a cell partition (`D0`).
    #[must_use]
    pub fn from_partition(mission_name: &str, cells: &[PartitionCell]) -> Self {
        let mut inner = 0usize;
        let mut excluded = 0usize;
        let mut unresolved = 0usize;
        let mut pre = Vec::new();
        pre.extend_from_slice(b"frob.answer/1\0");
        pre.extend_from_slice(&(mission_name.len() as u64).to_le_bytes());
        pre.extend_from_slice(mission_name.as_bytes());
        pre.extend_from_slice(&(cells.len() as u64).to_le_bytes());
        for c in cells {
            let status_tag: u8 = match c.status {
                CellStatus::Inner => {
                    inner += 1;
                    1
                }
                CellStatus::Excluded => {
                    excluded += 1;
                    2
                }
                CellStatus::Unresolved => {
                    unresolved += 1;
                    3
                }
            };
            pre.extend_from_slice(&c.cell_id.to_le_bytes());
            pre.push(status_tag);
            pre.extend_from_slice(&c.lower.numer().to_le_bytes());
            pre.extend_from_slice(&c.lower.denom().to_le_bytes());
            pre.extend_from_slice(&c.upper.numer().to_le_bytes());
            pre.extend_from_slice(&c.upper.denom().to_le_bytes());
        }
        let digest: Blake3 = hash_blob(&pre);
        Self {
            answer_id: format!("a:{}", digest.to_hex()),
            envelope: AnswerEnvelope::default(),
            inner_cells: inner,
            excluded_cells: excluded,
            unresolved_cells: unresolved,
            withdrawn: false,
        }
    }

    /// Withdraw a previously issued answer cleanly without mutating authorization (`INV-AUGUR-09`).
    pub fn withdraw(&mut self) {
        self.withdrawn = true;
    }
}

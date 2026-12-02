//! The fallback ledger: every kill gate of the register, once, as seeded text (`N40-23` to `N40-29`).
//!
//! Each group of the ledger is one module. A group holds its seed table (the ledger's trigger and fallback,
//! byte for byte, with the decision point, mode, owner section, consumers, `reads` and `reread` of each row),
//! the `--live --ids` list its close-time run checks the committed register against
//! (`scripts/e2e/kill_gate_records.sh`, `N40-03`), and the rules particular to its rows. The seeds are the
//! replay base of `N40-03`'s amendment check ([`seeded_kill_rows`]) and the reference of the decision-bead
//! cross-check (`N40-30`).

use std::collections::BTreeMap;

use crate::register::kill::{KillMode, SeededKillRow, kill_row_seed_hash};

pub mod body;
pub mod foundations;
pub mod late;
pub mod mind1;
pub mod mind2;
pub mod record;
pub mod tenfold;

/// One seeded ledger row: the text its kill record in `registries/gates.toml` must equal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LedgerSeed {
    pub id: &'static str,
    /// Owner subsection (the `section` of the kill record).
    pub section: &'static str,
    /// Consumer subsections (the `consumers` of the kill record).
    pub consumers: &'static [&'static str],
    pub trigger: &'static str,
    pub fallback: &'static str,
    /// Milestone at whose exit the decision is recorded.
    pub decided: &'static str,
    pub mode: KillMode,
    pub reads: &'static [&'static str],
    /// Exits at which a decided row is read again (`N40-03` step 2).
    pub reread: &'static [&'static str],
}

impl LedgerSeed {
    /// `kill::kill_row_seed_hash` of the seeded trigger and fallback (`frob.kill-seed/1`).
    #[must_use]
    pub fn seed_hash(&self) -> String {
        kill_row_seed_hash(self.trigger, self.fallback)
    }

    /// The row as `N40-03`'s amendment replay reads it.
    #[must_use]
    pub fn seeded_kill_row(&self) -> SeededKillRow {
        SeededKillRow {
            trigger: self.trigger.to_owned(),
            fallback: self.fallback.to_owned(),
            decided: Some(self.decided.to_owned()),
            mode: self.mode,
            reads: self.reads.iter().map(|s| (*s).to_owned()).collect(),
        }
    }
}

/// The replay seeds of one or more groups, keyed by kill-gate identifier.
#[must_use]
pub fn seeded_kill_rows(seeds: &[LedgerSeed]) -> BTreeMap<String, SeededKillRow> {
    seeds
        .iter()
        .map(|s| (s.id.to_owned(), s.seeded_kill_row()))
        .collect()
}

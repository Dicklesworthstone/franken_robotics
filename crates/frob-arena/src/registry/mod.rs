//! Registry of Arena tasks, world-family split isolation, and pre-committed analytic
//! fixtures (`ADR-ARENA-10`, `INV-ARENA-04`, `GATE-ARENA-02`, `RISK-44`, `RCB-07D`).

use std::collections::BTreeMap;
use std::fmt;

use frob_spec::TaskId;

/// Data split partition preventing tuning leakage into confirmation evaluation (`RISK-44`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SplitPartition {
    Train,
    Tune,
    ConfirmHeldOut,
}

/// One registered Arena task entry bound to its immutable split partition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredTask {
    pub task_id: TaskId,
    pub name: String,
    pub world_family: String,
    pub split: SplitPartition,
    pub analytic_fixture: bool,
}

/// Deterministic split/registration violation errors (`GATE-ARENA-02`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
    DuplicateTask(String),
    SplitLeakage {
        world_family: String,
        existing: SplitPartition,
        attempted: SplitPartition,
    },
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateTask(name) => write!(f, "duplicate Arena task `{name}`"),
            Self::SplitLeakage {
                world_family,
                existing,
                attempted,
            } => write!(
                f,
                "GATE-ARENA-02 split leakage: world_family `{world_family}` bound to {existing:?}, cannot register under {attempted:?}"
            ),
        }
    }
}

impl std::error::Error for RegistryError {}

/// Immutable split-checked Arena task registry enforcing zero world-family overlap between
/// `Train`/`Tune` and `ConfirmHeldOut` (`GATE-ARENA-02`).
#[derive(Debug, Clone, Default)]
pub struct ArenaTaskRegistry {
    tasks: BTreeMap<String, RegisteredTask>,
    family_split: BTreeMap<String, SplitPartition>,
}

impl ArenaTaskRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a task while enforcing strict world-family split isolation (`GATE-ARENA-02`).
    pub fn register(&mut self, entry: RegisteredTask) -> Result<(), RegistryError> {
        if self.tasks.contains_key(&entry.name) {
            return Err(RegistryError::DuplicateTask(entry.name));
        }
        if let Some(&existing) = self.family_split.get(&entry.world_family)
            && existing != entry.split
        {
            return Err(RegistryError::SplitLeakage {
                world_family: entry.world_family,
                existing,
                attempted: entry.split,
            });
        }
        self.family_split
            .insert(entry.world_family.clone(), entry.split);
        self.tasks.insert(entry.name.clone(), entry);
        Ok(())
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&RegisteredTask> {
        self.tasks.get(name)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.tasks.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }
}

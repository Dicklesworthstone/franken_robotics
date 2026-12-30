#![deny(unsafe_code)]

//! Open-question register (`registries/open.toml`, schema `frob.open/1`),
//! ten loader rules (the tenth is the owner-input calendar of [`owner_input`]),
//! append-only `registries/open.lock` (`frob.open.lock/1`),
//! default-ADR writer (`docs/adr/templates/open-default.md`), `due(Mn)` query,
//! all-defaults product report (`K41-16`, `K41-17`), deterministic Markdown printout
//! (`docs/delivery/open-questions.md`), and CLI driver for `--example open_questions`
//! (`N41-03`, §42.1–§42.4).
//!
//! Determinism class D0; zero `unsafe`; library functions print nothing (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use frob_core::canon::{CanonError, Canonical, Value as CanonValue, to_canonical};
use frob_core::registry::toml::{self, Fields, Table, Value};
use frob_core::testkit::registry as testkit_registry;

use crate::exit::owner_input::{self, OwnerInputRow};
use crate::gates_v0::{GatePartStatus, GateRegistry};
use crate::identifiers::SubsystemsRegistry;
use crate::pilots::{self, PilotStatus};
use crate::reasons::HarnessReason;

/// Workspace-relative path of the open-question register.
pub const OPEN_PATH: &str = "registries/open.toml";

/// Expected top-level schema identifier for `registries/open.toml`.
pub const OPEN_SCHEMA: &str = "frob.open/1";

/// Workspace-relative path of the append-only decision-digest lock file (rule 9).
pub const OPEN_LOCK_PATH: &str = "registries/open.lock";

/// Expected top-level schema identifier for `registries/open.lock`.
pub const OPEN_LOCK_SCHEMA: &str = "frob.open.lock/1";

/// Workspace-relative path of the default-ADR Markdown template.
pub const OPEN_TEMPLATE_PATH: &str = "docs/adr/templates/open-default.md";

/// Workspace-relative path of the generated Markdown printout.
pub const OPEN_PRINTOUT_PATH: &str = "docs/delivery/open-questions.md";

/// Exact total row count required by completeness rule 8 (`K41-11`).
pub const EXPECTED_TOTAL_ROWS: usize = 161;

/// Exact subsystem + program table row count required by rule 8 (`141 + 6 = 147`, `K41-11`).
pub const EXPECTED_SUBSYSTEM_TABLE_ROWS: usize = 147;

/// Exact adopted row count required by rule 8 (`OPEN-GAUNT-2..8` + `OPEN-TENFOLD-3..9`, `K41-11`).
pub const EXPECTED_ADOPTED_ROWS: usize = 14;

/// All five `N41-REF` harness refusal reasons owned by the open-question loader.
pub const OPEN_LOAD_REASONS: &[HarnessReason] = &[
    HarnessReason::OpenRuleBroken,
    HarnessReason::OpenDefaultAddsClaim,
    HarnessReason::OpenClosedWithoutRecord,
    HarnessReason::OpenIdReused,
    HarnessReason::OpenNoDecisionBead,
];

/// Exact four rows settled at entry (`K41-13`, rule 8).
pub const SETTLED_AT_ENTRY: &[(&str, OpenStatus)] = &[
    ("OPEN-SKEL-1", OpenStatus::Closed),
    ("OPEN-AUGUR-6", OpenStatus::Closed),
    ("OPEN-SUITE-2", OpenStatus::Decided),
    ("OPEN-TETHER-1", OpenStatus::Decided),
];

/// Exact four rows whose defaults are confirmed by the gate register (`K41-14`, rule 8).
pub const CONFIRMED_BY_GATE_REGISTER: &[&str] =
    &["OPEN-NUM-3", "OPEN-PERF-1", "OPEN-REFLEX-2", "OPEN-ATEL-4"];

/// Adopted identifiers from §38 (Gauntlet) and §39 (ten-fold) (`K41-11`).
pub const ADOPTED_IDS: &[&str] = &[
    "OPEN-GAUNT-2",
    "OPEN-GAUNT-3",
    "OPEN-GAUNT-4",
    "OPEN-GAUNT-5",
    "OPEN-GAUNT-6",
    "OPEN-GAUNT-7",
    "OPEN-GAUNT-8",
    "OPEN-TENFOLD-3",
    "OPEN-TENFOLD-4",
    "OPEN-TENFOLD-5",
    "OPEN-TENFOLD-6",
    "OPEN-TENFOLD-7",
    "OPEN-TENFOLD-8",
    "OPEN-TENFOLD-9",
];

/// Required aliases resolving to `OPEN-PROG-2` (`K41-11`).
pub const PROG_2_REQUIRED_ALIASES: &[&str] = &["OPEN-TENFOLD-1", "OPEN-TENFOLD-2"];

/// Canonical fallback open-question subsystem/chapter codes when a miniature fixture
/// omits `registries/subsystems.toml`.
const BUILTIN_OPEN_CODES: &[&str] = &[
    "ARENA", "ATEL", "AUGUR", "AUTOPSY", "CHRON", "CORTEX", "FOUNDRY", "GAIT", "GAUNT", "GROUND",
    "HAB", "KIN", "LEMMA", "MARROW", "NEMESIS", "NUM", "PERF", "PHYLUM", "PROG", "REFLEX", "SAFE",
    "SENS", "SHIELD", "SINEW", "SKEL", "SPARK", "SUITE", "TENFOLD", "TETHER", "TRAC", "WM", "WS",
    "WSP",
];

/// Seven limits of the all-defaults product (§42.4, `K41-17`).
pub const ALL_DEFAULTS_SEVEN_LIMITS: &[&str] = &[
    "CPU-first studio with exploratory GPU results",
    "no family policy",
    "cheap rungs that only discard",
    "generic cards and assumed norms",
    "no Reality claim",
    "ten-fold ratio labelled self-adjudicated",
    "private repository",
];

/// Milestones that must still exit cleanly in the all-defaults state (§42.4).
pub const ALL_DEFAULTS_EXIT_MILESTONES: &[&str] = &["M0", "M1", "M2", "M3", "M4", "M5", "M7"];

/// Fixed due-order entry for the six questions that matter most (§42.4, `K41-16`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriorityQuestion {
    pub id: &'static str,
    pub due_when: &'static str,
    pub default_cost: &'static str,
}

/// Six questions that matter most, in due order (`K41-16`; fixed order, NOT sorted by `deadline`
/// because `OPEN-PROG-1` is placed last by its second asking before the M7 pin freeze).
pub const SIX_THAT_MATTER_IN_DUE_ORDER: &[PriorityQuestion] = &[
    PriorityQuestion {
        id: "OPEN-SPARK-1",
        due_when: "M0",
        default_cost: "GPU results are labelled exploratory; M2 exits in its no-GPU variant",
    },
    PriorityQuestion {
        id: "OPEN-SPARK-2",
        due_when: "M0",
        default_cost: "E0 machine envelope only; throughput, scaling, and campaign gates stay capped",
    },
    PriorityQuestion {
        id: "OPEN-PROG-4",
        due_when: "M1",
        default_cost: "rank-agreement experiment not run above E0; cheap rungs are uninformative",
    },
    PriorityQuestion {
        id: "OPEN-PROG-2",
        due_when: "M2",
        default_cost: "incumbent CPU engine in fresh-context session; ratios labelled self-adjudicated",
    },
    PriorityQuestion {
        id: "OPEN-CORTEX-1",
        due_when: "M3",
        default_cost: "no pretraining and no family policy; M4 exits with specialists and inheritance",
    },
    PriorityQuestion {
        id: "OPEN-PROG-1",
        due_when: "before the pins are frozen for M7",
        default_cost: "private repository; replication kit and frob-verify are the third-party artifacts",
    },
];

/// Embedded fallback copy of `docs/adr/templates/open-default.md`.
const EMBEDDED_DEFAULT_ADR_TEMPLATE: &str =
    include_str!("../../../../docs/adr/templates/open-default.md");

/// Milestone `M0` through `M8`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Milestone {
    M0,
    M1,
    M2,
    M3,
    M4,
    M5,
    M6,
    M7,
    M8,
}

impl Milestone {
    /// All nine milestones in order.
    pub const ALL: [Self; 9] = [
        Self::M0,
        Self::M1,
        Self::M2,
        Self::M3,
        Self::M4,
        Self::M5,
        Self::M6,
        Self::M7,
        Self::M8,
    ];

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "M0" => Some(Self::M0),
            "M1" => Some(Self::M1),
            "M2" => Some(Self::M2),
            "M3" => Some(Self::M3),
            "M4" => Some(Self::M4),
            "M5" => Some(Self::M5),
            "M6" => Some(Self::M6),
            "M7" => Some(Self::M7),
            "M8" => Some(Self::M8),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::M0 => "M0",
            Self::M1 => "M1",
            Self::M2 => "M2",
            Self::M3 => "M3",
            Self::M4 => "M4",
            Self::M5 => "M5",
            Self::M6 => "M6",
            Self::M7 => "M7",
            Self::M8 => "M8",
        }
    }

    /// Rule 3 (`K41-18`): a question is asked one milestone before its deadline;
    /// a deadline of `M0` is asked at `M0`.
    #[must_use]
    pub const fn asked_at_for_deadline(self) -> Self {
        match self {
            Self::M0 | Self::M1 => Self::M0,
            Self::M2 => Self::M1,
            Self::M3 => Self::M2,
            Self::M4 => Self::M3,
            Self::M5 => Self::M4,
            Self::M6 => Self::M5,
            Self::M7 => Self::M6,
            Self::M8 => Self::M7,
        }
    }
}

impl fmt::Display for Milestone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Closed set of fail-closed default effects (rule 2 / clause 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DefaultEffect {
    RemovesClaim,
    RemovesCapability,
    LabelsResult,
    Refuses,
    KeepsConservativeValue,
    None,
}

impl DefaultEffect {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "removes-claim" => Some(Self::RemovesClaim),
            "removes-capability" => Some(Self::RemovesCapability),
            "labels-result" => Some(Self::LabelsResult),
            "refuses" => Some(Self::Refuses),
            "keeps-conservative-value" => Some(Self::KeepsConservativeValue),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RemovesClaim => "removes-claim",
            Self::RemovesCapability => "removes-capability",
            Self::LabelsResult => "labels-result",
            Self::Refuses => "refuses",
            Self::KeepsConservativeValue => "keeps-conservative-value",
            Self::None => "none",
        }
    }
}

/// Decision evidence kind (`decided_by.kind`, rule 4 / clause 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DecidedByKind {
    Measurement,
    Gate,
    Pilot,
    Owner,
    Adr,
}

impl DecidedByKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "measurement" => Some(Self::Measurement),
            "gate" => Some(Self::Gate),
            "pilot" => Some(Self::Pilot),
            "owner" => Some(Self::Owner),
            "adr" => Some(Self::Adr),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Measurement => "measurement",
            Self::Gate => "gate",
            Self::Pilot => "pilot",
            Self::Owner => "owner",
            Self::Adr => "adr",
        }
    }

    /// True if rule 4 requires a recorded measurement/gate/pilot evidence artifact
    /// rather than an owner's ADR alone.
    #[must_use]
    pub const fn requires_evidence_record(self) -> bool {
        matches!(self, Self::Measurement | Self::Gate | Self::Pilot)
    }
}

/// `decided_by = { kind = "...", ref = "..." }` inline table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecidedBy {
    pub kind: DecidedByKind,
    pub reference: String,
}

/// Deadline field of an open question (rule 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Deadline {
    Milestone(Milestone),
    None,
    PerRow,
}

impl Deadline {
    pub fn parse(s: &str) -> Option<Self> {
        if s == "none" {
            return Some(Self::None);
        }
        if s == "per-row" {
            return Some(Self::PerRow);
        }
        Milestone::parse(s).map(Self::Milestone)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Milestone(m) => m.as_str(),
            Self::None => "none",
            Self::PerRow => "per-row",
        }
    }
}

/// Status of an open question row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OpenStatus {
    Open,
    Decided,
    Defaulted,
    Closed,
}

impl OpenStatus {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "open" => Some(Self::Open),
            "decided" => Some(Self::Decided),
            "defaulted" => Some(Self::Defaulted),
            "closed" => Some(Self::Closed),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Decided => "decided",
            Self::Defaulted => "defaulted",
            Self::Closed => "closed",
        }
    }
}

/// One `[[open]]` record in `registries/open.toml` (`frob.open/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenQuestionRow {
    pub id: String,
    pub question: String,
    pub owner: String,
    pub default: String,
    pub default_effect: DefaultEffect,
    pub decided_by: DecidedBy,
    pub blocks: Vec<String>,
    pub deadline: Deadline,
    pub asked_at: Option<Milestone>,
    pub note: String,
    pub tracked_by: String,
    pub decision_bead: String,
    pub pending_decision_bead: bool,
    pub status: OpenStatus,
    pub adr: String,
    pub decision_digest: String,
    pub aliases: Vec<String>,
    pub confirmed_by_gate_register: bool,
}

impl OpenQuestionRow {
    /// Extract the `<SUBSYS>` code from `OPEN-<SUBSYS>-<n>`.
    #[must_use]
    pub fn subsystem_code(&self) -> &str {
        self.id
            .strip_prefix("OPEN-")
            .and_then(|rest| rest.split_once('-'))
            .map_or("UNKNOWN", |(code, _)| code)
    }

    /// True if `blocks` is explicitly `["nothing"]` (case-insensitive).
    #[must_use]
    pub fn is_non_blocking(&self) -> bool {
        self.blocks.len() == 1 && self.blocks[0].eq_ignore_ascii_case("nothing")
    }

    /// True if this row is one of the 14 adopted rows from §38/§39.
    #[must_use]
    pub fn is_adopted(&self) -> bool {
        ADOPTED_IDS.contains(&self.id.as_str())
    }

    /// Effective `asked_at` milestone (rule 3: computed one milestone before `deadline`,
    /// `M0` for `M0`, `None` for `none` / `per-row`).
    #[must_use]
    pub fn effective_asked_at(&self) -> Option<Milestone> {
        match self.deadline {
            Deadline::Milestone(m) => Some(m.asked_at_for_deadline()),
            Deadline::None | Deadline::PerRow => None,
        }
    }

    /// Describe the capability or claim removed when this row is at its default.
    #[must_use]
    pub fn removed_capability(&self) -> String {
        if self.id == "OPEN-CORTEX-1" {
            return "family policies (no family-policy pretraining; M4 exits with specialists and inheritance)".to_owned();
        }
        if self.id == "OPEN-SPARK-1" {
            return "non-exploratory GPU Performance/Parity claims (M2 exits in its no-GPU variant)"
                .to_owned();
        }
        if self.id == "OPEN-SPARK-2" {
            return "above-E0 compute envelope for throughput, scaling, and training campaigns"
                .to_owned();
        }
        if self.id == "OPEN-PROG-4" {
            return "rank-agreement screening selection/discard (cheap rungs stay uninformative)"
                .to_owned();
        }
        if self.id == "OPEN-PROG-2" {
            return "independent external adjudication (ten-fold ratios labelled self-adjudicated)"
                .to_owned();
        }
        if self.id == "OPEN-PROG-1" {
            return "public repository independent confirmation (repository remains private)"
                .to_owned();
        }
        if self.id == "OPEN-GAUNT-1" || self.id == "OPEN-GROUND-2" {
            return "Reality claims (reality: no-claim)".to_owned();
        }
        let blocks_str = if self.is_non_blocking() {
            "none".to_owned()
        } else {
            self.blocks.join(", ")
        };
        format!(
            "{} ({}; blocks: {blocks_str})",
            self.default,
            self.default_effect.as_str()
        )
    }

    /// Describe the label that results must carry when this row is at its default.
    #[must_use]
    pub fn result_label(&self) -> String {
        let lower = self.default.to_ascii_lowercase();
        if self.id == "OPEN-CORTEX-1" || lower.contains("no pretraining") {
            return "no-family-policy (specialists-only)".to_owned();
        }
        if lower.contains("exploratory") {
            return "exploratory".to_owned();
        }
        if lower.contains("self-adjudicated") {
            return "self-adjudicated".to_owned();
        }
        if lower.contains("no-claim") {
            return "reality: no-claim".to_owned();
        }
        if lower.contains("uninformative") {
            return "uninformative".to_owned();
        }
        if lower.contains("assumed") {
            return "assumed (Estimated)".to_owned();
        }
        if lower.contains("synthetic") {
            return "synthetic".to_owned();
        }
        // A default that writes its label in back quotes: "labelled `check: same-family`".
        if let Some((_, after)) = self.default.split_once("label")
            && let Some(quoted) = after.split('`').nth(1)
        {
            return quoted.to_owned();
        }
        format!("defaulted:{} ({})", self.id, self.default_effect.as_str())
    }
}

/// Default subsystem lead when a chapter names no explicit owner (clause 5 / rule 6).
#[must_use]
pub fn default_subsystem_lead(code: &str) -> &'static str {
    match code {
        "LEMMA" => "Lemma lead",
        "MARROW" => "Marrow lead",
        "SKEL" => "Skeleton lead",
        "SINEW" => "Sinew lead",
        "KIN" => "Kinesis lead",
        "PHYLUM" => "Phylum lead",
        "TRAC" => "Traction lead",
        "HAB" => "Habitat lead",
        "SENS" => "Sensorium lead",
        "SPARK" => "Spark lead",
        "REFLEX" | "GAIT" | "SHIELD" => "Reflex lead",
        "CORTEX" | "WSP" | "WM" => "Cortex lead",
        "ARENA" => "Arena lead",
        "AUGUR" => "Augur lead",
        "NEMESIS" => "Nemesis lead",
        "AUTOPSY" => "Autopsy lead",
        "ATEL" => "Atelier lead",
        "CHRON" => "Chronicle lead",
        "GROUND" => "Ground lead",
        "FOUNDRY" => "Foundry lead",
        "TETHER" => "Tether lead",
        "GAUNT" | "TENFOLD" => "Gauntlet lead",
        "SUITE" => "Suite lead",
        "WS" => "Build lead",
        "NUM" => "Spark lead",
        "PERF" => "Performance lead",
        "SAFE" | "PROG" => "Owner",
        _ => "Project lead",
    }
}

/// Typed load or validation error naming the row and `N41-REF` harness reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenLoadError {
    pub file: String,
    pub row: Option<String>,
    pub rule: u8,
    pub reason: HarnessReason,
    pub message: String,
}

impl OpenLoadError {
    #[must_use]
    pub fn new(
        file: impl Into<String>,
        row: Option<&str>,
        rule: u8,
        reason: HarnessReason,
        message: impl Into<String>,
    ) -> Self {
        Self {
            file: file.into(),
            row: row.map(str::to_owned),
            rule,
            reason,
            message: message.into(),
        }
    }
}

impl fmt::Display for OpenLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.row {
            Some(r) => write!(
                f,
                "{} [{}] (rule {}): row `{r}`: {}",
                self.file,
                self.reason.as_str(),
                self.rule,
                self.message
            ),
            None => write!(
                f,
                "{} [{}] (rule {}): {}",
                self.file,
                self.reason.as_str(),
                self.rule,
                self.message
            ),
        }
    }
}

impl std::error::Error for OpenLoadError {}

/// Loaded and validated open-question register (`frob.open/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenRegister {
    pub rows: Vec<OpenQuestionRow>,
    /// Map from alias ID -> canonical primary row ID.
    pub alias_to_id: BTreeMap<String, String>,
    /// Map from canonical primary row ID -> index in `rows`.
    pub id_to_index: BTreeMap<String, usize>,
    /// The owner-input calendar (`[[owner_input]]`, `N40-35`).
    pub owner_input: Vec<OwnerInputRow>,
}

impl OpenRegister {
    /// Resolve either a primary `OPEN-<CODE>-<n>` ID or a registered alias to its unique row.
    #[must_use]
    pub fn resolve(&self, id_or_alias: &str) -> Option<&OpenQuestionRow> {
        if let Some(&idx) = self.id_to_index.get(id_or_alias) {
            return self.rows.get(idx);
        }
        let target = self.alias_to_id.get(id_or_alias)?;
        let &idx = self.id_to_index.get(target)?;
        self.rows.get(idx)
    }

    /// Mutable lookup by canonical ID or alias.
    pub fn resolve_mut(&mut self, id_or_alias: &str) -> Option<&mut OpenQuestionRow> {
        let idx = if let Some(&i) = self.id_to_index.get(id_or_alias) {
            i
        } else {
            let target = self.alias_to_id.get(id_or_alias)?;
            *self.id_to_index.get(target)?
        };
        self.rows.get_mut(idx)
    }
}

/// One append-only `(id, decision_digest)` entry in `registries/open.lock` (rule 9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenLockEntry {
    pub id: String,
    pub decision_digest: String,
}

/// Parsed `registries/open.lock` (`frob.open.lock/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenLock {
    pub entries: BTreeMap<String, String>,
}

impl OpenLock {
    /// Load `registries/open.lock` under `root`; returns empty lock if file does not exist.
    pub fn load_optional(root: &Path) -> Result<Self, OpenLoadError> {
        let path = root.join(OPEN_LOCK_PATH);
        if !path.is_file() {
            return Ok(Self::default());
        }
        let bytes = fs::read(&path).map_err(|e| {
            OpenLoadError::new(
                OPEN_LOCK_PATH,
                None,
                9,
                HarnessReason::OpenRuleBroken,
                format!("read failed: {e}"),
            )
        })?;
        Self::parse_bytes(&bytes, OPEN_LOCK_PATH)
    }

    /// Parse `frob.open.lock/1` TOML bytes.
    pub fn parse_bytes(bytes: &[u8], file: &str) -> Result<Self, OpenLoadError> {
        let root = toml::parse(bytes).map_err(|e| {
            OpenLoadError::new(file, None, 9, HarnessReason::OpenRuleBroken, e.to_string())
        })?;
        let mut top = Fields::new(root, "open_lock");
        let schema = top.require_str("schema").map_err(|e| {
            OpenLoadError::new(file, None, 9, HarnessReason::OpenRuleBroken, e.to_string())
        })?;
        if schema != OPEN_LOCK_SCHEMA {
            return Err(top.fail(OpenLoadError::new(
                file,
                None,
                9,
                HarnessReason::OpenRuleBroken,
                format!("expected schema `{OPEN_LOCK_SCHEMA}`, got `{schema}`"),
            )));
        }
        let raw_entries = top
            .opt_array("entry")
            .map_err(|e| {
                OpenLoadError::new(file, None, 9, HarnessReason::OpenRuleBroken, e.to_string())
            })?
            .unwrap_or_default();
        top.finish().map_err(|e| {
            OpenLoadError::new(file, None, 9, HarnessReason::OpenRuleBroken, e.to_string())
        })?;

        let mut entries = BTreeMap::new();
        for item in raw_entries {
            let tbl = match item.value {
                Value::Table(t) => t,
                other => {
                    return Err(OpenLoadError::new(
                        file,
                        None,
                        9,
                        HarnessReason::OpenRuleBroken,
                        format!("expected [[entry]] table, found {}", other.type_name()),
                    ));
                }
            };
            let mut f = Fields::new(tbl, "entry");
            let id = f.require_str("id").map_err(|e| {
                OpenLoadError::new(file, None, 9, HarnessReason::OpenRuleBroken, e.to_string())
            })?;
            let digest = f.require_str("decision_digest").map_err(|e| {
                OpenLoadError::new(
                    file,
                    Some(&id),
                    9,
                    HarnessReason::OpenRuleBroken,
                    e.to_string(),
                )
            })?;
            f.finish().map_err(|e| {
                OpenLoadError::new(
                    file,
                    Some(&id),
                    9,
                    HarnessReason::OpenRuleBroken,
                    e.to_string(),
                )
            })?;
            if !is_blake3_lower_hex(&digest) {
                return Err(OpenLoadError::new(
                    file,
                    Some(&id),
                    9,
                    HarnessReason::OpenRuleBroken,
                    format!(
                        "locked decision_digest `{digest}` must be 64 lowercase hex characters"
                    ),
                ));
            }
            if let Some(prev) = entries.insert(id.clone(), digest.clone()) {
                return Err(OpenLoadError::new(
                    file,
                    Some(&id),
                    9,
                    HarnessReason::OpenRuleBroken,
                    format!(
                        "duplicate open.lock entry for `{id}` (previous `{prev}`, duplicate `{digest}`)"
                    ),
                ));
            }
        }
        Ok(Self { entries })
    }
}

/// Loader configuration options.
#[derive(Debug, Clone)]
pub struct LoadOptions {
    /// Enforce rule 4 against `registries/gates.toml`, `pilots.toml`, `docs/adr/`, and receipts.
    pub verify_records: bool,
    /// Enforce rule 7 against tracker export (`.beads/issues.jsonl` or `tracker_beads.txt`).
    pub verify_decision_beads: bool,
    /// Enforce rule 9 against `registries/open.lock`.
    pub verify_lock: bool,
    /// Current milestone exit being evaluated; when `>= row.asked_at`, a row with
    /// `pending_decision_bead = true` fails rule 7.
    pub current_milestone: Option<Milestone>,
    /// Optional previous register snapshot to detect reopening/reusing retired tombstones (rule 5).
    pub previous: Option<OpenRegister>,
}

impl Default for LoadOptions {
    fn default() -> Self {
        Self {
            verify_records: true,
            verify_decision_beads: true,
            verify_lock: true,
            current_milestone: None,
            previous: None,
        }
    }
}

/// Locate workspace root, honoring `FROB_OPEN_ROOT`, `FROB_REGISTRY_ROOT`, and
/// `FROB_CONFORMANCE_ROOT` before falling back to `frob_core::testkit::registry::root()`.
#[must_use]
pub fn workspace_root() -> PathBuf {
    for var in [
        "FROB_OPEN_ROOT",
        "FROB_REGISTRY_ROOT",
        "FROB_CONFORMANCE_ROOT",
    ] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    testkit_registry::root().expect("locate workspace root via franken-stack.lock")
}

/// Load and validate `registries/open.toml` under `root` (rules 1..7, 9 and 10; rule 8 is checked
/// explicitly via [`check_complete`]).
pub fn load_register(root: &Path) -> Result<OpenRegister, OpenLoadError> {
    load_register_with_options(root, &LoadOptions::default())
}

/// Load and validate `registries/open.toml` under `root` with explicit [`LoadOptions`].
pub fn load_register_with_options(
    root: &Path,
    opts: &LoadOptions,
) -> Result<OpenRegister, OpenLoadError> {
    let path = root.join(OPEN_PATH);
    let bytes = fs::read(&path).map_err(|e| {
        OpenLoadError::new(
            OPEN_PATH,
            None,
            1,
            HarnessReason::OpenRuleBroken,
            format!("read failed: {e}"),
        )
    })?;
    parse_and_validate_bytes(&bytes, OPEN_PATH, Some(root), opts)
}

/// Parse and validate `frob.open/1` TOML bytes against rules 1..7, 9 and 10.
pub fn parse_and_validate_bytes(
    bytes: &[u8],
    file: &str,
    root: Option<&Path>,
    opts: &LoadOptions,
) -> Result<OpenRegister, OpenLoadError> {
    let root_tbl = toml::parse(bytes).map_err(|e| {
        OpenLoadError::new(file, None, 1, HarnessReason::OpenRuleBroken, e.to_string())
    })?;
    let mut top = Fields::new(root_tbl, "open_register");
    let schema = top.require_str("schema").map_err(|e| {
        OpenLoadError::new(file, None, 1, HarnessReason::OpenRuleBroken, e.to_string())
    })?;
    if schema != OPEN_SCHEMA {
        return Err(top.fail(OpenLoadError::new(
            file,
            None,
            1,
            HarnessReason::OpenRuleBroken,
            format!("expected schema `{OPEN_SCHEMA}`, got `{schema}`"),
        )));
    }
    let raw_rows = top
        .opt_array("open")
        .map_err(|e| {
            OpenLoadError::new(file, None, 1, HarnessReason::OpenRuleBroken, e.to_string())
        })?
        .unwrap_or_default();
    let raw_calendar = top
        .opt_array("owner_input")
        .map_err(|e| {
            OpenLoadError::new(file, None, 1, HarnessReason::OpenRuleBroken, e.to_string())
        })?
        .unwrap_or_default();
    top.finish().map_err(|e| {
        OpenLoadError::new(file, None, 1, HarnessReason::OpenRuleBroken, e.to_string())
    })?;
    let owner_input = owner_input::parse_rows(raw_calendar, file)?;

    let valid_codes = load_valid_open_codes(root);
    let tracker_beads = if opts.verify_decision_beads {
        root.and_then(load_tracker_bead_keys)
    } else {
        None
    };
    let lock = if opts.verify_lock {
        match root {
            Some(r) => OpenLock::load_optional(r)?,
            None => OpenLock::default(),
        }
    } else {
        OpenLock::default()
    };

    let mut rows = Vec::with_capacity(raw_rows.len());
    let mut id_to_index: BTreeMap<String, usize> = BTreeMap::new();
    let mut alias_to_id: BTreeMap<String, String> = BTreeMap::new();

    for (pos, item) in raw_rows.into_iter().enumerate() {
        let tbl = match item.value {
            Value::Table(t) => t,
            other => {
                return Err(OpenLoadError::new(
                    file,
                    None,
                    1,
                    HarnessReason::OpenRuleBroken,
                    format!("open[{pos}]: expected table, found {}", other.type_name()),
                ));
            }
        };
        let row = parse_row(tbl, file, pos, &valid_codes)?;

        // Rule 5: duplicate primary identifier (including reusing a closed/decided tombstone).
        if let Some(&prev_idx) = id_to_index.get(&row.id) {
            let prev: &OpenQuestionRow = &rows[prev_idx];
            return Err(OpenLoadError::new(
                file,
                Some(&row.id),
                5,
                HarnessReason::OpenIdReused,
                format!(
                    "identifier `{}` is already used (previous status `{}`): closed/decided identifiers are tombstoned and never reused",
                    row.id,
                    prev.status.as_str()
                ),
            ));
        }
        if let Some(target) = alias_to_id.get(&row.id) {
            return Err(OpenLoadError::new(
                file,
                Some(&row.id),
                5,
                HarnessReason::OpenIdReused,
                format!("identifier `{}` collides with alias of `{target}`", row.id),
            ));
        }

        // Check previous snapshot immutability if provided:
        // 1) Tombstoned (`closed`/`decided`) identifiers cannot be reopened or reused (rule 5).
        // 2) A row's fail-closed default cannot change without a recorded ADR (N41-OPEN2, rule 4).
        if let Some(prev_reg) = &opts.previous
            && let Some(prev_row) = prev_reg.resolve(&row.id)
        {
            if matches!(prev_row.status, OpenStatus::Closed | OpenStatus::Decided)
                && (row.status == OpenStatus::Open || row.question != prev_row.question)
            {
                return Err(OpenLoadError::new(
                    file,
                    Some(&row.id),
                    5,
                    HarnessReason::OpenIdReused,
                    format!(
                        "closed/decided identifier `{}` cannot be reopened or reused for a different question",
                        row.id
                    ),
                ));
            }
            if row.default != prev_row.default {
                if row.adr.trim().is_empty() || row.adr == prev_row.adr {
                    return Err(OpenLoadError::new(
                        file,
                        Some(&row.id),
                        4,
                        HarnessReason::OpenClosedWithoutRecord,
                        format!(
                            "default for `{}` changed without recording a new ADR (`{}` -> `{}`)",
                            row.id, prev_row.default, row.default
                        ),
                    ));
                }
                if opts.verify_records
                    && let Some(r) = root
                    && resolve_adr_file(r, &row.adr).is_none()
                {
                    return Err(OpenLoadError::new(
                        file,
                        Some(&row.id),
                        4,
                        HarnessReason::OpenClosedWithoutRecord,
                        format!(
                            "default for `{}` changed but ADR `{}` does not exist under workspace root",
                            row.id, row.adr
                        ),
                    ));
                }
            }
        }

        // Rule 5: aliases resolve to exactly one row and never collide with primary IDs.
        for alias in &row.aliases {
            validate_open_id_format(alias, &valid_codes, file, Some(&row.id))?;
            if alias == &row.id || id_to_index.contains_key(alias) {
                return Err(OpenLoadError::new(
                    file,
                    Some(&row.id),
                    5,
                    HarnessReason::OpenIdReused,
                    format!("alias `{alias}` collides with an existing primary identifier"),
                ));
            }
            if let Some(existing_target) = alias_to_id.insert(alias.clone(), row.id.clone()) {
                return Err(OpenLoadError::new(
                    file,
                    Some(&row.id),
                    5,
                    HarnessReason::OpenIdReused,
                    format!(
                        "alias `{alias}` resolves to multiple rows (`{existing_target}` and `{}`)",
                        row.id
                    ),
                ));
            }
        }

        // Rule 4: evidence-decided rows require their record; owner rows close via owner ADR.
        if opts.verify_records {
            validate_rule_4_evidence(&row, file, root)?;
        }

        // Rule 7: decision_bead linkage and pending_decision_bead deadline check.
        validate_rule_7_decision_bead(
            &row,
            file,
            tracker_beads.as_ref(),
            opts.verify_decision_beads,
            opts.current_milestone,
        )?;

        // Rule 9: write-once decision_digest checked against registries/open.lock.
        validate_rule_9_digest(&row, file, &lock)?;

        let idx = rows.len();
        id_to_index.insert(row.id.clone(), idx);
        rows.push(row);
    }

    // Cross-question invariant (N41-OPEN2, N41-OPEN3): when both OPEN-PHYLUM-1 and
    // OPEN-SPARK-3 are present, their recorded bucket sets `{...}` must match exactly.
    if let (Some(&phylum_idx), Some(&spark_idx)) = (
        id_to_index.get("OPEN-PHYLUM-1"),
        id_to_index.get("OPEN-SPARK-3"),
    ) {
        let phylum_buckets = extract_bucket_set(&rows[phylum_idx].default);
        let spark_buckets = extract_bucket_set(&rows[spark_idx].default);
        if phylum_buckets.is_none() || phylum_buckets != spark_buckets {
            return Err(OpenLoadError::new(
                file,
                Some("OPEN-PHYLUM-1"),
                1,
                HarnessReason::OpenRuleBroken,
                format!(
                    "bucket set mismatch between OPEN-PHYLUM-1 ({phylum_buckets:?}) and OPEN-SPARK-3 ({spark_buckets:?})"
                ),
            ));
        }
    }

    let reg = OpenRegister {
        rows,
        alias_to_id,
        id_to_index,
        owner_input,
    };
    // Rule 10: the calendar names existing questions and lists every open one of the owner in time.
    owner_input::validate_calendar(&reg, file)?;
    Ok(reg)
}

/// Extract the first brace-delimited positive integer bucket set `{n1, n2, ...}` from a
/// question's `default` text (used by the `OPEN-PHYLUM-1` / `OPEN-SPARK-3` cross-check).
#[must_use]
pub fn extract_bucket_set(text: &str) -> Option<Vec<u32>> {
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('}') else {
            break;
        };
        let inside = &after_open[..close];
        let mut nums = Vec::new();
        let mut ok = true;
        for part in inside.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                ok = false;
                break;
            }
            match trimmed.parse::<u32>() {
                Ok(v) if v > 0 => nums.push(v),
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok && !nums.is_empty() {
            return Some(nums);
        }
        rest = &after_open[close + 1..];
    }
    None
}

fn parse_row(
    tbl: Table,
    file: &str,
    pos: usize,
    valid_codes: &BTreeSet<String>,
) -> Result<OpenQuestionRow, OpenLoadError> {
    let mut f = Fields::new(tbl, "open");
    let id = f.require_str("id").map_err(|e| {
        OpenLoadError::new(
            file,
            None,
            1,
            HarnessReason::OpenRuleBroken,
            format!("open[{pos}]: {e}"),
        )
    })?;
    let row_err = |rule: u8, reason: HarnessReason, msg: String| {
        OpenLoadError::new(file, Some(&id), rule, reason, msg)
    };

    // Rule 6: identifier format `OPEN-<SUBSYS>-<n>`.
    if let Err(err) = validate_open_id_format(&id, valid_codes, file, Some(&id)) {
        return Err(f.fail(err));
    }

    let question = f
        .require_str("question")
        .map_err(|e| row_err(1, HarnessReason::OpenRuleBroken, e.to_string()))?;
    let owner_raw = f
        .opt_str("owner")
        .map_err(|e| row_err(1, HarnessReason::OpenRuleBroken, e.to_string()))?;
    let default = f
        .require_str("default")
        .map_err(|e| row_err(1, HarnessReason::OpenRuleBroken, e.to_string()))?;
    let default_effect_raw = f
        .require_str("default_effect")
        .map_err(|e| row_err(2, HarnessReason::OpenDefaultAddsClaim, e.to_string()))?;
    let decided_by_tbl = f
        .require_table("decided_by")
        .map_err(|e| row_err(1, HarnessReason::OpenRuleBroken, e.to_string()))?;
    let blocks_raw = f
        .require_array("blocks")
        .map_err(|e| row_err(1, HarnessReason::OpenRuleBroken, e.to_string()))?;
    let deadline_raw = f
        .require_str("deadline")
        .map_err(|e| row_err(1, HarnessReason::OpenRuleBroken, e.to_string()))?;
    let asked_at_raw = f
        .opt_str("asked_at")
        .map_err(|e| row_err(3, HarnessReason::OpenRuleBroken, e.to_string()))?;
    let note = f
        .opt_str("note")
        .map_err(|e| row_err(3, HarnessReason::OpenRuleBroken, e.to_string()))?
        .unwrap_or_default();
    let tracked_by = f
        .opt_str("tracked_by")
        .map_err(|e| row_err(3, HarnessReason::OpenRuleBroken, e.to_string()))?
        .unwrap_or_default();
    let decision_bead = f
        .opt_str("decision_bead")
        .map_err(|e| row_err(7, HarnessReason::OpenNoDecisionBead, e.to_string()))?
        .unwrap_or_default();
    let pending_decision_bead = f
        .opt_bool("pending_decision_bead")
        .map_err(|e| row_err(7, HarnessReason::OpenNoDecisionBead, e.to_string()))?
        .unwrap_or(false);
    let status_raw = f
        .require_str("status")
        .map_err(|e| row_err(1, HarnessReason::OpenRuleBroken, e.to_string()))?;
    let adr = f
        .opt_str("adr")
        .map_err(|e| row_err(4, HarnessReason::OpenClosedWithoutRecord, e.to_string()))?
        .unwrap_or_default();
    let decision_digest = f
        .opt_str("decision_digest")
        .map_err(|e| row_err(9, HarnessReason::OpenRuleBroken, e.to_string()))?
        .unwrap_or_default();
    let aliases_raw = f
        .opt_array("aliases")
        .map_err(|e| row_err(5, HarnessReason::OpenIdReused, e.to_string()))?
        .unwrap_or_default();
    let confirmed_by_gate_register = f
        .opt_bool("confirmed_by_gate_register")
        .map_err(|e| row_err(8, HarnessReason::OpenRuleBroken, e.to_string()))?
        .unwrap_or(false);
    f.finish()
        .map_err(|e| row_err(1, HarnessReason::OpenRuleBroken, e.to_string()))?;

    // Parse decided_by inline table.
    let mut dbf = Fields::new(decided_by_tbl, "decided_by");
    let kind_raw = dbf
        .require_str("kind")
        .map_err(|e| row_err(1, HarnessReason::OpenRuleBroken, e.to_string()))?;
    let reference = dbf
        .require_str("ref")
        .map_err(|e| row_err(1, HarnessReason::OpenRuleBroken, e.to_string()))?;
    dbf.finish()
        .map_err(|e| row_err(1, HarnessReason::OpenRuleBroken, e.to_string()))?;

    let decided_by_kind = DecidedByKind::parse(&kind_raw).ok_or_else(|| {
        row_err(
            1,
            HarnessReason::OpenRuleBroken,
            format!(
                "unknown decided_by.kind `{kind_raw}` (expected measurement | gate | pilot | owner | adr)"
            ),
        )
    })?;

    // Rule 1: non-empty question, owner, default, decided_by.ref, blocks, deadline.
    if question.trim().is_empty() {
        return Err(row_err(
            1,
            HarnessReason::OpenRuleBroken,
            "question must be non-empty".to_owned(),
        ));
    }
    let owner = match owner_raw {
        Some(s) if !s.trim().is_empty() => s,
        Some(_) => {
            return Err(row_err(
                1,
                HarnessReason::OpenRuleBroken,
                "owner must be non-empty".to_owned(),
            ));
        }
        None => {
            // Clause 5 / rule 6: omitted owner defaults to the subsystem lead.
            let code = id
                .strip_prefix("OPEN-")
                .and_then(|r| r.split_once('-'))
                .map_or("", |(c, _)| c);
            default_subsystem_lead(code).to_owned()
        }
    };
    if default.trim().is_empty() {
        return Err(row_err(
            1,
            HarnessReason::OpenRuleBroken,
            "default must be non-empty".to_owned(),
        ));
    }
    if reference.trim().is_empty() {
        return Err(row_err(
            1,
            HarnessReason::OpenRuleBroken,
            "decided_by.ref must be non-empty".to_owned(),
        ));
    }

    let mut blocks = Vec::with_capacity(blocks_raw.len());
    for sp in blocks_raw {
        match sp.value {
            Value::Str(s) if !s.trim().is_empty() => blocks.push(s),
            Value::Str(_) => {
                return Err(row_err(
                    1,
                    HarnessReason::OpenRuleBroken,
                    "blocks entries must be non-empty strings".to_owned(),
                ));
            }
            other => {
                return Err(row_err(
                    1,
                    HarnessReason::OpenRuleBroken,
                    format!("blocks must contain strings, found {}", other.type_name()),
                ));
            }
        }
    }
    if blocks.is_empty() {
        return Err(row_err(
            1,
            HarnessReason::OpenRuleBroken,
            "blocks must be non-empty (use [\"nothing\"] if non-blocking)".to_owned(),
        ));
    }

    let mut aliases = Vec::with_capacity(aliases_raw.len());
    for sp in aliases_raw {
        match sp.value {
            Value::Str(s) if !s.trim().is_empty() => aliases.push(s),
            other => {
                return Err(row_err(
                    5,
                    HarnessReason::OpenIdReused,
                    format!(
                        "aliases must contain non-empty strings, found {}",
                        other.type_name()
                    ),
                ));
            }
        }
    }

    let status = OpenStatus::parse(&status_raw).ok_or_else(|| {
        row_err(
            1,
            HarnessReason::OpenRuleBroken,
            format!("unknown status `{status_raw}` (expected open | decided | defaulted | closed)"),
        )
    })?;

    // Rule 2: default_effect must be in the closed fail-closed set, and default text must not add a claim.
    let default_effect = DefaultEffect::parse(&default_effect_raw).ok_or_else(|| {
        row_err(
            2,
            HarnessReason::OpenDefaultAddsClaim,
            format!(
                "default_effect `{default_effect_raw}` is not in the closed fail-closed set (removes-claim | removes-capability | labels-result | refuses | keeps-conservative-value | none); a default must never add a claim or capability"
            ),
        )
    })?;
    if default_text_adds_claim(&default) {
        return Err(row_err(
            2,
            HarnessReason::OpenDefaultAddsClaim,
            format!(
                "default text `{default}` adds a claim or capability instead of failing closed"
            ),
        ));
    }

    // Rule 3: deadline grammar (`M0`..`M8` | `none` | `per-row`) and `asked_at`.
    let deadline = Deadline::parse(&deadline_raw).ok_or_else(|| {
        row_err(
            3,
            HarnessReason::OpenRuleBroken,
            format!(
                "invalid deadline `{deadline_raw}` (expected M0..M8, `none`, or `per-row`; move commentary to `note`)"
            ),
        )
    })?;

    let is_non_blocking = blocks.len() == 1 && blocks[0].eq_ignore_ascii_case("nothing");
    let asked_at = match deadline {
        Deadline::Milestone(m) => {
            let expected = m.asked_at_for_deadline();
            match asked_at_raw.as_deref() {
                None | Some("") => Some(expected),
                Some(raw) => {
                    let parsed = Milestone::parse(raw).ok_or_else(|| {
                        row_err(
                            3,
                            HarnessReason::OpenRuleBroken,
                            format!("invalid asked_at `{raw}` (expected `{expected}`)"),
                        )
                    })?;
                    if parsed != expected {
                        return Err(row_err(
                            3,
                            HarnessReason::OpenRuleBroken,
                            format!(
                                "deadline `{m}` requires asked_at `{expected}`, got `{parsed}`"
                            ),
                        ));
                    }
                    Some(parsed)
                }
            }
        }
        Deadline::None => {
            if !is_non_blocking && status != OpenStatus::Closed {
                return Err(row_err(
                    3,
                    HarnessReason::OpenRuleBroken,
                    "deadline `none` is allowed only when `blocks` is [\"nothing\"] or status is `closed`"
                        .to_owned(),
                ));
            }
            if matches!(asked_at_raw.as_deref(), Some(s) if !s.trim().is_empty()) {
                return Err(row_err(
                    3,
                    HarnessReason::OpenRuleBroken,
                    "a row with deadline `none` must have an empty `asked_at`".to_owned(),
                ));
            }
            None
        }
        Deadline::PerRow => {
            if tracked_by.trim().is_empty() {
                return Err(row_err(
                    3,
                    HarnessReason::OpenRuleBroken,
                    "a `per-row` question must name its registry query in `tracked_by`".to_owned(),
                ));
            }
            if matches!(asked_at_raw.as_deref(), Some(s) if !s.trim().is_empty()) {
                return Err(row_err(
                    3,
                    HarnessReason::OpenRuleBroken,
                    "a `per-row` question must have an empty `asked_at`".to_owned(),
                ));
            }
            None
        }
    };

    Ok(OpenQuestionRow {
        id,
        question,
        owner,
        default,
        default_effect,
        decided_by: DecidedBy {
            kind: decided_by_kind,
            reference,
        },
        blocks,
        deadline,
        asked_at,
        note,
        tracked_by,
        decision_bead,
        pending_decision_bead,
        status,
        adr,
        decision_digest,
        aliases,
        confirmed_by_gate_register,
    })
}

fn default_text_adds_claim(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("assume the catalogue price")
        || lower.contains("assume catalogue price")
        || lower.contains("assume the catalog price")
    {
        return !lower.contains("refuse") && !lower.contains("advisory");
    }
    false
}

fn validate_open_id_format(
    id: &str,
    valid_codes: &BTreeSet<String>,
    file: &str,
    row_id: Option<&str>,
) -> Result<(), OpenLoadError> {
    let Some(rest) = id.strip_prefix("OPEN-") else {
        return Err(OpenLoadError::new(
            file,
            row_id,
            6,
            HarnessReason::OpenRuleBroken,
            format!("identifier `{id}` must match OPEN-<SUBSYS>-<n>"),
        ));
    };
    let Some((code, num)) = rest.split_once('-') else {
        return Err(OpenLoadError::new(
            file,
            row_id,
            6,
            HarnessReason::OpenRuleBroken,
            format!("identifier `{id}` must match OPEN-<SUBSYS>-<n>"),
        ));
    };
    if code.is_empty()
        || !code.bytes().all(|b| b.is_ascii_uppercase())
        || !valid_codes.contains(code)
    {
        return Err(OpenLoadError::new(
            file,
            row_id,
            6,
            HarnessReason::OpenRuleBroken,
            format!(
                "subsystem code `{code}` in `{id}` is not in the registered open-question subsystem list"
            ),
        ));
    }
    if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) || num == "0" {
        return Err(OpenLoadError::new(
            file,
            row_id,
            6,
            HarnessReason::OpenRuleBroken,
            format!("numeric suffix `{num}` in `{id}` must be a positive decimal integer"),
        ));
    }
    Ok(())
}

fn load_valid_open_codes(root: Option<&Path>) -> BTreeSet<String> {
    if let Some(r) = root
        && let Ok(subs) = SubsystemsRegistry::load(r)
    {
        return subs.open_question_codes();
    }
    BUILTIN_OPEN_CODES.iter().map(|&s| s.to_owned()).collect()
}

fn resolve_adr_file(root: &Path, adr: &str) -> Option<PathBuf> {
    let trimmed = adr.trim();
    if trimmed.is_empty() {
        return None;
    }
    let direct = root.join(trimmed);
    if direct.is_file() {
        return Some(direct);
    }
    let in_adr = root.join("docs/adr").join(trimmed);
    if in_adr.is_file() {
        return Some(in_adr);
    }
    if !trimmed.ends_with(".md") {
        let with_md = root.join("docs/adr").join(format!("{trimmed}.md"));
        if with_md.is_file() {
            return Some(with_md);
        }
    }
    None
}

fn validate_rule_4_evidence(
    row: &OpenQuestionRow,
    file: &str,
    root: Option<&Path>,
) -> Result<(), OpenLoadError> {
    let err = |msg: String| {
        OpenLoadError::new(
            file,
            Some(&row.id),
            4,
            HarnessReason::OpenClosedWithoutRecord,
            msg,
        )
    };

    match row.status {
        OpenStatus::Open => Ok(()),
        OpenStatus::Closed => {
            if row.adr.trim().is_empty() {
                return Err(err(
                    "a `closed` row must name the ADR that retired it in `adr`".to_owned(),
                ));
            }
            Ok(())
        }
        OpenStatus::Defaulted => {
            if row.adr.trim().is_empty() {
                return Err(err(
                    "a `defaulted` row must record its default ADR in `adr`".to_owned(),
                ));
            }
            if let Some(r) = root
                && resolve_adr_file(r, &row.adr).is_none()
            {
                return Err(err(format!(
                    "default ADR `{}` does not exist under workspace root",
                    row.adr
                )));
            }
            Ok(())
        }
        OpenStatus::Decided => {
            if row.adr.trim().is_empty() {
                return Err(err(
                    "a `decided` row must record its decision ADR in `adr`".to_owned()
                ));
            }
            let Some(r) = root else {
                return Ok(());
            };
            let adr_path = resolve_adr_file(r, &row.adr).ok_or_else(|| {
                err(format!(
                    "decision ADR `{}` does not exist under workspace root",
                    row.adr
                ))
            })?;
            let adr_text = fs::read_to_string(&adr_path)
                .map_err(|e| err(format!("failed reading decision ADR `{}`: {e}", row.adr)))?;

            match row.decided_by.kind {
                DecidedByKind::Owner => {
                    let lower = adr_text.to_ascii_lowercase();
                    let signed_by_owner = lower.contains("signed by: owner")
                        || lower.contains("authority: owner")
                        || lower.contains("decided by: owner")
                        || lower.contains("owner signature:")
                        || lower.contains("owner decision");
                    if !signed_by_owner {
                        return Err(err(format!(
                            "owner-decided row `{}` requires ADR `{}` to be signed as the owner's decision",
                            row.id, row.adr
                        )));
                    }
                    Ok(())
                }
                DecidedByKind::Adr => Ok(()),
                DecidedByKind::Gate => {
                    if gate_evidence_exists(r, &row.decided_by.reference) {
                        Ok(())
                    } else {
                        Err(err(format!(
                            "gate-decided row `{}` requires a recorded gate/admission evidence record for `{}`; an owner ADR alone does not close it",
                            row.id, row.decided_by.reference
                        )))
                    }
                }
                DecidedByKind::Pilot => {
                    if pilot_evidence_exists(r, &row.decided_by.reference) {
                        Ok(())
                    } else {
                        Err(err(format!(
                            "pilot-decided row `{}` requires a recorded pilot result in the pilot register for `{}`; an owner ADR alone does not close it",
                            row.id, row.decided_by.reference
                        )))
                    }
                }
                DecidedByKind::Measurement => {
                    if gate_evidence_exists(r, &row.decided_by.reference)
                        || pilot_evidence_exists(r, &row.decided_by.reference)
                        || measurement_ledger_record_exists(r, &row.decided_by.reference)
                    {
                        Ok(())
                    } else {
                        Err(err(format!(
                            "measurement-decided row `{}` requires a recorded gate, pilot, or ledger measurement record for `{}`; an owner ADR alone does not close it",
                            row.id, row.decided_by.reference
                        )))
                    }
                }
            }
        }
    }
}

fn extract_prefixed_tokens(text: &str, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_') {
        if raw.starts_with(prefix) && raw.len() > prefix.len() {
            out.push(raw.to_owned());
        }
    }
    out
}

fn gate_evidence_exists(root: &Path, reference: &str) -> bool {
    let gate_ids = extract_prefixed_tokens(reference, "GATE-");
    let int_ids = extract_prefixed_tokens(reference, "INT-");

    if !gate_ids.is_empty()
        && let Ok(reg) = GateRegistry::load(root)
    {
        for gid in &gate_ids {
            if let Some(row) = reg.get(gid) {
                let recorded = row.parts.iter().any(|p| {
                    p.status != GatePartStatus::NotRun
                        && (!p.evidence.is_empty() || !p.measured.trim().is_empty())
                });
                if recorded {
                    return true;
                }
            }
        }
    }
    for iid in &int_ids {
        let dir = root.join("receipts/admissions").join(iid);
        if dir.is_dir()
            && fs::read_dir(&dir)
                .ok()
                .and_then(|mut it| it.next())
                .is_some()
        {
            return true;
        }
    }
    false
}

fn pilot_evidence_exists(root: &Path, reference: &str) -> bool {
    let pilot_ids = extract_prefixed_tokens(reference, "PILOT-");
    let candidates = [
        root.join("crates/frob-conformance/registry/pilots.toml"),
        root.join("registries/pilots.toml"),
    ];
    for path in candidates {
        if !path.is_file() {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(reg) =
            pilots::parse_and_validate(&bytes, "pilots.toml", pilots::LoadOptions::default())
        else {
            continue;
        };
        for p in &reg.pilots {
            let matches_ref = pilot_ids.iter().any(|id| id == &p.id) || reference.contains(&p.id);
            if matches_ref
                && p.status != PilotStatus::Registered
                && p.status != PilotStatus::Running
                && p.status != PilotStatus::Void
                && p.last_result().is_some()
            {
                return true;
            }
        }
    }
    false
}

fn measurement_ledger_record_exists(root: &Path, reference: &str) -> bool {
    let direct = root.join(reference);
    if direct.is_file() {
        return true;
    }
    let in_receipts = root.join("receipts/measurements").join(reference);
    if in_receipts.is_file() {
        return true;
    }
    let in_receipts_json = root
        .join("receipts/measurements")
        .join(format!("{reference}.json"));
    if in_receipts_json.is_file() {
        return true;
    }
    let ledger_path = root.join("chronicle/measurements.toml");
    if ledger_path.is_file()
        && let Ok(text) = fs::read_to_string(&ledger_path)
        && text.contains(reference)
    {
        return true;
    }
    false
}

fn load_tracker_bead_keys(root: &Path) -> Option<BTreeSet<String>> {
    let mut keys = BTreeSet::new();
    let mut found_any = false;

    let issues_jsonl = root.join(".beads/issues.jsonl");
    if issues_jsonl.is_file()
        && let Ok(text) = fs::read_to_string(&issues_jsonl)
    {
        found_any = true;
        for line in text.lines() {
            if let Some(status) = extract_json_str_field(line, "\"status\":\"")
                && matches!(
                    status.to_ascii_lowercase().as_str(),
                    "superseded" | "wontfix" | "tombstone"
                )
            {
                continue;
            }
            if line.contains("\"superseded\"") {
                continue;
            }
            if let Some(id) = extract_json_str_field(line, "\"id\":\"") {
                keys.insert(id);
            }
            if let Some(title) = extract_json_str_field(line, "\"title\":\"")
                && let Some(rest) = title.strip_prefix('[')
                && let Some((key, _)) = rest.split_once(']')
                && !key.is_empty()
            {
                keys.insert(key.to_owned());
            }
        }
    }

    let fixture_beads = root.join("registries/tracker_beads.txt");
    if fixture_beads.is_file()
        && let Ok(text) = fs::read_to_string(&fixture_beads)
    {
        found_any = true;
        for line in text.lines() {
            let t = line.trim();
            if !t.is_empty() && !t.starts_with('#') {
                keys.insert(t.to_owned());
            }
        }
    }

    found_any.then_some(keys)
}

fn extract_json_str_field(line: &str, needle: &str) -> Option<String> {
    let start = line.find(needle)? + needle.len();
    let rest = &line[start..];
    let mut out = String::new();
    let mut esc = false;
    for ch in rest.chars() {
        if esc {
            out.push(ch);
            esc = false;
        } else if ch == '\\' {
            esc = true;
        } else if ch == '"' {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    None
}

fn validate_rule_7_decision_bead(
    row: &OpenQuestionRow,
    file: &str,
    tracker_beads: Option<&BTreeSet<String>>,
    verify_decision_beads: bool,
    current_milestone: Option<Milestone>,
) -> Result<(), OpenLoadError> {
    if row.decision_bead.trim().is_empty() {
        if row.status == OpenStatus::Closed || row.is_non_blocking() {
            return Ok(());
        }
        return Err(OpenLoadError::new(
            file,
            Some(&row.id),
            7,
            HarnessReason::OpenNoDecisionBead,
            format!(
                "blocking row `{}` (blocks {:?}) must name a `decision_bead`",
                row.id, row.blocks
            ),
        ));
    }
    if verify_decision_beads
        && let Some(keys) = tracker_beads
        && !keys.contains(&row.decision_bead)
    {
        return Err(OpenLoadError::new(
            file,
            Some(&row.id),
            7,
            HarnessReason::OpenNoDecisionBead,
            format!(
                "decision_bead `{}` does not exist (or is superseded) in tracker export",
                row.decision_bead
            ),
        ));
    }
    if row.status == OpenStatus::Closed || row.is_non_blocking() {
        return Ok(());
    }
    if row.pending_decision_bead
        && let (Some(cur), Some(asked)) = (current_milestone, row.effective_asked_at())
        && cur >= asked
    {
        return Err(OpenLoadError::new(
            file,
            Some(&row.id),
            7,
            HarnessReason::OpenNoDecisionBead,
            format!(
                "pending_decision_bead is still true at milestone `{cur}` (asked_at `{asked}`); assign the real decision bead"
            ),
        ));
    }
    Ok(())
}

/// True iff `s` is exactly 64 lowercase ASCII hexadecimal characters.
#[must_use]
pub fn is_blake3_lower_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn validate_rule_9_digest(
    row: &OpenQuestionRow,
    file: &str,
    lock: &OpenLock,
) -> Result<(), OpenLoadError> {
    if !row.decision_digest.is_empty() {
        if row.status != OpenStatus::Decided {
            return Err(OpenLoadError::new(
                file,
                Some(&row.id),
                9,
                HarnessReason::OpenRuleBroken,
                format!(
                    "decision_digest may appear only on a `decided` row, found status `{}`",
                    row.status.as_str()
                ),
            ));
        }
        if !is_blake3_lower_hex(&row.decision_digest) {
            return Err(OpenLoadError::new(
                file,
                Some(&row.id),
                9,
                HarnessReason::OpenRuleBroken,
                format!(
                    "decision_digest `{}` must be exactly 64 lowercase hexadecimal characters",
                    row.decision_digest
                ),
            ));
        }
    }

    if let Some(locked_digest) = lock.entries.get(&row.id)
        && row.status == OpenStatus::Decided
        && !row.decision_digest.is_empty()
        && row.decision_digest != *locked_digest
    {
        return Err(OpenLoadError::new(
            file,
            Some(&row.id),
            9,
            HarnessReason::OpenRuleBroken,
            format!(
                "decision_digest for `{}` cannot change while `decided`: locked `{locked_digest}`, new `{}`",
                row.id, row.decision_digest
            ),
        ));
    }

    Ok(())
}

/// Result of completeness rule 8 (`open_questions check --complete`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletenessReport {
    pub total: usize,
    pub subsystem_table_count: usize,
    pub adopted_count: usize,
    pub settled_checked: Vec<String>,
    pub confirmed_checked: Vec<String>,
}

/// Rule 8 (`K41-11`, `K41-13`, `K41-14`): verify the complete 161-row register counts,
/// the four settled-at-entry rows by identifier, the four gate-register-confirmed rows,
/// and the `OPEN-TENFOLD-1`/`OPEN-TENFOLD-2` -> `OPEN-PROG-2` aliases.
pub fn check_complete(reg: &OpenRegister) -> Result<CompletenessReport, OpenLoadError> {
    let err = |row: Option<&str>, msg: String| {
        OpenLoadError::new(OPEN_PATH, row, 8, HarnessReason::OpenRuleBroken, msg)
    };

    let adopted_count = reg.rows.iter().filter(|r| r.is_adopted()).count();
    let subsystem_table_count = reg.rows.len().saturating_sub(adopted_count);

    if reg.rows.len() != EXPECTED_TOTAL_ROWS
        || subsystem_table_count != EXPECTED_SUBSYSTEM_TABLE_ROWS
        || adopted_count != EXPECTED_ADOPTED_ROWS
    {
        return Err(err(
            None,
            format!(
                "expected {EXPECTED_TOTAL_ROWS} total rows ({EXPECTED_SUBSYSTEM_TABLE_ROWS} subsystem/program + {EXPECTED_ADOPTED_ROWS} adopted), got {} ({subsystem_table_count} + {adopted_count})",
                reg.rows.len()
            ),
        ));
    }

    for &adopted_id in ADOPTED_IDS {
        if !reg.id_to_index.contains_key(adopted_id) {
            return Err(err(
                Some(adopted_id),
                format!("adopted row `{adopted_id}` missing from complete register"),
            ));
        }
    }

    for &alias in PROG_2_REQUIRED_ALIASES {
        match reg.alias_to_id.get(alias) {
            Some(target) if target == "OPEN-PROG-2" => {}
            other => {
                return Err(err(
                    Some("OPEN-PROG-2"),
                    format!("alias `{alias}` must resolve to `OPEN-PROG-2`, got {other:?}"),
                ));
            }
        }
    }

    let mut settled_checked = Vec::with_capacity(SETTLED_AT_ENTRY.len());
    for &(id, expected_status) in SETTLED_AT_ENTRY {
        let row = reg.resolve(id).ok_or_else(|| {
            err(
                Some(id),
                format!("settled-at-entry identifier `{id}` missing from complete register"),
            )
        })?;
        if row.status != expected_status {
            return Err(err(
                Some(id),
                format!(
                    "settled-at-entry identifier `{id}` must have status `{}`, got `{}`",
                    expected_status.as_str(),
                    row.status.as_str()
                ),
            ));
        }
        settled_checked.push(id.to_owned());
    }

    let confirmed_rows: BTreeSet<&str> = reg
        .rows
        .iter()
        .filter(|r| r.confirmed_by_gate_register)
        .map(|r| r.id.as_str())
        .collect();
    let expected_confirmed: BTreeSet<&str> = CONFIRMED_BY_GATE_REGISTER.iter().copied().collect();
    if confirmed_rows != expected_confirmed {
        return Err(err(
            None,
            format!(
                "expected exactly 4 confirmed_by_gate_register rows {expected_confirmed:?}, got {confirmed_rows:?}"
            ),
        ));
    }
    let confirmed_checked = CONFIRMED_BY_GATE_REGISTER
        .iter()
        .map(|&s| s.to_owned())
        .collect();

    Ok(CompletenessReport {
        total: reg.rows.len(),
        subsystem_table_count,
        adopted_count,
        settled_checked,
        confirmed_checked,
    })
}

/// Reading reported by `due(Mn)` for each due question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DueReading {
    Answered,
    Defaulted,
    Silent,
}

impl DueReading {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Answered => "answered",
            Self::Defaulted => "defaulted",
            Self::Silent => "silent",
        }
    }
}

/// One due row reported by `due(Mn)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueEntry {
    pub id: String,
    pub owner: String,
    pub deadline: String,
    pub reading: DueReading,
    pub status: OpenStatus,
    pub adr: Option<String>,
    pub removed_capability: Option<String>,
    pub open_obligations_count: Option<usize>,
    pub open_obligations: Vec<String>,
}

/// Report returned by `due(Mn)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueReport {
    pub exit: Milestone,
    pub entries: Vec<DueEntry>,
    pub answered_count: usize,
    pub defaulted_count: usize,
    pub silent_count: usize,
}

/// Query `due(Mn)`: list every row whose deadline is `exit` or earlier and whose status is
/// not `closed`, with readings `answered`, `defaulted`, or `silent`.
pub fn due(root: &Path, reg: &OpenRegister, exit: Milestone) -> Result<DueReport, OpenLoadError> {
    let mut entries = Vec::new();
    for row in &reg.rows {
        if row.status == OpenStatus::Closed {
            continue;
        }
        match row.deadline {
            Deadline::None => {}
            Deadline::Milestone(d) => {
                if d > exit {
                    continue;
                }
                let (reading, adr, removed_capability) = match row.status {
                    OpenStatus::Decided => (DueReading::Answered, Some(row.adr.clone()), None),
                    OpenStatus::Defaulted => (
                        DueReading::Defaulted,
                        Some(row.adr.clone()),
                        Some(read_removed_capability_from_adr(root, row)),
                    ),
                    OpenStatus::Open => (DueReading::Silent, None, None),
                    OpenStatus::Closed => continue,
                };
                entries.push(DueEntry {
                    id: row.id.clone(),
                    owner: row.owner.clone(),
                    deadline: d.as_str().to_owned(),
                    reading,
                    status: row.status,
                    adr,
                    removed_capability,
                    open_obligations_count: None,
                    open_obligations: Vec::new(),
                });
            }
            Deadline::PerRow => {
                let open_obligations =
                    evaluate_per_row_obligations(root, &row.id, &row.tracked_by, exit)?;
                if open_obligations.is_empty() {
                    continue;
                }
                let default_adr_rel = default_adr_rel_path(&row.id, exit);
                let adr_covers_all = root
                    .join(&default_adr_rel)
                    .is_file()
                    .then(|| fs::read_to_string(root.join(&default_adr_rel)).ok())
                    .flatten()
                    .is_some_and(|txt| open_obligations.iter().all(|ob| txt.contains(ob)));
                let (reading, adr, removed_capability) = if adr_covers_all {
                    (
                        DueReading::Defaulted,
                        Some(default_adr_rel),
                        Some(row.removed_capability()),
                    )
                } else {
                    (DueReading::Silent, None, None)
                };
                entries.push(DueEntry {
                    id: row.id.clone(),
                    owner: row.owner.clone(),
                    deadline: "per-row".to_owned(),
                    reading,
                    status: row.status,
                    adr,
                    removed_capability,
                    open_obligations_count: Some(open_obligations.len()),
                    open_obligations,
                });
            }
        }
    }

    // Place the six highest-priority questions (`SIX_THAT_MATTER_IN_DUE_ORDER`:
    // OPEN-SPARK-1, OPEN-SPARK-2, OPEN-PROG-4, OPEN-PROG-2, OPEN-CORTEX-1, OPEN-PROG-1)
    // first in due order while preserving relative order for all other due rows (N41-OPEN3).
    entries.sort_by_key(|e| {
        SIX_THAT_MATTER_IN_DUE_ORDER
            .iter()
            .position(|p| p.id == e.id)
            .unwrap_or(usize::MAX)
    });

    let answered_count = entries
        .iter()
        .filter(|e| e.reading == DueReading::Answered)
        .count();
    let defaulted_count = entries
        .iter()
        .filter(|e| e.reading == DueReading::Defaulted)
        .count();
    let silent_count = entries
        .iter()
        .filter(|e| e.reading == DueReading::Silent)
        .count();

    Ok(DueReport {
        exit,
        entries,
        answered_count,
        defaulted_count,
        silent_count,
    })
}

/// Owner-calendar claim check for `OPEN-SPARK-1` (`N41-OPEN3`, §42.2): while `OPEN-SPARK-1`
/// remains at its default (`open` or `defaulted`, i.e., ADR-SPARK-01 not yet ratified as
/// `decided`), GPU results stay labelled `exploratory` and no `Performance` or `Parity`
/// claim may rest on a device result.
pub fn check_device_claim_allowed(
    reg: &OpenRegister,
    claim_kind: &str,
) -> Result<(), OpenLoadError> {
    let lower = claim_kind.trim().to_ascii_lowercase();
    if lower != "performance" && lower != "parity" {
        return Ok(());
    }
    if let Some(row) = reg.resolve("OPEN-SPARK-1")
        && row.status != OpenStatus::Decided
    {
        return Err(OpenLoadError::new(
            OPEN_PATH,
            Some("OPEN-SPARK-1"),
            2,
            HarnessReason::OpenDefaultAddsClaim,
            format!(
                "device `{claim_kind}` claim is refused while OPEN-SPARK-1 is `{}` (default labels GPU results exploratory; ratify ADR-SPARK-01 first)",
                row.status.as_str()
            ),
        ));
    }
    Ok(())
}

/// Owner-calendar claim check for `OPEN-CORTEX-1` (`N41-OPEN4`, §42.2): while `OPEN-CORTEX-1`
/// is at its default of no pretraining (`open` or `defaulted`), no family policy exists, so a
/// result labelled as coming from a family policy is refused. A register without the row
/// refuses too: the question's state is unknown, and the default is what fails closed.
pub fn check_family_policy_result_allowed(reg: &OpenRegister) -> Result<(), OpenLoadError> {
    let status = reg.resolve("OPEN-CORTEX-1").map(|row| row.status);
    if status == Some(OpenStatus::Decided) {
        return Ok(());
    }
    Err(OpenLoadError::new(
        OPEN_PATH,
        Some("OPEN-CORTEX-1"),
        2,
        HarnessReason::OpenDefaultAddsClaim,
        format!(
            "a result labelled as from a family policy is refused while OPEN-CORTEX-1 is `{}` (default: no pretraining, so no family policy exists and M4 exits with specialists and inheritance)",
            status.map_or("absent", OpenStatus::as_str)
        ),
    ))
}

/// Claim check for `OPEN-ARENA-3` (`N41-OPEN4`, §42.2): no result is called `qualified` until a
/// sealed world family exists. The row's decision sizes the families and names the holders of
/// `qual:admin`; it never makes a result qualified without one, so the check refuses whenever
/// `sealed_families_on_record` is zero, whatever the row's status.
pub fn check_qualified_claim_allowed(
    reg: &OpenRegister,
    sealed_families_on_record: usize,
) -> Result<(), OpenLoadError> {
    if sealed_families_on_record > 0 {
        return Ok(());
    }
    let status = reg.resolve("OPEN-ARENA-3").map(|row| row.status);
    Err(OpenLoadError::new(
        OPEN_PATH,
        Some("OPEN-ARENA-3"),
        2,
        HarnessReason::OpenDefaultAddsClaim,
        format!(
            "a result called `qualified` is refused with no sealed world family on record (OPEN-ARENA-3 is `{}`; no result is called qualified until a family exists)",
            status.map_or("absent", OpenStatus::as_str)
        ),
    ))
}

/// Lowest failure rate certifiable while `OPEN-NEMESIS-3` is at its default (`N41-OPEN5`): 10⁻⁵.
pub const NEMESIS_3_DEFAULT_LOWEST_CERTIFIED_RATE: f64 = 1e-5;

/// Claim check for `OPEN-NEMESIS-3` (`N41-OPEN5`, §42.2): while the row is not `decided`, the
/// default certifies down to 10⁻⁵ and reports lower rates as `Estimated`, so a certified
/// failure rate below 10⁻⁵ is refused. A register without the row refuses too.
pub fn check_certified_failure_rate_allowed(
    reg: &OpenRegister,
    certified_rate: f64,
) -> Result<(), OpenLoadError> {
    if certified_rate >= NEMESIS_3_DEFAULT_LOWEST_CERTIFIED_RATE {
        return Ok(());
    }
    let status = reg.resolve("OPEN-NEMESIS-3").map(|row| row.status);
    if status == Some(OpenStatus::Decided) {
        return Ok(());
    }
    Err(OpenLoadError::new(
        OPEN_PATH,
        Some("OPEN-NEMESIS-3"),
        2,
        HarnessReason::OpenDefaultAddsClaim,
        format!(
            "a certified failure rate of {certified_rate:e} is refused while OPEN-NEMESIS-3 is `{}` (default: certify to 1e-5 and report lower rates as `Estimated`)",
            status.map_or("absent", OpenStatus::as_str)
        ),
    ))
}

/// Most parameters a region certificate may span while `OPEN-AUGUR-3` is at its default
/// (`N41-OPEN5`): six.
pub const AUGUR_3_DEFAULT_MAX_REGION_PARAMETERS: usize = 6;

/// Claim check for `OPEN-AUGUR-3` (`N41-OPEN5`): while the row is not `decided`, region
/// certificates are refused above six parameters. A register without the row refuses too.
pub fn check_region_certificate_allowed(
    reg: &OpenRegister,
    parameters: usize,
) -> Result<(), OpenLoadError> {
    if parameters <= AUGUR_3_DEFAULT_MAX_REGION_PARAMETERS {
        return Ok(());
    }
    let status = reg.resolve("OPEN-AUGUR-3").map(|row| row.status);
    if status == Some(OpenStatus::Decided) {
        return Ok(());
    }
    Err(OpenLoadError::new(
        OPEN_PATH,
        Some("OPEN-AUGUR-3"),
        2,
        HarnessReason::OpenDefaultAddsClaim,
        format!(
            "a region certificate over {parameters} parameters is refused while OPEN-AUGUR-3 is `{}` (default: refused above {AUGUR_3_DEFAULT_MAX_REGION_PARAMETERS})",
            status.map_or("absent", OpenStatus::as_str)
        ),
    ))
}

/// Claim check for `OPEN-PROG-2` (`N41-OPEN8`, §42.2; aliases `OPEN-TENFOLD-1`, `OPEN-TENFOLD-2`):
/// while `OPEN-PROG-2` is not `decided`, ten-fold ratios are produced in a fresh-context session
/// and labelled `self-adjudicated`, so wording a result `"independently accepted"` is refused.
/// A register without the row fails closed too.
pub fn check_independently_accepted_allowed(reg: &OpenRegister) -> Result<(), OpenLoadError> {
    let status = reg.resolve("OPEN-PROG-2").map(|row| row.status);
    if status == Some(OpenStatus::Decided) {
        return Ok(());
    }
    Err(OpenLoadError::new(
        OPEN_PATH,
        Some("OPEN-PROG-2"),
        2,
        HarnessReason::OpenDefaultAddsClaim,
        format!(
            "a result worded \"independently accepted\" is refused while OPEN-PROG-2 is `{}` (default: fresh-context session, ratios labelled `self-adjudicated` and partial gate at M3 is a rehearsal)",
            status.map_or("absent", OpenStatus::as_str)
        ),
    ))
}

/// Exit check for `OPEN-TENFOLD-4` (`N41-OPEN8`, `N41-15`, §42.2): the one default in the
/// register that blocks a milestone exit (`GATE-TENFOLD-06` at M3).
///
/// The block clears only when `partial_gate_has_record` is `true` — either the strata that fit
/// the default class have been measured and the others recorded `not run` with the reason (the
/// rule of `N41-15`), or an approval has been recorded followed by the run. An approval with no
/// gate record does not clear it.
pub fn check_m3_exit_tenfold_4_allowed(
    reg: &OpenRegister,
    partial_gate_has_record: bool,
) -> Result<(), OpenLoadError> {
    if partial_gate_has_record {
        return Ok(());
    }
    let status = reg.resolve("OPEN-TENFOLD-4").map(|row| row.status);
    let detail = if status == Some(OpenStatus::Decided) {
        "OPEN-TENFOLD-4 is `decided`, but GATE-TENFOLD-06 has no recorded strata (an approval with no gate record does not clear M3 exit)"
    } else {
        "OPEN-TENFOLD-4 is at its fail-closed default (nothing above the default class runs, GATE-TENFOLD-06 is recorded as `not run`, and M3 does not exit)"
    };
    Err(OpenLoadError::new(
        OPEN_PATH,
        Some("OPEN-TENFOLD-4"),
        2,
        HarnessReason::OpenDefaultBlocksExit,
        format!(
            "M3 exit blocked on GATE-TENFOLD-06 by OPEN-TENFOLD-4 (status `{}`): {detail}",
            status.map_or("absent", OpenStatus::as_str)
        ),
    ))
}

/// Claim check for `OPEN-SUITE-3` (`N41-OPEN7`, §42.2): a gate `PASS` recorded on a dirty
/// sibling tree is always refused, whatever the status of `OPEN-SUITE-3` (`OPEN-SUITE-3` only
/// governs whether development builds between receipts may use a dirty checkout).
pub fn check_gate_pass_clean_tree_allowed(
    reg: &OpenRegister,
    sibling_tree_dirty: bool,
) -> Result<(), OpenLoadError> {
    if !sibling_tree_dirty {
        return Ok(());
    }
    let status = reg.resolve("OPEN-SUITE-3").map(|row| row.status);
    Err(OpenLoadError::new(
        OPEN_PATH,
        Some("OPEN-SUITE-3"),
        2,
        HarnessReason::OpenDefaultAddsClaim,
        format!(
            "a gate PASS on a dirty sibling tree is refused regardless of OPEN-SUITE-3 (status `{}`; no gate records a PASS on a dirty tree)",
            status.map_or("absent", OpenStatus::as_str)
        ),
    ))
}

/// Claim check for `OPEN-NUM-1` (`N41-OPEN7`, §35.11, `FROB-REF-251`): while `OPEN-NUM-1` is
/// not `decided`, explicit fused multiply-add in batched kernels is banned and refused by the
/// dialect lint (`FROB-REF-251`). A register without the row fails closed too.
pub fn check_explicit_fma_kernel_allowed(reg: &OpenRegister) -> Result<(), OpenLoadError> {
    let status = reg.resolve("OPEN-NUM-1").map(|row| row.status);
    if status == Some(OpenStatus::Decided) {
        return Ok(());
    }
    Err(OpenLoadError::new(
        OPEN_PATH,
        Some("OPEN-NUM-1"),
        2,
        HarnessReason::OpenDefaultAddsClaim,
        format!(
            "a kernel with explicit fused multiply-add is refused by the dialect lint (FROB-REF-251) while OPEN-NUM-1 is `{}` (default: No)",
            status.map_or("absent", OpenStatus::as_str)
        ),
    ))
}

/// Claim check for `OPEN-SAFE-3` (`N41-OPEN7`, §42.2): while `OPEN-SAFE-3` is not `decided`,
/// custom reward terms in a sandbox are refused (closed expression language only). A register
/// without the row fails closed too.
pub fn check_sandboxed_reward_term_allowed(reg: &OpenRegister) -> Result<(), OpenLoadError> {
    let status = reg.resolve("OPEN-SAFE-3").map(|row| row.status);
    if status == Some(OpenStatus::Decided) {
        return Ok(());
    }
    Err(OpenLoadError::new(
        OPEN_PATH,
        Some("OPEN-SAFE-3"),
        2,
        HarnessReason::OpenDefaultAddsClaim,
        format!(
            "a custom reward term in a sandbox is refused while OPEN-SAFE-3 is `{}` (default: not admitted; closed expression language only)",
            status.map_or("absent", OpenStatus::as_str)
        ),
    ))
}

/// Claim check for `OPEN-GROUND-5` (`N41-OPEN6`, §30.23): while `OPEN-GROUND-5` is not
/// `decided`, no authenticated authority can promote a sibling's estimated candidate, so every
/// Ground output stays at `Estimated` (or `no-claim`/`synthetic`); any label above `Estimated`
/// is refused. A register without the row fails closed too.
pub fn check_ground_output_promotion_allowed(
    reg: &OpenRegister,
    claimed_tier: &str,
) -> Result<(), OpenLoadError> {
    let lower = claimed_tier.trim().to_ascii_lowercase();
    if matches!(lower.as_str(), "estimated" | "no-claim" | "synthetic") {
        return Ok(());
    }
    let status = reg.resolve("OPEN-GROUND-5").map(|row| row.status);
    if status == Some(OpenStatus::Decided) {
        return Ok(());
    }
    Err(OpenLoadError::new(
        OPEN_PATH,
        Some("OPEN-GROUND-5"),
        2,
        HarnessReason::OpenDefaultAddsClaim,
        format!(
            "a Ground output labelled `{claimed_tier}` (above `Estimated`) is refused while OPEN-GROUND-5 is `{}` (default: nobody; every Ground output stays `Estimated`)",
            status.map_or("absent", OpenStatus::as_str)
        ),
    ))
}

/// Claim check for `OPEN-FOUNDRY-4` (`N41-OPEN6`, §31.20): while `OPEN-FOUNDRY-4` is not
/// `decided`, printed parts carry `fatigue: no-claim`, so any fatigue claim on a printed part
/// is refused. A register without the row fails closed too.
pub fn check_printed_part_fatigue_claim_allowed(reg: &OpenRegister) -> Result<(), OpenLoadError> {
    let status = reg.resolve("OPEN-FOUNDRY-4").map(|row| row.status);
    if status == Some(OpenStatus::Decided) {
        return Ok(());
    }
    Err(OpenLoadError::new(
        OPEN_PATH,
        Some("OPEN-FOUNDRY-4"),
        2,
        HarnessReason::OpenDefaultAddsClaim,
        format!(
            "a fatigue claim on a printed part is refused while OPEN-FOUNDRY-4 is `{}` (default: `fatigue: no-claim` for printed parts)",
            status.map_or("absent", OpenStatus::as_str)
        ),
    ))
}

fn read_removed_capability_from_adr(root: &Path, row: &OpenQuestionRow) -> String {
    if let Some(path) = resolve_adr_file(root, &row.adr)
        && let Ok(text) = fs::read_to_string(&path)
    {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("- **Capability or claim removed:**") {
                let val = rest.trim();
                if !val.is_empty() {
                    return val.to_owned();
                }
            }
        }
    }
    row.removed_capability()
}

/// Evaluate a `per-row` question's `tracked_by` query for obligations due by `exit` that are
/// still open.
pub fn evaluate_per_row_obligations(
    root: &Path,
    question_id: &str,
    tracked_by: &str,
    exit: Milestone,
) -> Result<Vec<String>, OpenLoadError> {
    let rel_path = if let Some(p) = tracked_by.strip_prefix("file:") {
        p.trim()
    } else if tracked_by.ends_with(".toml") {
        tracked_by.trim()
    } else if tracked_by == "known-answers:missing-tolerance" {
        "registries/known_answers.toml"
    } else {
        "registries/open_obligations.toml"
    };

    let full = root.join(rel_path);
    if !full.is_file() {
        return Ok(Vec::new());
    }
    let bytes = fs::read(&full).map_err(|e| {
        OpenLoadError::new(
            rel_path,
            Some(question_id),
            3,
            HarnessReason::OpenRuleBroken,
            format!("failed reading tracked_by file `{rel_path}`: {e}"),
        )
    })?;
    let parsed = toml::parse(&bytes).map_err(|e| {
        OpenLoadError::new(
            rel_path,
            Some(question_id),
            3,
            HarnessReason::OpenRuleBroken,
            e.to_string(),
        )
    })?;

    let mut out = Vec::new();
    let arr_opt = parsed
        .get("obligation")
        .or_else(|| parsed.get("known_answer"))
        .or_else(|| parsed.get("row"));
    if let Some(Value::Array(items)) = arr_opt {
        for item in items {
            let Some(tbl) = item.value.as_table() else {
                continue;
            };
            if let Some(q) = tbl.get("question").and_then(Value::as_str)
                && !q.is_empty()
                && q != question_id
            {
                continue;
            }
            let Some(ob_id) = tbl.get("id").and_then(Value::as_str) else {
                continue;
            };
            let due_str = tbl
                .get("due_milestone")
                .or_else(|| tbl.get("milestone"))
                .and_then(Value::as_str)
                .unwrap_or("M0");
            let Some(due_m) = Milestone::parse(due_str) else {
                continue;
            };
            if due_m > exit {
                continue;
            }
            let is_open = if let Some(st) = tbl.get("status").and_then(Value::as_str) {
                matches!(st, "open" | "missing-tolerance" | "unregistered")
            } else if let Some(tol) = tbl.get("tolerance").and_then(Value::as_str) {
                tol.trim().is_empty()
            } else {
                false
            };
            if is_open {
                out.push(ob_id.to_owned());
            }
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// Canonical workspace-relative default-ADR path for `(id, exit)`.
#[must_use]
pub fn default_adr_rel_path(id: &str, exit: Milestone) -> String {
    format!("docs/adr/ADR-{id}-{}-default.md", exit.as_str())
}

/// Outcome of taking a fail-closed default via `default <id> --exit <Mn>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultActionResult {
    pub id: String,
    pub exit: Milestone,
    pub adr_path: String,
    pub removed_capability: String,
    pub result_label: String,
    pub gates_affected: Vec<String>,
    pub per_row_obligations: Vec<String>,
    pub status_after: OpenStatus,
}

/// Render the default ADR Markdown from `docs/adr/templates/open-default.md` (or embedded template).
#[must_use]
pub fn render_default_adr(
    root: &Path,
    row: &OpenQuestionRow,
    exit: Milestone,
    per_row_obligations: &[String],
) -> String {
    let tpl_path = root.join(OPEN_TEMPLATE_PATH);
    let template =
        fs::read_to_string(&tpl_path).unwrap_or_else(|_| EMBEDDED_DEFAULT_ADR_TEMPLATE.to_owned());

    let gates_affected = if row.is_non_blocking() {
        "none (non-blocking; carried in considerations)".to_owned()
    } else {
        row.blocks.join(", ")
    };
    let decision_bead = if row.decision_bead.is_empty() {
        "carried in considerations".to_owned()
    } else {
        row.decision_bead.clone()
    };
    let obligations_md = if per_row_obligations.is_empty() {
        "Not applicable (whole-row question).".to_owned()
    } else {
        let mut s = String::new();
        for ob in per_row_obligations {
            s.push_str(&format!("- `{ob}` (remains at fail-closed default)\n"));
        }
        s.trim_end().to_owned()
    };

    template
        .replace("{{ID}}", &row.id)
        .replace("{{EXIT}}", exit.as_str())
        .replace("{{OWNER}}", &row.owner)
        .replace("{{DEADLINE}}", row.deadline.as_str())
        .replace("{{DEFAULT_EFFECT}}", row.default_effect.as_str())
        .replace("{{DECISION_BEAD}}", &decision_bead)
        .replace("{{QUESTION}}", &row.question)
        .replace("{{DEFAULT_TEXT}}", &row.default)
        .replace("{{REMOVED_CAPABILITY}}", &row.removed_capability())
        .replace("{{RESULT_LABEL}}", &row.result_label())
        .replace("{{GATES_AFFECTED}}", &gates_affected)
        .replace("{{PER_ROW_OBLIGATIONS}}", &obligations_md)
}

/// Execute `default <id> --exit <Mn>`: write the default ADR under `docs/adr/`,
/// update `registries/open.toml` (for whole-row questions) to `status = "defaulted"`,
/// and regenerate `docs/delivery/open-questions.md`.
pub fn take_default(
    root: &Path,
    id_or_alias: &str,
    exit: Milestone,
) -> Result<DefaultActionResult, OpenLoadError> {
    let opts = LoadOptions {
        verify_records: true,
        verify_decision_beads: true,
        verify_lock: true,
        current_milestone: None,
        previous: None,
    };
    let mut reg = load_register_with_options(root, &opts)?;
    let row_snapshot = reg
        .resolve(id_or_alias)
        .ok_or_else(|| {
            OpenLoadError::new(
                OPEN_PATH,
                Some(id_or_alias),
                5,
                HarnessReason::OpenRuleBroken,
                format!("unknown open question or alias `{id_or_alias}`"),
            )
        })?
        .clone();

    if matches!(
        row_snapshot.status,
        OpenStatus::Closed | OpenStatus::Decided
    ) {
        return Err(OpenLoadError::new(
            OPEN_PATH,
            Some(&row_snapshot.id),
            5,
            HarnessReason::OpenIdReused,
            format!(
                "cannot default `{}` because its status is already `{}` (history is never rewritten)",
                row_snapshot.id,
                row_snapshot.status.as_str()
            ),
        ));
    }

    let per_row_obligations = if row_snapshot.deadline == Deadline::PerRow {
        evaluate_per_row_obligations(root, &row_snapshot.id, &row_snapshot.tracked_by, exit)?
    } else {
        Vec::new()
    };

    let adr_rel = default_adr_rel_path(&row_snapshot.id, exit);
    let adr_abs = root.join(&adr_rel);
    if let Some(parent) = adr_abs.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            OpenLoadError::new(
                &adr_rel,
                Some(&row_snapshot.id),
                4,
                HarnessReason::OpenRuleBroken,
                format!("mkdir failed: {e}"),
            )
        })?;
    }
    let adr_md = render_default_adr(root, &row_snapshot, exit, &per_row_obligations);
    fs::write(&adr_abs, adr_md.as_bytes()).map_err(|e| {
        OpenLoadError::new(
            &adr_rel,
            Some(&row_snapshot.id),
            4,
            HarnessReason::OpenRuleBroken,
            format!("write default ADR failed: {e}"),
        )
    })?;

    let status_after = if row_snapshot.deadline == Deadline::PerRow {
        row_snapshot.status
    } else {
        OpenStatus::Defaulted
    };

    if let Some(row_mut) = reg.resolve_mut(&row_snapshot.id) {
        if row_mut.deadline != Deadline::PerRow {
            row_mut.status = OpenStatus::Defaulted;
        }
        row_mut.adr = adr_rel.clone();
    }

    // Rewrite registries/open.toml deterministically and refresh printout if present.
    let toml_out = render_open_toml(&reg);
    fs::write(root.join(OPEN_PATH), toml_out.as_bytes()).map_err(|e| {
        OpenLoadError::new(
            OPEN_PATH,
            Some(&row_snapshot.id),
            1,
            HarnessReason::OpenRuleBroken,
            format!("write updated open.toml failed: {e}"),
        )
    })?;
    let printout_abs = root.join(OPEN_PRINTOUT_PATH);
    if printout_abs.parent().is_some_and(Path::is_dir) {
        let md = render_open_questions_markdown(&reg);
        let _ = fs::write(&printout_abs, md.as_bytes());
    }

    Ok(DefaultActionResult {
        id: row_snapshot.id.clone(),
        exit,
        adr_path: adr_rel,
        removed_capability: row_snapshot.removed_capability(),
        result_label: row_snapshot.result_label(),
        gates_affected: row_snapshot.blocks.clone(),
        per_row_obligations,
        status_after,
    })
}

/// Report returned by `defaults-product` (`K41-16`, `K41-17`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultsProductReport {
    pub exits_in_default_state: Vec<String>,
    pub seven_limits: Vec<String>,
    pub six_that_matter: Vec<PriorityQuestion>,
}

/// Produce the canonical all-defaults product report (§42.4, `K41-16`, `K41-17`).
#[must_use]
pub fn defaults_product() -> DefaultsProductReport {
    DefaultsProductReport {
        exits_in_default_state: ALL_DEFAULTS_EXIT_MILESTONES
            .iter()
            .map(|&s| s.to_owned())
            .collect(),
        seven_limits: ALL_DEFAULTS_SEVEN_LIMITS
            .iter()
            .map(|&s| s.to_owned())
            .collect(),
        six_that_matter: SIX_THAT_MATTER_IN_DUE_ORDER.to_vec(),
    }
}

/// Render `registries/open.toml` deterministically (D0) in the strict `frob_core::registry::toml`
/// subset.
#[must_use]
pub fn render_open_toml(reg: &OpenRegister) -> String {
    let mut out = String::new();
    out.push_str("# FrankenRobotics open-question register (schema frob.open/1, N41-03, §42).\n");
    out.push_str("# Written strictly in the frob-core::registry::toml subset (N34p2-01).\n\n");
    out.push_str(&format!("schema = \"{OPEN_SCHEMA}\"\n"));

    for row in &reg.rows {
        out.push_str("\n[[open]]\n");
        out.push_str(&format!("id = {}\n", toml_quote(&row.id)));
        out.push_str(&format!("question = {}\n", toml_quote(&row.question)));
        out.push_str(&format!("owner = {}\n", toml_quote(&row.owner)));
        out.push_str(&format!("default = {}\n", toml_quote(&row.default)));
        out.push_str(&format!(
            "default_effect = {}\n",
            toml_quote(row.default_effect.as_str())
        ));
        out.push_str(&format!(
            "decided_by = {{ kind = {}, ref = {} }}\n",
            toml_quote(row.decided_by.kind.as_str()),
            toml_quote(&row.decided_by.reference)
        ));
        out.push_str(&format!("blocks = {}\n", toml_str_array(&row.blocks)));
        out.push_str(&format!(
            "deadline = {}\n",
            toml_quote(row.deadline.as_str())
        ));
        let asked = row.asked_at.map_or("", Milestone::as_str);
        out.push_str(&format!("asked_at = {}\n", toml_quote(asked)));
        out.push_str(&format!("note = {}\n", toml_quote(&row.note)));
        out.push_str(&format!("tracked_by = {}\n", toml_quote(&row.tracked_by)));
        out.push_str(&format!(
            "decision_bead = {}\n",
            toml_quote(&row.decision_bead)
        ));
        out.push_str(&format!(
            "pending_decision_bead = {}\n",
            row.pending_decision_bead
        ));
        out.push_str(&format!("status = {}\n", toml_quote(row.status.as_str())));
        out.push_str(&format!("adr = {}\n", toml_quote(&row.adr)));
        out.push_str(&format!(
            "decision_digest = {}\n",
            toml_quote(&row.decision_digest)
        ));
        out.push_str(&format!("aliases = {}\n", toml_str_array(&row.aliases)));
        out.push_str(&format!(
            "confirmed_by_gate_register = {}\n",
            row.confirmed_by_gate_register
        ));
    }
    out.push_str(&owner_input::render_rows_toml(&reg.owner_input));
    out
}

/// Regenerate `registries/open.lock` (`frob.open.lock/1`) by merging any existing locked pairs
/// with newly observed `(id, decision_digest)` pairs from `decided` rows (append-only, rule 9).
pub fn render_open_lock(
    existing: Option<&OpenLock>,
    reg: &OpenRegister,
) -> Result<String, OpenLoadError> {
    let mut merged: BTreeMap<String, String> =
        existing.map(|l| l.entries.clone()).unwrap_or_default();

    for row in &reg.rows {
        if row.decision_digest.is_empty() {
            continue;
        }
        if row.status != OpenStatus::Decided || !is_blake3_lower_hex(&row.decision_digest) {
            return Err(OpenLoadError::new(
                OPEN_PATH,
                Some(&row.id),
                9,
                HarnessReason::OpenRuleBroken,
                format!("invalid decision_digest on `{}`", row.id),
            ));
        }
        if let Some(prev) = merged.get(&row.id) {
            if prev != &row.decision_digest {
                return Err(OpenLoadError::new(
                    OPEN_PATH,
                    Some(&row.id),
                    9,
                    HarnessReason::OpenRuleBroken,
                    format!(
                        "decision_digest for `{}` cannot change: locked `{prev}`, new `{}`",
                        row.id, row.decision_digest
                    ),
                ));
            }
        } else {
            merged.insert(row.id.clone(), row.decision_digest.clone());
        }
    }

    let mut out = String::new();
    out.push_str(
        "# FrankenRobotics append-only open-question decision-digest lock (schema frob.open.lock/1, N41-03 rule 9).\n",
    );
    out.push_str(
        "#\n# Generated from `registries/open.toml` by `open_questions`; do not edit by hand.\n",
    );
    out.push_str(
        "# Holds the first `decision_digest` (64 lowercase hex BLAKE3) recorded for every\n",
    );
    out.push_str(
        "# `decided` row that carried a digest. Append-only: removing or altering a locked\n",
    );
    out.push_str("# pair fails load and generated-file comparison.\n\n");
    out.push_str(&format!("schema = \"{OPEN_LOCK_SCHEMA}\"\n"));

    for (id, digest) in &merged {
        out.push_str("\n[[entry]]\n");
        out.push_str(&format!("id = {}\n", toml_quote(id)));
        out.push_str(&format!("decision_digest = {}\n", toml_quote(digest)));
    }
    Ok(out)
}

/// Verify that `registries/open.lock` under `root` matches a fresh regeneration and preserves
/// every previously locked pair (catching removed or altered pairs, rule 9).
pub fn check_lock_matches(
    root: &Path,
    reg: &OpenRegister,
    previous_lock: Option<&OpenLock>,
) -> Result<(), OpenLoadError> {
    let on_disk = OpenLock::load_optional(root)?;
    if let Some(prev) = previous_lock {
        for (id, digest) in &prev.entries {
            match on_disk.entries.get(id) {
                Some(cur) if cur == digest => {}
                Some(cur) => {
                    return Err(OpenLoadError::new(
                        OPEN_LOCK_PATH,
                        Some(id),
                        9,
                        HarnessReason::OpenRuleBroken,
                        format!(
                            "registries/open.lock modified locked digest for `{id}`: expected `{digest}`, found `{cur}`"
                        ),
                    ));
                }
                None => {
                    return Err(OpenLoadError::new(
                        OPEN_LOCK_PATH,
                        Some(id),
                        9,
                        HarnessReason::OpenRuleBroken,
                        format!(
                            "registries/open.lock removed locked entry `{id}` (`{digest}`); open.lock is append-only"
                        ),
                    ));
                }
            }
        }
    }

    let expected = render_open_lock(Some(&on_disk), reg)?;
    let path = root.join(OPEN_LOCK_PATH);
    let actual = fs::read_to_string(&path).map_err(|e| {
        OpenLoadError::new(
            OPEN_LOCK_PATH,
            None,
            9,
            HarnessReason::OpenRuleBroken,
            format!("read failed: {e}"),
        )
    })?;
    if actual != expected {
        return Err(OpenLoadError::new(
            OPEN_LOCK_PATH,
            None,
            9,
            HarnessReason::OpenRuleBroken,
            "registries/open.lock differs from fresh generation (missing newly decided digest or hand-edited)".to_owned(),
        ));
    }
    Ok(())
}

/// Render `docs/delivery/open-questions.md` deterministically (D0): one table per subsystem
/// with identifier, question, default, owner, what it blocks or what decides it, status, and
/// deciding bead (`carried in considerations` for non-blocking rows with empty `decision_bead`).
#[must_use]
pub fn render_open_questions_markdown(reg: &OpenRegister) -> String {
    let mut open_cnt = 0usize;
    let mut decided_cnt = 0usize;
    let mut defaulted_cnt = 0usize;
    let mut closed_cnt = 0usize;
    for r in &reg.rows {
        match r.status {
            OpenStatus::Open => open_cnt += 1,
            OpenStatus::Decided => decided_cnt += 1,
            OpenStatus::Defaulted => defaulted_cnt += 1,
            OpenStatus::Closed => closed_cnt += 1,
        }
    }

    let mut out = String::new();
    out.push_str("# FrankenRobotics Open-Question Register\n\n");
    out.push_str(&format!(
        "Generated from `{OPEN_PATH}` (`{OPEN_SCHEMA}`); do not edit by hand.\n\n"
    ));
    out.push_str("## Summary\n\n");
    out.push_str(&format!(
        "- Rows: {} (open={open_cnt}, decided={decided_cnt}, defaulted={defaulted_cnt}, closed={closed_cnt})\n\n",
        reg.rows.len()
    ));

    if reg.rows.is_empty() {
        out.push_str("*No open-question rows registered yet (`N41-OPEN1` through `N41-OPEN8` populate the 161 rows).*\n");
        return out;
    }

    let mut by_subsys: BTreeMap<String, Vec<&OpenQuestionRow>> = BTreeMap::new();
    for row in &reg.rows {
        by_subsys
            .entry(row.subsystem_code().to_owned())
            .or_default()
            .push(row);
    }

    for (subsys, mut list) in by_subsys {
        list.sort_by(|a, b| open_id_sort_key(&a.id).cmp(&open_id_sort_key(&b.id)));
        out.push_str(&format!("## {subsys}\n\n"));
        out.push_str(
            "| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |\n",
        );
        out.push_str("|---|---|---|---|---|---|---|\n");
        for r in list {
            let blocks_or_decided = if r.is_non_blocking() {
                format!(
                    "nothing; decided by {}: {}",
                    r.decided_by.kind.as_str(),
                    r.decided_by.reference
                )
            } else {
                format!(
                    "blocks {}; decided by {}: {}",
                    r.blocks.join(", "),
                    r.decided_by.kind.as_str(),
                    r.decided_by.reference
                )
            };
            let bead_cell = if r.decision_bead.is_empty() {
                "carried in considerations".to_owned()
            } else if r.pending_decision_bead {
                format!("{} (pending)", r.decision_bead)
            } else {
                r.decision_bead.clone()
            };
            let status_cell = if r.adr.is_empty() {
                r.status.as_str().to_owned()
            } else {
                format!("{} ({})", r.status.as_str(), r.adr)
            };
            out.push_str("| ");
            out.push_str(&escape_md_cell(&r.id));
            out.push_str(" | ");
            out.push_str(&escape_md_cell(&r.question));
            out.push_str(" | ");
            out.push_str(&escape_md_cell(&r.default));
            out.push_str(" | ");
            out.push_str(&escape_md_cell(&r.owner));
            out.push_str(" | ");
            out.push_str(&escape_md_cell(&blocks_or_decided));
            out.push_str(" | ");
            out.push_str(&escape_md_cell(&status_cell));
            out.push_str(" | ");
            out.push_str(&escape_md_cell(&bead_cell));
            out.push_str(" |\n");
        }
        out.push('\n');
    }
    out.push_str(&owner_input::render_calendar_markdown(reg));

    out
}

/// Compare `docs/delivery/open-questions.md` under `root` byte-for-byte against a fresh
/// regeneration from `registries/open.toml`.
pub fn check_printout_matches(root: &Path) -> Result<(), OpenLoadError> {
    let reg = load_register(root)?;
    let expected = render_open_questions_markdown(&reg);
    let path = root.join(OPEN_PRINTOUT_PATH);
    let actual = fs::read_to_string(&path).map_err(|e| {
        OpenLoadError::new(
            OPEN_PRINTOUT_PATH,
            None,
            1,
            HarnessReason::OpenRuleBroken,
            format!("read failed: {e}"),
        )
    })?;
    if actual != expected {
        return Err(OpenLoadError::new(
            OPEN_PRINTOUT_PATH,
            None,
            1,
            HarnessReason::OpenRuleBroken,
            format!(
                "`{OPEN_PRINTOUT_PATH}` differs from fresh generation from `{OPEN_PATH}` (hand-edited or stale printout)"
            ),
        ));
    }
    Ok(())
}

fn open_id_sort_key(id: &str) -> (&str, u64, &str) {
    if let Some(rest) = id.strip_prefix("OPEN-")
        && let Some((code, num)) = rest.split_once('-')
        && let Ok(n) = num.parse::<u64>()
    {
        return (code, n, id);
    }
    (id, 0, id)
}

pub(crate) fn escape_md_cell(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '|' => out.push_str("\\|"),
            '\n' | '\r' => out.push(' '),
            other => out.push(other),
        }
    }
    out
}

pub(crate) fn toml_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(crate) fn toml_str_array(items: &[String]) -> String {
    let parts: Vec<String> = items.iter().map(|s| toml_quote(s)).collect();
    format!("[{}]", parts.join(", "))
}

// ============================================================================
// CLI driver (`cargo run -p frob-conformance --example open_questions -- ...`)
// ============================================================================

const USAGE: &str = "\
usage: open_questions <subcommand> [options]

Subcommands:
  check [--complete] [--root <dir>] [--json]
  due --exit <M0..M8> [--root <dir>] [--json]
  default <id> --exit <M0..M8> [--root <dir>] [--json]
  defaults-product [--root <dir>] [--json]
  printout [--write | --check] [--root <dir>] [--json]
  calendar <M0..M8> [--root <dir>] [--json]

Exit codes: 0 ok, 1 load error or failed check, 2 unknown subcommand or usage error.";

/// Run the `open_questions` example CLI (`N41-03`).
///
/// Exits `0` on success, `1` on load error or failed check, and `2` on unknown subcommand
/// or invalid invocation (with usage on stderr).
pub fn run_cli<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let Some(sub) = args.first().map(String::as_str) else {
        let _ = writeln!(stderr, "{USAGE}");
        return Err(2);
    };
    if sub == "-h" || sub == "--help" {
        let _ = writeln!(stdout, "{USAGE}");
        return Ok(());
    }
    let rest = &args[1..];
    match sub {
        "check" => cli_check(rest, stdout, stderr),
        "due" => cli_due(rest, stdout, stderr),
        "default" => cli_default(rest, stdout, stderr),
        "defaults-product" => cli_defaults_product(rest, stdout, stderr),
        "printout" => cli_printout(rest, stdout, stderr),
        "calendar" => cli_calendar(rest, stdout, stderr),
        other => {
            let _ = writeln!(
                stderr,
                "open_questions: unknown subcommand `{other}`\n{USAGE}"
            );
            Err(2)
        }
    }
}

fn parse_root_and_json(
    args: &[String],
    allow_complete: bool,
    allow_exit: bool,
    allow_printout_flags: bool,
    allow_positional_id: bool,
) -> Result<ParsedCliOpts, String> {
    let mut opts = ParsedCliOpts::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    return Err("missing value for `--root`".to_owned());
                };
                opts.root = Some(PathBuf::from(val));
            }
            "--json" => {
                opts.json = true;
            }
            "--complete" if allow_complete => {
                opts.complete = true;
            }
            "--exit" if allow_exit => {
                i += 1;
                let Some(val) = args.get(i) else {
                    return Err("missing value for `--exit`".to_owned());
                };
                let m = Milestone::parse(val)
                    .ok_or_else(|| format!("invalid milestone `{val}` (expected M0..M8)"))?;
                opts.exit = Some(m);
            }
            "--write" if allow_printout_flags => {
                opts.write = true;
            }
            "--check" if allow_printout_flags => {
                opts.check = true;
            }
            tok if !tok.starts_with('-') && allow_positional_id && opts.id.is_none() => {
                opts.id = Some(tok.to_owned());
            }
            other => {
                return Err(format!("unexpected argument `{other}`"));
            }
        }
        i += 1;
    }
    Ok(opts)
}

#[derive(Default)]
struct ParsedCliOpts {
    root: Option<PathBuf>,
    json: bool,
    complete: bool,
    exit: Option<Milestone>,
    write: bool,
    check: bool,
    id: Option<String>,
}

fn emit_canon<W: Write>(stdout: &mut W, value: &impl Canonical) -> Result<(), u8> {
    let bytes = to_canonical(value).map_err(|_| 1u8)?;
    let _ = writeln!(stdout, "{}", bytes.as_str());
    Ok(())
}

fn emit_error<W1: Write, W2: Write>(
    json: bool,
    err: &OpenLoadError,
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    if json {
        let _ = emit_canon(stdout, &ErrorJson(err));
    } else {
        let _ = writeln!(stderr, "{err}");
    }
    Err(1)
}

fn cli_check<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let opts = match parse_root_and_json(args, true, false, false, false) {
        Ok(o) => o,
        Err(msg) => {
            let _ = writeln!(stderr, "open_questions check: {msg}\n{USAGE}");
            return Err(2);
        }
    };
    let root = opts.root.unwrap_or_else(workspace_root);
    let reg = match load_register(&root) {
        Ok(r) => r,
        Err(e) => return emit_error(opts.json, &e, stdout, stderr),
    };
    let completeness = if opts.complete {
        match check_complete(&reg) {
            Ok(c) => Some(c),
            Err(e) => return emit_error(opts.json, &e, stdout, stderr),
        }
    } else {
        None
    };

    if opts.json {
        emit_canon(
            stdout,
            &CheckJson {
                row_count: reg.rows.len(),
                complete: opts.complete,
                completeness: completeness.as_ref(),
            },
        )
    } else {
        let _ = writeln!(
            stdout,
            "open_questions check: ok (rows={}, complete={})",
            reg.rows.len(),
            opts.complete
        );
        Ok(())
    }
}

fn cli_due<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let opts = match parse_root_and_json(args, false, true, false, false) {
        Ok(o) => o,
        Err(msg) => {
            let _ = writeln!(stderr, "open_questions due: {msg}\n{USAGE}");
            return Err(2);
        }
    };
    let Some(exit) = opts.exit else {
        let _ = writeln!(
            stderr,
            "open_questions due: missing `--exit <M0..M8>`\n{USAGE}"
        );
        return Err(2);
    };
    let root = opts.root.unwrap_or_else(workspace_root);
    let reg = match load_register(&root) {
        Ok(r) => r,
        Err(e) => return emit_error(opts.json, &e, stdout, stderr),
    };
    let report = match due(&root, &reg, exit) {
        Ok(r) => r,
        Err(e) => return emit_error(opts.json, &e, stdout, stderr),
    };
    if opts.json {
        emit_canon(stdout, &DueReportJson(&report))
    } else {
        let _ = writeln!(
            stdout,
            "due({exit}): {} rows (answered={}, defaulted={}, silent={})",
            report.entries.len(),
            report.answered_count,
            report.defaulted_count,
            report.silent_count
        );
        for e in &report.entries {
            let _ = writeln!(
                stdout,
                "  {} [{}] owner={}",
                e.id,
                e.reading.as_str(),
                e.owner
            );
        }
        Ok(())
    }
}

fn cli_default<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let opts = match parse_root_and_json(args, false, true, false, true) {
        Ok(o) => o,
        Err(msg) => {
            let _ = writeln!(stderr, "open_questions default: {msg}\n{USAGE}");
            return Err(2);
        }
    };
    let Some(id) = opts.id else {
        let _ = writeln!(stderr, "open_questions default: missing `<id>`\n{USAGE}");
        return Err(2);
    };
    let Some(exit) = opts.exit else {
        let _ = writeln!(
            stderr,
            "open_questions default: missing `--exit <M0..M8>`\n{USAGE}"
        );
        return Err(2);
    };
    let root = opts.root.unwrap_or_else(workspace_root);
    let res = match take_default(&root, &id, exit) {
        Ok(r) => r,
        Err(e) => return emit_error(opts.json, &e, stdout, stderr),
    };
    if opts.json {
        emit_canon(stdout, &DefaultActionJson(&res))
    } else {
        let _ = writeln!(
            stdout,
            "defaulted {} at {} -> {} (removed: {})",
            res.id, res.exit, res.adr_path, res.removed_capability
        );
        Ok(())
    }
}

fn cli_defaults_product<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let opts = match parse_root_and_json(args, false, false, false, false) {
        Ok(o) => o,
        Err(msg) => {
            let _ = writeln!(stderr, "open_questions defaults-product: {msg}\n{USAGE}");
            return Err(2);
        }
    };
    let report = defaults_product();
    if opts.json {
        emit_canon(stdout, &DefaultsProductJson(&report))
    } else {
        let _ = writeln!(
            stdout,
            "All-defaults product (exits {}):",
            report.exits_in_default_state.join(", ")
        );
        let _ = writeln!(stdout, "Seven limits:");
        for (idx, lim) in report.seven_limits.iter().enumerate() {
            let _ = writeln!(stdout, "  {}. {lim}", idx + 1);
        }
        let _ = writeln!(stdout, "Six questions that matter most (in due order):");
        for (idx, q) in report.six_that_matter.iter().enumerate() {
            let _ = writeln!(
                stdout,
                "  {}. {} ({}) — {}",
                idx + 1,
                q.id,
                q.due_when,
                q.default_cost
            );
        }
        Ok(())
    }
}

/// The exit check `owner-calendar` (`N40-35`) in the contract of the attached checks: one JSON
/// object, and exit code 0 whenever the check ran, whatever it found.
fn cli_calendar<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let parsed = parse_root_and_json(args, false, false, false, true).and_then(|opts| {
        let raw = opts.id.as_deref().unwrap_or("");
        Milestone::parse(raw)
            .map(|exit| (exit, opts.root.clone(), opts.json))
            .ok_or_else(|| format!("expected a milestone M0..M8, got `{raw}`"))
    });
    let (exit, root, json) = match parsed {
        Ok(p) => p,
        Err(msg) => {
            let _ = writeln!(stderr, "open_questions calendar: {msg}\n{USAGE}");
            return Err(2);
        }
    };
    let root = root.unwrap_or_else(workspace_root);
    let payload = match owner_input::evaluate(&root, exit) {
        Ok(p) => p,
        Err(e) => return emit_error(false, &e, stdout, stderr),
    };
    if json {
        let line = payload.to_canonical_json().map_err(|e| {
            let _ = writeln!(stderr, "open_questions calendar: {e}");
            1u8
        })?;
        let _ = writeln!(stdout, "{line}");
    } else {
        let _ = writeln!(stdout, "{}", payload.section);
        for block in &payload.blocks {
            let _ = writeln!(stdout, "blocks: {}: {}", block.id, block.reason);
        }
    }
    Ok(())
}

fn cli_printout<W1: Write, W2: Write>(
    args: &[String],
    stdout: &mut W1,
    stderr: &mut W2,
) -> Result<(), u8> {
    let opts = match parse_root_and_json(args, false, false, true, false) {
        Ok(o) => o,
        Err(msg) => {
            let _ = writeln!(stderr, "open_questions printout: {msg}\n{USAGE}");
            return Err(2);
        }
    };
    let root = opts.root.unwrap_or_else(workspace_root);
    let reg = match load_register(&root) {
        Ok(r) => r,
        Err(e) => return emit_error(opts.json, &e, stdout, stderr),
    };
    if opts.check {
        if let Err(e) = check_printout_matches(&root) {
            return emit_error(opts.json, &e, stdout, stderr);
        }
        if let Err(e) = check_lock_matches(&root, &reg, None) {
            return emit_error(opts.json, &e, stdout, stderr);
        }
        if opts.json {
            return emit_canon(stdout, &PrintoutJson { wrote: false });
        }
        let _ = writeln!(stdout, "open_questions printout: up to date");
        return Ok(());
    }

    let md = render_open_questions_markdown(&reg);
    let existing_lock = match OpenLock::load_optional(&root) {
        Ok(l) => l,
        Err(e) => return emit_error(opts.json, &e, stdout, stderr),
    };
    let lock_toml = match render_open_lock(Some(&existing_lock), &reg) {
        Ok(s) => s,
        Err(e) => return emit_error(opts.json, &e, stdout, stderr),
    };

    if opts.write {
        let md_path = root.join(OPEN_PRINTOUT_PATH);
        if let Some(p) = md_path.parent() {
            let _ = fs::create_dir_all(p);
        }
        if let Err(e) = fs::write(&md_path, md.as_bytes()) {
            let err = OpenLoadError::new(
                OPEN_PRINTOUT_PATH,
                None,
                1,
                HarnessReason::OpenRuleBroken,
                format!("write failed: {e}"),
            );
            return emit_error(opts.json, &err, stdout, stderr);
        }
        let lock_path = root.join(OPEN_LOCK_PATH);
        if let Some(p) = lock_path.parent() {
            let _ = fs::create_dir_all(p);
        }
        if let Err(e) = fs::write(&lock_path, lock_toml.as_bytes()) {
            let err = OpenLoadError::new(
                OPEN_LOCK_PATH,
                None,
                9,
                HarnessReason::OpenRuleBroken,
                format!("write failed: {e}"),
            );
            return emit_error(opts.json, &err, stdout, stderr);
        }
        if opts.json {
            return emit_canon(stdout, &PrintoutJson { wrote: true });
        }
        let _ = writeln!(stdout, "wrote {OPEN_PRINTOUT_PATH} and {OPEN_LOCK_PATH}");
        Ok(())
    } else if opts.json {
        emit_canon(stdout, &PrintoutJson { wrote: false })
    } else {
        let _ = write!(stdout, "{md}");
        Ok(())
    }
}

// ============================================================================
// Canonical JSON serializers (strictly ascending UTF-8 key order)
// ============================================================================

struct ErrorJson<'a>(&'a OpenLoadError);

impl Canonical for ErrorJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("file", &self.0.file)?;
            o.str("message", &self.0.message)?;
            o.bool("ok", false)?;
            o.str("reason", self.0.reason.as_str())?;
            match &self.0.row {
                Some(r) => o.str("row", r)?,
                None => o.null("row")?,
            }
            o.int53("rule", i64::from(self.0.rule))?;
            Ok(())
        })
    }
}

struct CheckJson<'a> {
    row_count: usize,
    complete: bool,
    completeness: Option<&'a CompletenessReport>,
}

impl Canonical for CheckJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            if let Some(c) = self.completeness {
                o.int53("adopted_count", c.adopted_count as i64)?;
            }
            o.bool("complete", self.complete)?;
            if let Some(c) = self.completeness {
                o.member("confirmed_checked", |v| {
                    v.array(|a| {
                        for id in &c.confirmed_checked {
                            a.push_str(id);
                        }
                        Ok(())
                    })
                })?;
            }
            o.bool("ok", true)?;
            o.int53("row_count", self.row_count as i64)?;
            if let Some(c) = self.completeness {
                o.member("settled_checked", |v| {
                    v.array(|a| {
                        for id in &c.settled_checked {
                            a.push_str(id);
                        }
                        Ok(())
                    })
                })?;
                o.int53("subsystem_table_count", c.subsystem_table_count as i64)?;
            }
            Ok(())
        })
    }
}

struct DueEntryJson<'a>(&'a DueEntry);

impl Canonical for DueEntryJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            match &self.0.adr {
                Some(a) => o.str("adr", a)?,
                None => o.null("adr")?,
            }
            o.str("deadline", &self.0.deadline)?;
            o.str("id", &self.0.id)?;
            o.member("open_obligations", |v| {
                v.array(|a| {
                    for ob in &self.0.open_obligations {
                        a.push_str(ob);
                    }
                    Ok(())
                })
            })?;
            match self.0.open_obligations_count {
                Some(n) => o.int53("open_obligations_count", n as i64)?,
                None => o.null("open_obligations_count")?,
            }
            o.str("owner", &self.0.owner)?;
            o.str("reading", self.0.reading.as_str())?;
            match &self.0.removed_capability {
                Some(cap) => o.str("removed_capability", cap)?,
                None => o.null("removed_capability")?,
            }
            o.str("status", self.0.status.as_str())?;
            Ok(())
        })
    }
}

struct DueReportJson<'a>(&'a DueReport);

impl Canonical for DueReportJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.int53("answered", self.0.answered_count as i64)?;
            o.int53("defaulted", self.0.defaulted_count as i64)?;
            o.member("entries", |v| {
                v.array(|a| {
                    for e in &self.0.entries {
                        a.push_term(&DueEntryJson(e))?;
                    }
                    Ok(())
                })
            })?;
            o.str("exit", self.0.exit.as_str())?;
            o.bool("ok", true)?;
            o.int53("silent", self.0.silent_count as i64)?;
            Ok(())
        })
    }
}

struct DefaultActionJson<'a>(&'a DefaultActionResult);

impl Canonical for DefaultActionJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("adr_path", &self.0.adr_path)?;
            o.str("exit", self.0.exit.as_str())?;
            o.member("gates_affected", |v| {
                v.array(|a| {
                    for g in &self.0.gates_affected {
                        a.push_str(g);
                    }
                    Ok(())
                })
            })?;
            o.str("id", &self.0.id)?;
            o.bool("ok", true)?;
            o.member("per_row_obligations", |v| {
                v.array(|a| {
                    for ob in &self.0.per_row_obligations {
                        a.push_str(ob);
                    }
                    Ok(())
                })
            })?;
            o.str("removed_capability", &self.0.removed_capability)?;
            o.str("result_label", &self.0.result_label)?;
            o.str("status_after", self.0.status_after.as_str())?;
            Ok(())
        })
    }
}

struct PriorityQuestionJson<'a>(&'a PriorityQuestion);

impl Canonical for PriorityQuestionJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("default_cost", self.0.default_cost)?;
            o.str("due_when", self.0.due_when)?;
            o.str("id", self.0.id)?;
            Ok(())
        })
    }
}

struct DefaultsProductJson<'a>(&'a DefaultsProductReport);

impl Canonical for DefaultsProductJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.member("exits_in_default_state", |v| {
                v.array(|a| {
                    for m in &self.0.exits_in_default_state {
                        a.push_str(m);
                    }
                    Ok(())
                })
            })?;
            o.bool("ok", true)?;
            o.member("seven_limits", |v| {
                v.array(|a| {
                    for lim in &self.0.seven_limits {
                        a.push_str(lim);
                    }
                    Ok(())
                })
            })?;
            o.member("six_that_matter", |v| {
                v.array(|a| {
                    for q in &self.0.six_that_matter {
                        a.push_term(&PriorityQuestionJson(q))?;
                    }
                    Ok(())
                })
            })?;
            Ok(())
        })
    }
}

struct PrintoutJson {
    wrote: bool,
}

impl Canonical for PrintoutJson {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("lock_path", OPEN_LOCK_PATH)?;
            o.bool("ok", true)?;
            o.str("printout_path", OPEN_PRINTOUT_PATH)?;
            o.bool("wrote", self.wrote)?;
            Ok(())
        })
    }
}

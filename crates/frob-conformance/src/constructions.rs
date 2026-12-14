#![deny(unsafe_code)]

//! Mathematical construction register (`C-01`..`C-40`), contract template shape &
//! reading-rule validators, D-2 four-obligation check, grace rule, cross-registry
//! verification, exit-review template check, and G0 receipt builder (`N10a-01`, §9 D-2, §10).
//!
//! Determinism class D0 (pure file reads, string/integer logic, BLAKE3 content hash).
//! Prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_core::evidence::DetClass;
use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Fields, Spanned, Table, Value};
use frob_core::stack::{BUILD_IDENTITY_MODE, BUILT_UNDER};
use frob_core::testkit::registry::{
    ControlState, Controls, KNOWN_ANSWERS_PATH, KnownAnswers, root as default_workspace_root,
};

use crate::controls::CONTROLS_PATH;
use crate::gates_v0::{GATES_PATH, GatePartStatus, GateRegistry, parse_milestone_num};
use crate::tiers::receipt::{
    GAUNTLET_RECEIPT_SCHEMA, GauntletReceipt, ReceiptCounts, ReceiptEntry, ReceiptError,
    ReceiptMeasured, write_receipt,
};
use crate::tiers::{Site, Tier};

/// Workspace-relative path of the construction register (`frob.constructions/1`).
pub const CONSTRUCTIONS_PATH: &str = "crates/frob-conformance/registry/constructions.toml";

/// Expected top-level schema identifier for `constructions.toml`.
pub const CONSTRUCTIONS_SCHEMA: &str = "frob.constructions/1";

/// Workspace-relative path of the contract template (`N10a-01` §5).
pub const CONTRACT_TEMPLATE_PATH: &str = "docs/math/TEMPLATE.md";

/// Workspace-relative path of the exit-review template (`N10a-01` §8, `N40-05` §4).
pub const EXIT_TEMPLATE_PATH: &str = "docs/delivery/exits/TEMPLATE.md";

/// Workspace-relative path of the verb registry (`N32a-02`).
pub const VERBS_PATH: &str = "registries/verbs.toml";

/// Workspace-relative path of the milestone registry (`N40-06`).
pub const MILESTONES_PATH: &str = "registries/milestones.toml";

/// Workspace-relative path of the theorem-card registry (`N12-06`; optional until N12-06 lands).
pub const THEOREMS_PATH: &str = "registries/compendium/theorems.toml";

/// Exact vocabulary review question mandated in the exit-review template (`N10a-01` §8).
pub const VOCABULARY_REVIEW_QUESTION: &str = "is a theorem of the named theory used here?";

/// Closed set of allowed evidence / proof classes in a construction statement table (`N10a-01` §5).
pub const ALLOWED_PROOF_CLASSES: &[&str] = &["Proved", "Certified", "Tested", "Estimated"];

/// Closed set of construction tiers.
pub const ALLOWED_TIERS: &[&str] = &["S", "F", "M"];

/// Required ten section titles of `docs/math/C-nn.md` in strict order (`N10a-01` §5).
pub const REQUIRED_CONTRACT_SECTIONS: &[(usize, &str, &[&str])] = &[
    (1, "Object and definitions", &["object", "definition"]),
    (2, "What it replaces and the payoff", &["replace", "payoff"]),
    (3, "Conventions fixed", &["convention"]),
    (4, "Statements", &["statement"]),
    (5, "Formulas", &["formula"]),
    (
        6,
        "Fixtures and known answers",
        &["fixture", "known answer"],
    ),
    (
        7,
        "Failure cases, refusals and the retirement condition",
        &["failure", "refusal", "retirement"],
    ),
    (
        8,
        "What it does not claim",
        &["does not claim", "not claim"],
    ),
    (9, "Foundations", &["foundation"]),
    (10, "Implementation map", &["implementation"]),
];

/// Canonical identity row from §10 / `N10a-01` §2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanonicalConstruction {
    pub id: &'static str,
    pub title: &'static str,
    pub tier: &'static [&'static str],
    pub chapters: &'static [&'static str],
    pub crates: &'static [&'static str],
}

/// The forty fixed constructions `C-01`..`C-40` (FACT: §10 table).
pub const CANONICAL_CONSTRUCTIONS: &[CanonicalConstruction] = &[
    CanonicalConstruction {
        id: "C-01",
        title: "Configuration is a Lie group, and joints are subgroups",
        tier: &["S", "F"],
        chapters: &["13", "14"],
        crates: &["frob-lie", "frob-model"],
    },
    CanonicalConstruction {
        id: "C-02",
        title: "The frame groupoid and typed spatial algebra",
        tier: &["S"],
        chapters: &["13"],
        crates: &["frob-lie"],
    },
    CanonicalConstruction {
        id: "C-03",
        title: "Inertia lives on a cone",
        tier: &["S", "F"],
        chapters: &["13", "14"],
        crates: &["frob-lie", "frob-model"],
    },
    CanonicalConstruction {
        id: "C-04",
        title: "Dynamics is the Euler–Poincaré equation on a tree",
        tier: &["S"],
        chapters: &["16"],
        crates: &["frob-dyn"],
    },
    CanonicalConstruction {
        id: "C-05",
        title: "Time stepping stays on the group",
        tier: &["S", "F"],
        chapters: &["16"],
        crates: &["frob-lie", "frob-dyn"],
    },
    CanonicalConstruction {
        id: "C-06",
        title: "Contact is a cone program in the dual algebra",
        tier: &["S", "F"],
        chapters: &["18"],
        crates: &["frob-algebra", "frob-contact"],
    },
    CanonicalConstruction {
        id: "C-07",
        title: "Wheels are a distribution, and maneuvering is a Lie bracket",
        tier: &["S", "F"],
        chapters: &["18", "28"],
        crates: &["frob-contact", "frob-analyze"],
    },
    CanonicalConstruction {
        id: "C-08",
        title: "Locomotion is holonomy",
        tier: &["F"],
        chapters: &["28"],
        crates: &["frob-analyze"],
    },
    CanonicalConstruction {
        id: "C-09",
        title: "A morphology has two symmetry groups",
        tier: &["S", "F"],
        chapters: &["13", "23"],
        crates: &["frob-algebra", "frob-learn"],
    },
    CanonicalConstruction {
        id: "C-10",
        title: "Gaits are subgroups, and their timing is max-plus linear",
        tier: &["F"],
        chapters: &["22"],
        crates: &["frob-algebra", "frob-gait"],
    },
    CanonicalConstruction {
        id: "C-11",
        title: "Kinematics is algebraic geometry",
        tier: &["S", "F", "M"],
        chapters: &["13", "28"],
        crates: &["frob-lie", "frob-analyze"],
    },
    CanonicalConstruction {
        id: "C-12",
        title: "A robot is a composition over typed ports",
        tier: &["F"],
        chapters: &["14"],
        crates: &["frob-design", "frob-model"],
    },
    CanonicalConstruction {
        id: "C-13",
        title: "Estimation and control live on groups",
        tier: &["S", "F"],
        chapters: &["22"],
        crates: &["frob-control"],
    },
    CanonicalConstruction {
        id: "C-14",
        title: "Kernels are derived, typed by dimension, and carry certificates",
        tier: &["F"],
        chapters: &["21"],
        crates: &["frob-kir"],
    },
    CanonicalConstruction {
        id: "C-15",
        title: "Evidence is a test martingale",
        tier: &["S"],
        chapters: &["24", "28"],
        crates: &["frob-arena"],
    },
    CanonicalConstruction {
        id: "C-16",
        title: "A gait is a hybrid orbit: saltation, return maps, labeled derivatives",
        tier: &["F"],
        chapters: &["16", "22"],
        crates: &["frob-dyn", "frob-gait"],
    },
    CanonicalConstruction {
        id: "C-17",
        title: "A mission is a quantified set of designs",
        tier: &["F"],
        chapters: &["25"],
        crates: &["frob-mission"],
    },
    CanonicalConstruction {
        id: "C-18",
        title: "Assumptions form a lattice, and verdicts have polarity",
        tier: &["F"],
        chapters: &["25", "28"],
        crates: &["frob-mission"],
    },
    CanonicalConstruction {
        id: "C-19",
        title: "Information has a clock: causal policies and indistinguishability",
        tier: &["S", "F"],
        chapters: &["20", "25"],
        crates: &["frob-sense", "frob-mission"],
    },
    CanonicalConstruction {
        id: "C-20",
        title: "Observability is a Gramian modulo a gauge",
        tier: &["S"],
        chapters: &["20", "22"],
        crates: &["frob-sense", "frob-analyze"],
    },
    CanonicalConstruction {
        id: "C-21",
        title: "Designs are canonical up to the similarity group",
        tier: &["S", "F"],
        chapters: &["14", "17"],
        crates: &["frob-model", "frob-phylum"],
    },
    CanonicalConstruction {
        id: "C-22",
        title: "A campaign is quotiented by symmetry orbits",
        tier: &["S", "F"],
        chapters: &["17", "28"],
        crates: &["frob-algebra", "frob-phylum"],
    },
    CanonicalConstruction {
        id: "C-23",
        title: "A family policy is a section, and edits transport it",
        tier: &["F"],
        chapters: &["23"],
        crates: &["frob-learn"],
    },
    CanonicalConstruction {
        id: "C-24",
        title: "A geometric-algebra policy on the kinematic tree",
        tier: &["M"],
        chapters: &["23"],
        crates: &["frob-learn"],
    },
    CanonicalConstruction {
        id: "C-25",
        title: "Fidelity tiers are coupled estimators",
        tier: &["S", "F"],
        chapters: &["24", "28"],
        crates: &["frob-arena"],
    },
    CanonicalConstruction {
        id: "C-26",
        title: "Rungs are trusted by rank agreement and conformal margins",
        tier: &["F"],
        chapters: &["28"],
        crates: &["frob-opt"],
    },
    CanonicalConstruction {
        id: "C-27",
        title: "Rare failures: bounded weights certify, splitting explores",
        tier: &["S", "F"],
        chapters: &["26"],
        crates: &["frob-nemesis"],
    },
    CanonicalConstruction {
        id: "C-28",
        title: "A failure has a minimal counterexample world",
        tier: &["F"],
        chapters: &["26"],
        crates: &["frob-nemesis"],
    },
    CanonicalConstruction {
        id: "C-29",
        title: "A deterministic forkable simulator is a causal model",
        tier: &["S"],
        chapters: &["27"],
        crates: &["frob-autopsy"],
    },
    CanonicalConstruction {
        id: "C-30",
        title: "Requirements are temporal logic over unit-normalized predicates",
        tier: &["S"],
        chapters: &["24"],
        crates: &["frob-spec"],
    },
    CanonicalConstruction {
        id: "C-31",
        title: "Safety is an energy budget first, a filter second",
        tier: &["F", "M"],
        chapters: &["22"],
        crates: &["frob-shield"],
    },
    CanonicalConstruction {
        id: "C-32",
        title: "Region certificates and dual witnesses of infeasibility",
        tier: &["F"],
        chapters: &["25"],
        crates: &["frob-mission", "frob-cert"],
    },
    CanonicalConstruction {
        id: "C-33",
        title: "Clearance is certified from both sides",
        tier: &["F"],
        chapters: &["19"],
        crates: &["frob-scene"],
    },
    CanonicalConstruction {
        id: "C-34",
        title: "Linkage synthesis: an exact bounded lane and a continuation lane",
        tier: &["F", "M"],
        chapters: &["28"],
        crates: &["frob-synth"],
    },
    CanonicalConstruction {
        id: "C-35",
        title: "Structure and life: topology, fatigue, tolerance",
        tier: &["F"],
        chapters: &["31"],
        crates: &["frob-foundry"],
    },
    CanonicalConstruction {
        id: "C-36",
        title: "The trapezoidal variational step and the discrete nonholonomic step",
        tier: &["F", "S"],
        chapters: &["16"],
        crates: &["frob-dyn"],
    },
    CanonicalConstruction {
        id: "C-37",
        title: "The four-dimensional contact cone and joint-level rows",
        tier: &["S"],
        chapters: &["18", "15"],
        crates: &["frob-contact", "frob-actuate"],
    },
    CanonicalConstruction {
        id: "C-38",
        title: "Actuators are port-Hamiltonian with a thermal node",
        tier: &["S"],
        chapters: &["15"],
        crates: &["frob-actuate"],
    },
    CanonicalConstruction {
        id: "C-39",
        title: "The value of an experiment, and the design of a probe",
        tier: &["S", "F"],
        chapters: &["28", "30"],
        crates: &["frob-opt", "frob-ground"],
    },
    CanonicalConstruction {
        id: "C-40",
        title: "Dominance is unreachability in a product system",
        tier: &["F"],
        chapters: &["25"],
        crates: &["frob-mission"],
    },
];

/// Lifecycle status of one `[[construction]]` record (`N10a-01` §1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConstructionStatus {
    Active,
    Parked,
    Rejected,
    Retired,
}

impl ConstructionStatus {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "active" => Some(Self::Active),
            "parked" => Some(Self::Parked),
            "rejected" => Some(Self::Rejected),
            "retired" => Some(Self::Retired),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Parked => "parked",
            Self::Rejected => "rejected",
            Self::Retired => "retired",
        }
    }
}

/// D-2 obligation #3: failing test and its registered negative control.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FailingTest {
    pub test: String,
    pub control: String,
}

/// D-2 obligation #4: measured payoff or milestone by which it is measured.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Payoff {
    pub gate: String,
    pub measured: String,
    pub by: String,
}

/// One parsed `[[construction]]` record from `constructions.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstructionRow {
    pub id: String,
    pub title: String,
    pub tier: Vec<String>,
    pub chapters: Vec<String>,
    pub crates: Vec<String>,
    pub contract: String,
    pub status: ConstructionStatus,
    pub rust_type: String,
    pub verb: String,
    pub failing_test: FailingTest,
    pub payoff: Payoff,
    pub statements: Vec<String>,
    pub known_answers: Vec<String>,
    pub cards: Vec<String>,
    pub gates: Vec<String>,
    pub pilot: Vec<String>,
    pub generic_comparator: String,
    pub retired_when: String,
    pub reason: Option<String>,
    pub adr: Option<String>,
}

/// Parsed `constructions.toml` register together with its content BLAKE3 digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstructionRegister {
    pub rows: Vec<ConstructionRow>,
    pub content_blake3: String,
}

impl ConstructionRegister {
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&ConstructionRow> {
        self.rows.iter().find(|r| r.id == id)
    }
}

/// Parse or load error for `constructions.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstructionLoadError {
    pub file: String,
    pub row: Option<String>,
    pub message: String,
}

impl ConstructionLoadError {
    fn new(file: &str, row: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            file: file.to_owned(),
            row: row.map(str::to_owned),
            message: message.into(),
        }
    }
}

impl fmt::Display for ConstructionLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.row {
            Some(r) => write!(f, "{}: construction `{r}`: {}", self.file, self.message),
            None => write!(f, "{}: {}", self.file, self.message),
        }
    }
}

impl std::error::Error for ConstructionLoadError {}

/// Typed reason codes emitted by the D-2 register, contract, and reading-rule checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum D2Reason {
    IdentityMismatch,
    MissingConstruction,
    DuplicateConstruction,
    OutOfOrderConstruction,
    UnexpectedConstruction,
    MissingRustType,
    UnresolvedRustType,
    MissingVerb,
    UnknownVerb,
    MissingFailingTest,
    UnresolvedFailingTest,
    MissingControl,
    UnknownControl,
    ControlNotRunnable,
    UncaughtControl,
    MissingPayoff,
    UnknownGate,
    InvalidMilestone,
    PayoffOverdue,
    ParkedMissingReason,
    MissingContract,
    ContractSectionMissing,
    ContractSectionOrder,
    MissingStatementInContract,
    InvalidProofClass,
    ForbiddenVerifiedWord,
    FixtureUntaggedNumber,
    UnlabeledThreshold,
    FoundationMissingRepo,
    FoundationMissingPath,
    FoundationMissingPin,
    FoundationMissingDate,
    FoundationMissingAdmission,
    UnknownKnownAnswer,
    KnownAnswerWrongConstruction,
    MissingTheoremsRegistry,
    UnknownTheoremCard,
    ExitTemplateMissing,
    ExitTemplateMissingVocabQuestion,
    ExitTemplateMissingD2Summary,
}

impl D2Reason {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IdentityMismatch => "identity-mismatch",
            Self::MissingConstruction => "missing-construction",
            Self::DuplicateConstruction => "duplicate-construction",
            Self::OutOfOrderConstruction => "out-of-order-construction",
            Self::UnexpectedConstruction => "unexpected-construction",
            Self::MissingRustType => "missing-rust-type",
            Self::UnresolvedRustType => "unresolved-rust-type",
            Self::MissingVerb => "missing-verb",
            Self::UnknownVerb => "unknown-verb",
            Self::MissingFailingTest => "missing-failing-test",
            Self::UnresolvedFailingTest => "unresolved-failing-test",
            Self::MissingControl => "missing-control",
            Self::UnknownControl => "unknown-control",
            Self::ControlNotRunnable => "control-not-runnable",
            Self::UncaughtControl => "uncaught-control",
            Self::MissingPayoff => "missing-payoff",
            Self::UnknownGate => "unknown-gate",
            Self::InvalidMilestone => "invalid-milestone",
            Self::PayoffOverdue => "payoff-overdue",
            Self::ParkedMissingReason => "parked-missing-reason",
            Self::MissingContract => "missing-contract",
            Self::ContractSectionMissing => "contract-section-missing",
            Self::ContractSectionOrder => "contract-section-order",
            Self::MissingStatementInContract => "missing-statement-in-contract",
            Self::InvalidProofClass => "invalid-proof-class",
            Self::ForbiddenVerifiedWord => "forbidden-verified-word",
            Self::FixtureUntaggedNumber => "fixture-untagged-number",
            Self::UnlabeledThreshold => "unlabeled-threshold",
            Self::FoundationMissingRepo => "foundation-missing-repo",
            Self::FoundationMissingPath => "foundation-missing-path",
            Self::FoundationMissingPin => "foundation-missing-pin",
            Self::FoundationMissingDate => "foundation-missing-date",
            Self::FoundationMissingAdmission => "foundation-missing-admission",
            Self::UnknownKnownAnswer => "unknown-known-answer",
            Self::KnownAnswerWrongConstruction => "known-answer-wrong-construction",
            Self::MissingTheoremsRegistry => "missing-theorems-registry",
            Self::UnknownTheoremCard => "unknown-theorem-card",
            Self::ExitTemplateMissing => "exit-template-missing",
            Self::ExitTemplateMissingVocabQuestion => "exit-template-missing-vocab-question",
            Self::ExitTemplateMissingD2Summary => "exit-template-missing-d2-summary",
        }
    }
}

impl fmt::Display for D2Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One typed D-2 diagnostic naming the subject (`C-nn` or path), field, reason, and detail.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct D2Finding {
    pub subject: String,
    pub field: String,
    pub reason: D2Reason,
    pub detail: String,
}

impl fmt::Display for D2Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] {} ({}): {}",
            self.reason.as_str(),
            self.subject,
            self.field,
            self.detail
        )
    }
}

/// One row reported as `pending` under the grace rule (`N10a-01` §7 step 6).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PendingConstruction {
    pub id: String,
    pub first_milestone: Option<String>,
    pub missing_fields: Vec<String>,
}

/// Options governing a D-2 check pass.
#[derive(Debug, Clone)]
pub struct CheckOptions {
    /// Current milestone (`M0`..`M8`) at which due/pending/overdue obligations are evaluated.
    pub current_milestone: u32,
    /// When `true`, enforce the exact 40-row `C-01`..`C-40` canonical identity table.
    /// Synthetic single-row unit tests set this to `false`.
    pub require_full_canonical_table: bool,
    /// When `true`, require `docs/delivery/exits/TEMPLATE.md` to exist and contain
    /// the vocabulary review question and D-2 summary.
    pub check_exit_template: bool,
    /// Milestones that have already exited (used to detect overdue `payoff.by`).
    pub exited_milestones: BTreeSet<u32>,
}

impl CheckOptions {
    /// Options for evaluating a live workspace or `FROB_LINT_ROOT` tree.
    #[must_use]
    pub fn for_tree(root: &Path) -> Self {
        let exited = detect_exited_milestones(root);
        let current = detect_current_milestone(root, &exited);
        Self {
            current_milestone: current,
            require_full_canonical_table: true,
            check_exit_template: true,
            exited_milestones: exited,
        }
    }

    /// Options for a synthetic unit test evaluated at milestone `M<n>`.
    #[must_use]
    pub fn synthetic(current_milestone: u32) -> Self {
        Self {
            current_milestone,
            require_full_canonical_table: false,
            check_exit_template: false,
            exited_milestones: BTreeSet::new(),
        }
    }
}

/// Deterministic report returned by [`check_register`] (class D0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct D2Report {
    pub register_blake3: String,
    pub current_milestone: String,
    pub total_rows: usize,
    pub active_discharged: usize,
    pub pending: Vec<PendingConstruction>,
    pub inactive_rows: usize,
    pub findings: Vec<D2Finding>,
}

impl D2Report {
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.findings.is_empty()
    }

    #[must_use]
    pub fn failing_constructions(&self) -> usize {
        self.findings
            .iter()
            .map(|f| f.subject.as_str())
            .collect::<BTreeSet<_>>()
            .len()
    }

    #[must_use]
    pub fn format_summary(&self) -> String {
        let mut out = format!(
            "d2_summary: milestone={} rows={} active={} pending={} inactive={} failing={} register_blake3={}\n",
            self.current_milestone,
            self.total_rows,
            self.active_discharged,
            self.pending.len(),
            self.inactive_rows,
            self.failing_constructions(),
            self.register_blake3,
        );
        for p in &self.pending {
            let ms = p.first_milestone.as_deref().unwrap_or("unscheduled");
            out.push_str(&format!(
                "  PENDING {} (due {}): {}\n",
                p.id,
                ms,
                p.missing_fields.join(", ")
            ));
        }
        for f in &self.findings {
            out.push_str(&format!("  FAIL {f}\n"));
        }
        out
    }
}

/// Resolve the workspace root, honoring `FROB_LINT_ROOT` when set (`N10a-01` §7, `NAB-02`).
#[must_use]
pub fn lint_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_LINT_ROOT").filter(|v| !v.is_empty()) {
        return PathBuf::from(ov);
    }
    default_workspace_root().expect("locate workspace root via franken-stack.lock")
}

/// Compute lowercase 64-hex BLAKE3 content hash of raw `constructions.toml` bytes (D0).
#[must_use]
pub fn register_content_hash(bytes: &[u8]) -> String {
    hash_blob(bytes).to_hex()
}

/// Load and strictly parse `crates/frob-conformance/registry/constructions.toml` under `root`.
pub fn load_constructions(root: &Path) -> Result<ConstructionRegister, ConstructionLoadError> {
    let path = root.join(CONSTRUCTIONS_PATH);
    let bytes = fs::read(&path).map_err(|e| {
        ConstructionLoadError::new(
            CONSTRUCTIONS_PATH,
            None,
            format!("failed to read `{}`: {e}", path.display()),
        )
    })?;
    parse_constructions_bytes(&bytes, CONSTRUCTIONS_PATH)
}

/// Strictly parse `frob.constructions/1` bytes via `frob_core::registry::toml`
/// (rejecting any unknown field, missing required field, invalid tier, or invalid status).
pub fn parse_constructions_bytes(
    bytes: &[u8],
    file: &str,
) -> Result<ConstructionRegister, ConstructionLoadError> {
    let content_blake3 = register_content_hash(bytes);
    let root = toml::parse(bytes)
        .map_err(|e| ConstructionLoadError::new(file, None, e.with_path(file)))?;
    let mut top = Fields::new(root, "root");
    let schema = top
        .require_str("schema")
        .map_err(|e| ConstructionLoadError::new(file, None, e.with_path(file)))?;
    if schema != CONSTRUCTIONS_SCHEMA {
        return Err(top.fail(ConstructionLoadError::new(
            file,
            None,
            format!("unexpected schema `{schema}` (expected `{CONSTRUCTIONS_SCHEMA}`)"),
        )));
    }
    let items = top
        .require_array("construction")
        .map_err(|e| ConstructionLoadError::new(file, None, e.with_path(file)))?;
    top.finish()
        .map_err(|e| ConstructionLoadError::new(file, None, e.with_path(file)))?;

    let mut rows = Vec::with_capacity(items.len());
    for (idx, sp) in items.into_iter().enumerate() {
        let label = format!("construction[{idx}]");
        let Value::Table(tbl) = sp.value else {
            return Err(ConstructionLoadError::new(
                file,
                Some(&label),
                format!("expected table, found {}", sp.value.type_name()),
            ));
        };
        rows.push(parse_construction_row(tbl, file, &label)?);
    }

    Ok(ConstructionRegister {
        rows,
        content_blake3,
    })
}

fn take_str_vec(
    f: &mut Fields,
    key: &str,
    file: &str,
    row_label: &str,
) -> Result<Vec<String>, ConstructionLoadError> {
    let arr: Vec<Spanned<Value>> = f
        .require_array(key)
        .map_err(|e| ConstructionLoadError::new(file, Some(row_label), e.with_path(file)))?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.into_iter().enumerate() {
        let Value::Str(s) = item.value else {
            return Err(f.fail(ConstructionLoadError::new(
                file,
                Some(row_label),
                format!(
                    "`{key}[{idx}]` expected string, found {}",
                    item.value.type_name()
                ),
            )));
        };
        out.push(s);
    }
    Ok(out)
}

fn parse_construction_row(
    tbl: Table,
    file: &str,
    fallback_label: &str,
) -> Result<ConstructionRow, ConstructionLoadError> {
    let row_label = tbl
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_label)
        .to_owned();
    let mut f = Fields::new(tbl, format!("construction[{row_label}]"));

    let id = f
        .require_str("id")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    let title = f
        .require_str("title")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    let tier = take_str_vec(&mut f, "tier", file, &row_label)?;
    for t in &tier {
        if !ALLOWED_TIERS.contains(&t.as_str()) {
            return Err(f.fail(ConstructionLoadError::new(
                file,
                Some(&row_label),
                format!("unknown tier `{t}` (expected subset of S, F, M)"),
            )));
        }
    }
    let chapters = take_str_vec(&mut f, "chapters", file, &row_label)?;
    let crates = take_str_vec(&mut f, "crates", file, &row_label)?;
    let contract = f
        .require_str("contract")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    let status_raw = f
        .require_str("status")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    let Some(status) = ConstructionStatus::parse(&status_raw) else {
        return Err(f.fail(ConstructionLoadError::new(
            file,
            Some(&row_label),
            format!("unknown status `{status_raw}` (expected active|parked|rejected|retired)"),
        )));
    };
    let rust_type = f
        .require_str("rust_type")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    let verb = f
        .require_str("verb")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;

    let ft_tbl = f
        .require_table("failing_test")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    let mut ftf = Fields::new(ft_tbl, format!("construction[{row_label}].failing_test"));
    let ft_test = ftf
        .require_str("test")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    let ft_control = ftf
        .require_str("control")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    ftf.finish()
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;

    let po_tbl = f
        .require_table("payoff")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    let mut pof = Fields::new(po_tbl, format!("construction[{row_label}].payoff"));
    let po_gate = pof
        .require_str("gate")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    let po_measured = pof
        .require_str("measured")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    let po_by = pof
        .require_str("by")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    pof.finish()
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;

    let statements = take_str_vec(&mut f, "statements", file, &row_label)?;
    let known_answers = take_str_vec(&mut f, "known_answers", file, &row_label)?;
    let cards = take_str_vec(&mut f, "cards", file, &row_label)?;
    let gates = take_str_vec(&mut f, "gates", file, &row_label)?;
    let pilot = take_str_vec(&mut f, "pilot", file, &row_label)?;
    let generic_comparator = f
        .require_str("generic_comparator")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    let retired_when = f
        .require_str("retired_when")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    let reason = f
        .opt_str("reason")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    let adr = f
        .opt_str("adr")
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;
    f.finish()
        .map_err(|e| ConstructionLoadError::new(file, Some(&row_label), e.with_path(file)))?;

    Ok(ConstructionRow {
        id,
        title,
        tier,
        chapters,
        crates,
        contract,
        status,
        rust_type,
        verb,
        failing_test: FailingTest {
            test: ft_test,
            control: ft_control,
        },
        payoff: Payoff {
            gate: po_gate,
            measured: po_measured,
            by: po_by,
        },
        statements,
        known_answers,
        cards,
        gates,
        pilot,
        generic_comparator,
        retired_when,
        reason,
        adr,
    })
}

/// Validate that `reg` contains exactly the 40 canonical constructions `C-01`..`C-40`
/// in order, with no duplicates and exact `title`, `tier`, `chapters`, `crates`.
#[must_use]
pub fn validate_register_identity(reg: &ConstructionRegister) -> Vec<D2Finding> {
    let mut findings = Vec::new();
    let canonical_by_id: BTreeMap<&str, (usize, &CanonicalConstruction)> = CANONICAL_CONSTRUCTIONS
        .iter()
        .enumerate()
        .map(|(idx, c)| (c.id, (idx, c)))
        .collect();

    let mut seen = BTreeSet::new();
    let mut last_idx: Option<usize> = None;

    for row in &reg.rows {
        if !seen.insert(row.id.as_str()) {
            findings.push(D2Finding {
                subject: row.id.clone(),
                field: "id".to_owned(),
                reason: D2Reason::DuplicateConstruction,
                detail: format!("duplicate construction identifier `{}`", row.id),
            });
            continue;
        }
        let Some(&(idx, expected)) = canonical_by_id.get(row.id.as_str()) else {
            findings.push(D2Finding {
                subject: row.id.clone(),
                field: "id".to_owned(),
                reason: D2Reason::UnexpectedConstruction,
                detail: format!(
                    "identifier `{}` is outside the fixed table C-01..C-40",
                    row.id
                ),
            });
            continue;
        };
        if let Some(prev) = last_idx
            && idx <= prev
        {
            findings.push(D2Finding {
                subject: row.id.clone(),
                field: "id".to_owned(),
                reason: D2Reason::OutOfOrderConstruction,
                detail: format!(
                    "construction `{}` appears out of canonical order C-01..C-40",
                    row.id
                ),
            });
        }
        last_idx = Some(idx);

        if row.title != expected.title {
            findings.push(D2Finding {
                subject: row.id.clone(),
                field: "title".to_owned(),
                reason: D2Reason::IdentityMismatch,
                detail: format!(
                    "title `{}` differs from canonical `{}`",
                    row.title, expected.title
                ),
            });
        }
        let tier_refs: Vec<&str> = row.tier.iter().map(String::as_str).collect();
        if tier_refs.as_slice() != expected.tier {
            findings.push(D2Finding {
                subject: row.id.clone(),
                field: "tier".to_owned(),
                reason: D2Reason::IdentityMismatch,
                detail: format!(
                    "tier {:?} differs from canonical {:?}",
                    row.tier, expected.tier
                ),
            });
        }
        let ch_refs: Vec<&str> = row.chapters.iter().map(String::as_str).collect();
        if ch_refs.as_slice() != expected.chapters {
            findings.push(D2Finding {
                subject: row.id.clone(),
                field: "chapters".to_owned(),
                reason: D2Reason::IdentityMismatch,
                detail: format!(
                    "chapters {:?} differs from canonical {:?}",
                    row.chapters, expected.chapters
                ),
            });
        }
        let cr_refs: Vec<&str> = row.crates.iter().map(String::as_str).collect();
        if cr_refs.as_slice() != expected.crates {
            findings.push(D2Finding {
                subject: row.id.clone(),
                field: "crates".to_owned(),
                reason: D2Reason::IdentityMismatch,
                detail: format!(
                    "crates {:?} differs from canonical {:?}",
                    row.crates, expected.crates
                ),
            });
        }
    }

    for expected in CANONICAL_CONSTRUCTIONS {
        if !seen.contains(expected.id) {
            findings.push(D2Finding {
                subject: expected.id.to_owned(),
                field: "id".to_owned(),
                reason: D2Reason::MissingConstruction,
                detail: format!(
                    "canonical construction `{}` is missing from register",
                    expected.id
                ),
            });
        }
    }

    findings
}

/// Load valid active verb names from `registries/verbs.toml` (`[[verb]]` only; ignores `[[retired_name]]`).
pub fn load_verb_names(root: &Path) -> Result<BTreeSet<String>, String> {
    let path = root.join(VERBS_PATH);
    let bytes = fs::read(&path).map_err(|e| format!("read `{}`: {e}", path.display()))?;
    let doc = toml::parse(&bytes).map_err(|e| e.with_path(VERBS_PATH))?;
    let mut names = BTreeSet::new();
    if let Some(Value::Array(verbs)) = doc.get("verb") {
        for item in verbs {
            if let Value::Table(tbl) = &item.value
                && let Some(Value::Str(name)) = tbl.get("name")
                && !name.trim().is_empty()
            {
                names.insert(name.clone());
            }
        }
    }
    Ok(names)
}

/// Load theorem-card IDs from `registries/compendium/theorems.toml` if present.
/// Returns `Ok(None)` when the file does not exist yet (owned by `N12-06`).
pub fn load_theorem_cards(root: &Path) -> Result<Option<BTreeSet<String>>, String> {
    let path = root.join(THEOREMS_PATH);
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(&path).map_err(|e| format!("read `{}`: {e}", path.display()))?;
    let doc = toml::parse(&bytes).map_err(|e| e.with_path(THEOREMS_PATH))?;
    let mut ids = BTreeSet::new();
    for key in ["theorem", "card"] {
        if let Some(Value::Array(rows)) = doc.get(key) {
            for item in rows {
                if let Value::Table(tbl) = &item.value
                    && let Some(Value::Str(id)) = tbl.get("id")
                    && !id.trim().is_empty()
                {
                    ids.insert(id.clone());
                }
            }
        }
    }
    Ok(Some(ids))
}

/// Detect which milestones `M0`..`M8` have already exited according to `registries/milestones.toml`
/// or `docs/delivery/exits/M<n>/EXIT.md`.
#[must_use]
pub fn detect_exited_milestones(root: &Path) -> BTreeSet<u32> {
    let mut exited = BTreeSet::new();
    let ms_path = root.join(MILESTONES_PATH);
    if let Ok(bytes) = fs::read(&ms_path)
        && let Ok(doc) = toml::parse(&bytes)
        && let Some(Value::Array(rows)) = doc.get("milestone")
    {
        for item in rows {
            if let Value::Table(tbl) = &item.value
                && let Some(Value::Str(id)) = tbl.get("id")
                && let Some(num) = parse_milestone_num(id)
            {
                let has_exited = tbl
                    .get("exited")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty());
                let has_record = tbl
                    .get("exit_record")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty());
                if has_exited || has_record {
                    exited.insert(num);
                }
            }
        }
    }
    for n in 0..=8u32 {
        if root
            .join(format!("docs/delivery/exits/M{n}/EXIT.md"))
            .is_file()
        {
            exited.insert(n);
        }
    }
    exited
}

/// Determine the current milestone (`FROB_MILESTONE` override, else highest passed gate/exited
/// milestone, defaulting to `M0`).
#[must_use]
pub fn detect_current_milestone(root: &Path, exited: &BTreeSet<u32>) -> u32 {
    if let Ok(raw) = env::var("FROB_MILESTONE")
        && let Some(num) = parse_milestone_num(raw.trim())
    {
        return num;
    }
    let mut highest = exited.iter().copied().max().unwrap_or(0);
    if let Ok(gates) = GateRegistry::load(root) {
        for g in gates.all() {
            for p in &g.parts {
                if p.status == GatePartStatus::Pass
                    && let Some(num) = parse_milestone_num(&p.milestone)
                {
                    highest = highest.max(num);
                }
            }
        }
    }
    highest
}

/// Parsed statement row from Section 4 of a construction contract (`docs/math/C-nn.md`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractStatement {
    pub id: String,
    pub proof_class: String,
    pub line: usize,
}

/// Parsed section structure of a construction contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedContract {
    pub sections: Vec<(usize, String, String)>,
    pub statements: Vec<ContractStatement>,
}

/// Split a contract Markdown document into level-2 (`## `) sections outside fenced code blocks.
fn parse_contract_sections(text: &str) -> Vec<(usize, String, String)> {
    let mut sections: Vec<(usize, String, String)> = Vec::new();
    let mut in_fence = false;
    let mut current: Option<(usize, String, String)> = None;

    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
        }
        if !in_fence && let Some(heading) = trimmed.strip_prefix("## ") {
            if let Some(prev) = current.take() {
                sections.push(prev);
            }
            current = Some((idx + 1, heading.trim().to_owned(), String::new()));
            continue;
        }
        if let Some((_, _, ref mut body)) = current {
            body.push_str(line);
            body.push('\n');
        }
    }
    if let Some(last) = current {
        sections.push(last);
    }
    sections
}

fn match_section_slot(heading: &str) -> Option<usize> {
    let lower = heading.to_ascii_lowercase();
    for &(slot, _, keywords) in REQUIRED_CONTRACT_SECTIONS {
        let matched = match slot {
            1 => lower.contains("object") && lower.contains("definition"),
            2 => lower.contains("replace") && lower.contains("payoff"),
            6 => lower.contains("fixture") && lower.contains("known answer"),
            7 => {
                lower.contains("failure")
                    || lower.contains("refusal")
                    || lower.contains("retirement")
            }
            8 => lower.contains("does not claim") || lower.contains("not claim"),
            _ => keywords.iter().any(|kw| lower.contains(kw)),
        };
        if matched {
            return Some(slot);
        }
    }
    None
}

fn parse_markdown_table_cells(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let stripped = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let stripped = stripped.strip_suffix('|').unwrap_or(stripped);
    stripped
        .split('|')
        .map(|cell| cell.trim().trim_matches('`').trim().to_owned())
        .collect()
}

fn is_separator_row(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|c| {
            let t = c.trim();
            !t.is_empty() && t.bytes().all(|b| matches!(b, b'-' | b':' | b' '))
        })
}

/// Validate Section 5 contract shape (`N10a-01` §5):
/// - Ten required sections present in strict order 1..=10.
/// - Section 4 statement table carries proof classes strictly within
///   `{Proved, Certified, Tested, Estimated}` (never `"Verified"`).
/// - Every `expected_statements` identifier appears in the statement table.
pub fn validate_contract_shape(
    subject: &str,
    text: &str,
    expected_statements: &[String],
) -> (ParsedContract, Vec<D2Finding>) {
    let mut findings = Vec::new();
    let raw_sections = parse_contract_sections(text);

    let mut seen_slots: Vec<(usize, String)> = Vec::new();
    let mut seen_set: BTreeSet<usize> = BTreeSet::new();
    let mut section_bodies: BTreeMap<usize, (usize, String)> = BTreeMap::new();

    for (line_no, heading, body) in &raw_sections {
        if let Some(slot) = match_section_slot(heading) {
            seen_slots.push((slot, heading.clone()));
            seen_set.insert(slot);
            section_bodies.insert(slot, (*line_no, body.clone()));
        }
    }

    for &(slot, canonical_title, _) in REQUIRED_CONTRACT_SECTIONS {
        if !seen_set.contains(&slot) {
            findings.push(D2Finding {
                subject: subject.to_owned(),
                field: "contract".to_owned(),
                reason: D2Reason::ContractSectionMissing,
                detail: format!("missing required section {slot} (`{canonical_title}`)"),
            });
        }
    }

    // Strict ascending order among all matched required sections.
    let mut prev_slot = 0usize;
    for (slot, heading) in &seen_slots {
        if *slot <= prev_slot {
            findings.push(D2Finding {
                subject: subject.to_owned(),
                field: "contract".to_owned(),
                reason: D2Reason::ContractSectionOrder,
                detail: format!(
                    "section `{heading}` (slot {slot}) appears out of required order after slot {prev_slot}"
                ),
            });
        }
        prev_slot = *slot;
    }

    // Parse Section 4 statement table.
    let mut statements = Vec::new();
    if let Some((sec_line, sec4_body)) = section_bodies.get(&4) {
        let mut id_col: Option<usize> = None;
        let mut class_col: Option<usize> = None;
        let mut saw_sep = false;

        for (rel_idx, raw_line) in sec4_body.lines().enumerate() {
            let trimmed = raw_line.trim();
            if !trimmed.starts_with('|') {
                continue;
            }
            let cells = parse_markdown_table_cells(trimmed);
            if id_col.is_none() {
                for (ci, header) in cells.iter().enumerate() {
                    let h = header.to_ascii_lowercase();
                    if h == "id" {
                        id_col = Some(ci);
                    } else if h == "proof class" || h == "class" || h == "evidence class" {
                        class_col = Some(ci);
                    }
                }
                continue;
            }
            if !saw_sep && is_separator_row(&cells) {
                saw_sep = true;
                continue;
            }
            if !saw_sep {
                continue;
            }
            let Some(ic) = id_col else {
                continue;
            };
            let Some(cc) = class_col else {
                continue;
            };
            let Some(stmt_id) = cells.get(ic).filter(|s| !s.is_empty()) else {
                continue;
            };
            let proof_class = cells.get(cc).cloned().unwrap_or_default();
            let line_no = sec_line + rel_idx + 1;

            if !ALLOWED_PROOF_CLASSES.contains(&proof_class.as_str()) {
                let reason = if proof_class.eq_ignore_ascii_case("verified") {
                    D2Reason::ForbiddenVerifiedWord
                } else {
                    D2Reason::InvalidProofClass
                };
                findings.push(D2Finding {
                    subject: subject.to_owned(),
                    field: format!("statements[{stmt_id}]"),
                    reason,
                    detail: format!(
                        "line {line_no}: proof class `{proof_class}` is outside closed set {{Proved, Certified, Tested, Estimated}}"
                    ),
                });
            }

            statements.push(ContractStatement {
                id: stmt_id.clone(),
                proof_class,
                line: line_no,
            });
        }
    }

    // Check every declared statement in `row.statements` appears in the contract table.
    let stmt_ids: BTreeSet<&str> = statements.iter().map(|s| s.id.as_str()).collect();
    for expected_id in expected_statements {
        if !stmt_ids.contains(expected_id.as_str()) {
            findings.push(D2Finding {
                subject: subject.to_owned(),
                field: "statements".to_owned(),
                reason: D2Reason::MissingStatementInContract,
                detail: format!(
                    "declared statement `{expected_id}` is absent from contract Section 4 statement table"
                ),
            });
        }
    }

    (
        ParsedContract {
            sections: raw_sections,
            statements,
        },
        findings,
    )
}

fn contains_word_exact(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let nbytes = needle.as_bytes();
    if nbytes.is_empty() || bytes.len() < nbytes.len() {
        return false;
    }
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let left_ok = abs == 0 || !is_word(bytes[abs - 1]);
        let right_ok = abs + nbytes.len() == bytes.len() || !is_word(bytes[abs + nbytes.len()]);
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

/// Returns `true` if `text` contains `C-nn` at an identifier boundary.
#[must_use]
pub fn contains_construction_id(text: &str, id: &str) -> bool {
    let bytes = text.as_bytes();
    let nbytes = id.as_bytes();
    if nbytes.is_empty() || bytes.len() < nbytes.len() {
        return false;
    }
    let is_id_char = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    let mut start = 0usize;
    while let Some(pos) = text[start..].find(id) {
        let abs = start + pos;
        let left_ok = abs == 0 || !is_id_char(bytes[abs - 1]);
        let right_ok = abs + nbytes.len() == bytes.len() || !is_id_char(bytes[abs + nbytes.len()]);
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn line_has_date_ymd(line: &str) -> bool {
    let b = line.as_bytes();
    if b.len() < 10 {
        return false;
    }
    for i in 0..=b.len() - 10 {
        let ok = b[i..i + 4].iter().all(u8::is_ascii_digit)
            && b[i + 4] == b'-'
            && b[i + 5..i + 7].iter().all(u8::is_ascii_digit)
            && b[i + 7] == b'-'
            && b[i + 8..i + 10].iter().all(u8::is_ascii_digit);
        if ok {
            let left_ok = i == 0 || !b[i - 1].is_ascii_digit();
            let right_ok = i + 10 == b.len() || !b[i + 10].is_ascii_digit();
            if left_ok && right_ok {
                return true;
            }
        }
    }
    false
}

fn line_has_commit_pin(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if !lower.contains("pin") && !lower.contains('@') {
        return false;
    }
    // Look for a 7..=40 hex commit token (dates like YYYY-MM-DD contain `-` and are excluded).
    for raw_tok in line.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-') {
        let tok = raw_tok.trim();
        if tok.len() >= 7
            && tok.len() <= 40
            && tok.bytes().all(|b| b.is_ascii_hexdigit())
            && tok.bytes().any(|b| b.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

fn line_has_repo(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    const KNOWN_REPOS: &[&str] = &[
        "repo ",
        "repo:",
        "repository",
        "frankensim",
        "frankensympy",
        "frankenlean",
        "asupersync",
        "frankenscipy",
        "franken_numpy",
        "frankensqlite",
        "frankentorch",
        "fastmcp_rust",
        "franken_networkx",
        "franken_robotics",
    ];
    KNOWN_REPOS.iter().any(|k| lower.contains(k))
}

fn line_has_source_path(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("path ")
        || lower.contains("path:")
        || line.split_whitespace().any(|tok| {
            let t =
                tok.trim_matches(|c: char| matches!(c, '`' | ',' | '.' | ';' | '(' | ')' | ':'));
            t.contains('/') && !t.starts_with("http") && !t.starts_with("docs/derivations/")
        })
}

fn line_has_admission(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    line.contains("INT-") || lower.contains("not admitted")
}

/// Detect whether a fixture line in Section 6 contains a standalone numeric value
/// (ignoring identifier codes like `KA-001`, `C-01`, `S1`, `SRC-001`, `M0`, or file paths).
fn fixture_line_has_number(line: &str) -> bool {
    for raw_tok in line.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| {
            matches!(
                c,
                '`' | ',' | '.' | ';' | ':' | '(' | ')' | '[' | ']' | '"' | '\'' | '*'
            )
        });
        if tok.is_empty() {
            continue;
        }
        // Skip identifier prefixes (`KA-000`, `C-01`, `SRC-001`, `NC-0001`, `M0`, `GATE-...`).
        if tok.starts_with("KA-")
            || tok.starts_with("C-")
            || tok.starts_with("SRC-")
            || tok.starts_with("NC-")
            || tok.starts_with("CX-")
            || tok.starts_with("GATE-")
            || tok.starts_with("INT-")
            || tok.starts_with("docs/")
            || tok.contains(".md")
        {
            continue;
        }
        // Check rhs of `key = value` or standalone numeric tokens.
        let candidate = tok.split_once('=').map_or(tok, |(_, r)| r);
        let stripped = candidate.trim_start_matches(['+', '-']);
        if !stripped.is_empty()
            && stripped.as_bytes()[0].is_ascii_digit()
            && stripped.bytes().all(|b| {
                b.is_ascii_digit() || matches!(b, b'.' | b'/' | b'e' | b'E' | b'+' | b'-' | b'%')
            })
        {
            return true;
        }
    }
    false
}

/// Detect whether a non-fixture prose/bullet line states a quantitative threshold.
fn line_states_threshold(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('|') {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("threshold") {
        // Require either a colon, comparison operator, or digit so explanatory prose about
        // the word "threshold" without a numeric bound isn't false-flagged.
        if trimmed.contains(':')
            || trimmed.contains("<=")
            || trimmed.contains(">=")
            || trimmed.contains('≤')
            || trimmed.contains('≥')
            || trimmed.bytes().any(|b| b.is_ascii_digit())
        {
            return true;
        }
    }
    // Any numeric inequality comparison (`<= 1e-6`, `>= 0.99`, `≤ 5%`, `≥ 10`, etc.).
    for op in ["<=", ">=", "≤", "≥"] {
        if let Some((_, rhs)) = trimmed.split_once(op)
            && rhs
                .trim_start()
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_digit() || b == b'-' || b == b'+' || b == b'.')
        {
            return true;
        }
    }
    false
}

/// Validate Reading Rules 1, 2, and 3 on a construction contract (`N10a-01` §4):
/// - Rule 1 (Section 9, Foundations): every bullet/table entry carries repository, path,
///   pin, date (`YYYY-MM-DD`), and admission gate (`INT-...`) or `"not admitted"`.
/// - Rule 2 (Section 6, Fixtures): every numeric fixture entry carries `exact`, `DESIGN`, or `FACT`.
/// - Rule 3 (Thresholds): every threshold statement carries `TARGET` or `FACT`.
#[must_use]
pub fn validate_contract_reading_rules(subject: &str, text: &str) -> Vec<D2Finding> {
    let mut findings = Vec::new();
    let sections = parse_contract_sections(text);

    for (sec_line, heading, body) in &sections {
        let Some(slot) = match_section_slot(heading) else {
            continue;
        };

        // Reading Rule 1: Foundations (Section 9)
        if slot == 9 {
            let mut in_fence = false;
            let mut saw_table_header = false;
            for (rel_idx, raw_line) in body.lines().enumerate() {
                let trimmed = raw_line.trim();
                if trimmed.starts_with("```") {
                    in_fence = !in_fence;
                    continue;
                }
                if in_fence {
                    continue;
                }
                let is_bullet = trimmed.starts_with("- ") || trimmed.starts_with("* ");
                let is_table = trimmed.starts_with('|');
                if !is_bullet && !is_table {
                    saw_table_header = false;
                    continue;
                }
                if is_table {
                    let cells = parse_markdown_table_cells(trimmed);
                    if is_separator_row(&cells) {
                        saw_table_header = true;
                        continue;
                    }
                    if !saw_table_header {
                        // First row of a Markdown table is the header row.
                        continue;
                    }
                }
                let line_no = sec_line + rel_idx + 1;
                if !line_has_repo(trimmed) {
                    findings.push(D2Finding {
                        subject: subject.to_owned(),
                        field: format!("foundations:L{line_no}"),
                        reason: D2Reason::FoundationMissingRepo,
                        detail: format!(
                            "line {line_no}: foundation line missing repository name: `{trimmed}`"
                        ),
                    });
                }
                if !line_has_source_path(trimmed) {
                    findings.push(D2Finding {
                        subject: subject.to_owned(),
                        field: format!("foundations:L{line_no}"),
                        reason: D2Reason::FoundationMissingPath,
                        detail: format!(
                            "line {line_no}: foundation line missing source path: `{trimmed}`"
                        ),
                    });
                }
                if !line_has_commit_pin(trimmed) {
                    findings.push(D2Finding {
                        subject: subject.to_owned(),
                        field: format!("foundations:L{line_no}"),
                        reason: D2Reason::FoundationMissingPin,
                        detail: format!(
                            "line {line_no}: foundation line missing commit pin: `{trimmed}`"
                        ),
                    });
                }
                if !line_has_date_ymd(trimmed) {
                    findings.push(D2Finding {
                        subject: subject.to_owned(),
                        field: format!("foundations:L{line_no}"),
                        reason: D2Reason::FoundationMissingDate,
                        detail: format!(
                            "line {line_no}: foundation line missing YYYY-MM-DD observation date: `{trimmed}`"
                        ),
                    });
                }
                if !line_has_admission(trimmed) {
                    findings.push(D2Finding {
                        subject: subject.to_owned(),
                        field: format!("foundations:L{line_no}"),
                        reason: D2Reason::FoundationMissingAdmission,
                        detail: format!(
                            "line {line_no}: foundation line missing admission gate (`INT-...`) or `not admitted`: `{trimmed}`"
                        ),
                    });
                }
            }
        }

        // Reading Rule 2: Fixtures and known answers (Section 6)
        if slot == 6 {
            let mut in_fence = false;
            for (rel_idx, raw_line) in body.lines().enumerate() {
                let trimmed = raw_line.trim();
                if trimmed.starts_with("```") {
                    in_fence = !in_fence;
                    continue;
                }
                if in_fence {
                    continue;
                }
                let is_entry = trimmed.starts_with("- ")
                    || trimmed.starts_with("* ")
                    || trimmed.starts_with('|');
                if !is_entry {
                    continue;
                }
                if trimmed.starts_with('|') {
                    let cells = parse_markdown_table_cells(trimmed);
                    if is_separator_row(&cells) {
                        continue;
                    }
                }
                if fixture_line_has_number(trimmed) {
                    let tagged = contains_word_exact(trimmed, "exact")
                        || contains_word_exact(trimmed, "DESIGN")
                        || contains_word_exact(trimmed, "FACT");
                    if !tagged {
                        let line_no = sec_line + rel_idx + 1;
                        findings.push(D2Finding {
                            subject: subject.to_owned(),
                            field: format!("fixtures:L{line_no}"),
                            reason: D2Reason::FixtureUntaggedNumber,
                            detail: format!(
                                "line {line_no}: numeric fixture constant lacks `exact`, `DESIGN`, or `FACT` tag: `{trimmed}`"
                            ),
                        });
                    }
                }
            }
        }

        // Reading Rule 3: Thresholds carry TARGET or FACT label (outside §4, §6, §9).
        if !matches!(slot, 4 | 6 | 9) {
            let mut in_fence = false;
            for (rel_idx, raw_line) in body.lines().enumerate() {
                let trimmed = raw_line.trim();
                if trimmed.starts_with("```") {
                    in_fence = !in_fence;
                    continue;
                }
                if in_fence {
                    continue;
                }
                if line_states_threshold(trimmed) {
                    let labeled = contains_word_exact(trimmed, "TARGET")
                        || contains_word_exact(trimmed, "FACT");
                    if !labeled {
                        let line_no = sec_line + rel_idx + 1;
                        findings.push(D2Finding {
                            subject: subject.to_owned(),
                            field: format!("threshold:L{line_no}"),
                            reason: D2Reason::UnlabeledThreshold,
                            detail: format!(
                                "line {line_no}: threshold lacks `TARGET` or `FACT` label: `{trimmed}`"
                            ),
                        });
                    }
                }
            }
        }
    }

    findings
}

/// Validate `docs/delivery/exits/TEMPLATE.md` (`N10a-01` §8, AC6).
#[must_use]
pub fn validate_exit_template(root: &Path) -> Vec<D2Finding> {
    let path = root.join(EXIT_TEMPLATE_PATH);
    let Ok(text) = fs::read_to_string(&path) else {
        return vec![D2Finding {
            subject: EXIT_TEMPLATE_PATH.to_owned(),
            field: "file".to_owned(),
            reason: D2Reason::ExitTemplateMissing,
            detail: format!("exit-review template `{EXIT_TEMPLATE_PATH}` does not exist"),
        }];
    };
    let mut findings = Vec::new();
    let lower = text.to_ascii_lowercase();
    if !lower.contains(VOCABULARY_REVIEW_QUESTION) {
        findings.push(D2Finding {
            subject: EXIT_TEMPLATE_PATH.to_owned(),
            field: "vocabulary_review".to_owned(),
            reason: D2Reason::ExitTemplateMissingVocabQuestion,
            detail: format!(
                "exit-review template missing required vocabulary question `{VOCABULARY_REVIEW_QUESTION}`"
            ),
        });
    }
    if !lower.contains("d-2 obligation summary") && !lower.contains("d-2 obligations") {
        findings.push(D2Finding {
            subject: EXIT_TEMPLATE_PATH.to_owned(),
            field: "d2_summary".to_owned(),
            reason: D2Reason::ExitTemplateMissingD2Summary,
            detail: "exit-review template missing D-2 obligation summary section".to_owned(),
        });
    }
    findings
}

fn is_safe_workspace_rel(rel: &str) -> bool {
    let p = Path::new(rel);
    !rel.is_empty()
        && !p.is_absolute()
        && !p
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::RootDir))
}

fn is_valid_rust_path(path: &str) -> bool {
    let parts: Vec<&str> = path.split("::").collect();
    if parts.len() < 2 {
        return false;
    }
    parts.iter().all(|seg| {
        !seg.is_empty()
            && seg
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            && seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

fn is_valid_test_path(path: &str) -> bool {
    let parts: Vec<&str> = path.split("::").collect();
    if parts.len() < 2 {
        return false;
    }
    let crate_seg = parts[0];
    let crate_ok = !crate_seg.is_empty()
        && crate_seg
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && crate_seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    let rest_ok = parts[1..].iter().all(|seg| {
        !seg.is_empty()
            && seg
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            && seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    });
    crate_ok && rest_ok
}

fn dir_contains_rust_decl(dir: &Path, patterns: &[String]) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            if dir_contains_rust_decl(&path, patterns) {
                return true;
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs")
            && let Ok(src) = fs::read_to_string(&path)
            && patterns.iter().any(|p| src.contains(p.as_str()))
        {
            return true;
        }
    }
    false
}

fn check_rust_type_in_tree(root: &Path, rust_type: &str) -> Result<(), String> {
    if !is_valid_rust_path(rust_type) {
        return Err(format!(
            "`rust_type` `{rust_type}` is not a valid `crate::...::Item` Rust path"
        ));
    }
    let parts: Vec<&str> = rust_type.split("::").collect();
    let crate_dir_name = parts[0].replace('_', "-");
    let leaf = parts[parts.len() - 1];
    let crate_src = root.join("crates").join(&crate_dir_name).join("src");
    if !crate_src.is_dir() {
        return Err(format!(
            "crate source directory `crates/{crate_dir_name}/src` for `{rust_type}` does not exist"
        ));
    }
    let patterns = [
        format!("pub struct {leaf}"),
        format!("pub enum {leaf}"),
        format!("pub trait {leaf}"),
        format!("pub type {leaf}"),
        format!("pub fn {leaf}"),
        format!("pub mod {leaf}"),
    ];
    if dir_contains_rust_decl(&crate_src, &patterns) {
        return Ok(());
    }
    if dir_contains_pub_use_leaf(&crate_src, leaf) {
        return Ok(());
    }
    Err(format!(
        "public item `{leaf}` for `{rust_type}` not found under `crates/{crate_dir_name}/src`"
    ))
}

fn dir_contains_pub_use_leaf(dir: &Path, leaf: &str) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            if dir_contains_pub_use_leaf(&path, leaf) {
                return true;
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs")
            && let Ok(src) = fs::read_to_string(&path)
        {
            for line in src.lines() {
                if line.contains("pub use ") && contains_word_exact(line, leaf) {
                    return true;
                }
            }
        }
    }
    false
}

fn check_test_exists_in_tree(root: &Path, test_path: &str) -> Result<(), String> {
    if !is_valid_test_path(test_path) {
        return Err(format!(
            "`failing_test.test` `{test_path}` is not a valid `<crate>::<target>::<fn>` path"
        ));
    }
    let parts: Vec<&str> = test_path.split("::").collect();
    let crate_dir_name = parts[0].replace('_', "-");
    let fn_name = parts[parts.len() - 1];
    let crate_root = root.join("crates").join(&crate_dir_name);
    if !crate_root.is_dir() {
        return Err(format!(
            "owning test crate directory `crates/{crate_dir_name}` for `{test_path}` does not exist"
        ));
    }
    let fn_pattern = vec![format!("fn {fn_name}("), format!("fn {fn_name} (")];
    if dir_contains_rust_decl(&crate_root.join("tests"), &fn_pattern)
        || dir_contains_rust_decl(&crate_root.join("src"), &fn_pattern)
    {
        return Ok(());
    }
    Err(format!(
        "test function `{fn_name}` for `{test_path}` not found under `crates/{crate_dir_name}/tests` or `src`"
    ))
}

/// Determine the earliest gate/payoff milestone for a construction row (`N10a-01` §7 step 6).
fn first_gate_milestone(row: &ConstructionRow, gates: &GateRegistry) -> Option<u32> {
    let mut earliest: Option<u32> = None;
    let mut consider = |m: u32| {
        earliest = Some(earliest.map_or(m, |cur| cur.min(m)));
    };
    for gid in &row.gates {
        if let Some(g) = gates.get(gid)
            && let Some(m) = parse_milestone_num(&g.milestone)
        {
            consider(m);
        }
    }
    if !row.payoff.gate.is_empty()
        && let Some(g) = gates.get(&row.payoff.gate)
        && let Some(m) = parse_milestone_num(&g.milestone)
    {
        consider(m);
    }
    if !row.payoff.by.is_empty()
        && let Some(m) = parse_milestone_num(&row.payoff.by)
    {
        consider(m);
    }
    earliest
}

/// Borrowed registries evaluated alongside `constructions.toml` during a D-2 pass.
pub struct D2Context<'a> {
    pub gates: &'a GateRegistry,
    pub controls: &'a Controls,
    pub known_answers: &'a KnownAnswers,
    pub verbs: &'a BTreeSet<String>,
    pub theorems: Option<&'a BTreeSet<String>>,
}

/// Evaluate all D-2 rules over `reg` against the registries in `ctx` under `root` (`N10a-01` §7).
#[must_use]
pub fn check_register(
    root: &Path,
    reg: &ConstructionRegister,
    ctx: &D2Context<'_>,
    opts: &CheckOptions,
) -> D2Report {
    let gates = ctx.gates;
    let controls = ctx.controls;
    let known_answers = ctx.known_answers;
    let verbs = ctx.verbs;
    let theorems = ctx.theorems;
    let mut findings = Vec::new();
    let mut pending = Vec::new();
    let mut active_discharged = 0usize;
    let mut inactive_rows = 0usize;

    if opts.require_full_canonical_table {
        findings.extend(validate_register_identity(reg));
    }

    if opts.check_exit_template {
        findings.extend(validate_exit_template(root));
    }

    for row in &reg.rows {
        // Reading Rule 4: every gate named in `row.gates` and `row.payoff.gate` exists in gates.toml.
        for gid in &row.gates {
            if gates.get(gid).is_none() {
                findings.push(D2Finding {
                    subject: row.id.clone(),
                    field: "gates".to_owned(),
                    reason: D2Reason::UnknownGate,
                    detail: format!("gate `{gid}` is absent from `{GATES_PATH}`"),
                });
            }
        }
        if !row.payoff.gate.is_empty() && gates.get(&row.payoff.gate).is_none() {
            findings.push(D2Finding {
                subject: row.id.clone(),
                field: "payoff.gate".to_owned(),
                reason: D2Reason::UnknownGate,
                detail: format!(
                    "payoff gate `{}` is absent from `{GATES_PATH}`",
                    row.payoff.gate
                ),
            });
        }
        if !row.payoff.by.is_empty() && parse_milestone_num(&row.payoff.by).is_none() {
            findings.push(D2Finding {
                subject: row.id.clone(),
                field: "payoff.by".to_owned(),
                reason: D2Reason::InvalidMilestone,
                detail: format!(
                    "payoff milestone `{}` is not a valid M0..M8 identifier",
                    row.payoff.by
                ),
            });
        }

        // Cross-registry known answers check (always enforced when populated).
        for ka_id in &row.known_answers {
            match known_answers.get(ka_id) {
                None => findings.push(D2Finding {
                    subject: row.id.clone(),
                    field: "known_answers".to_owned(),
                    reason: D2Reason::UnknownKnownAnswer,
                    detail: format!("known answer `{ka_id}` is absent from `{KNOWN_ANSWERS_PATH}`"),
                }),
                Some(ka_row) => {
                    if !contains_construction_id(&ka_row.section, &row.id) {
                        findings.push(D2Finding {
                            subject: row.id.clone(),
                            field: "known_answers".to_owned(),
                            reason: D2Reason::KnownAnswerWrongConstruction,
                            detail: format!(
                                "known answer `{ka_id}` has section `{}` which does not name `{}`",
                                ka_row.section, row.id
                            ),
                        });
                    }
                }
            }
        }

        if row.status != ConstructionStatus::Active {
            inactive_rows += 1;
            if row.status == ConstructionStatus::Parked
                && row
                    .reason
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
                && row.adr.as_deref().map(str::trim).unwrap_or("").is_empty()
            {
                findings.push(D2Finding {
                    subject: row.id.clone(),
                    field: "status".to_owned(),
                    reason: D2Reason::ParkedMissingReason,
                    detail: "parked construction must record `reason` or `adr`".to_owned(),
                });
            }
            continue;
        }

        // Grace rule: is this active construction due at `opts.current_milestone`?
        let first_ms = first_gate_milestone(row, gates);
        let is_due = first_ms.is_some_and(|m| opts.current_milestone >= m);

        let mut missing_obligations: Vec<String> = Vec::new();
        let row_findings_before = findings.len();

        // Obligation 1: rust_type
        if row.rust_type.trim().is_empty() {
            if is_due {
                findings.push(D2Finding {
                    subject: row.id.clone(),
                    field: "rust_type".to_owned(),
                    reason: D2Reason::MissingRustType,
                    detail: "active construction is missing D-2 obligation `rust_type`".to_owned(),
                });
            } else {
                missing_obligations.push("rust_type".to_owned());
            }
        } else if let Err(detail) = check_rust_type_in_tree(root, row.rust_type.trim()) {
            findings.push(D2Finding {
                subject: row.id.clone(),
                field: "rust_type".to_owned(),
                reason: D2Reason::UnresolvedRustType,
                detail,
            });
        }

        // Obligation 2: verb
        if row.verb.trim().is_empty() {
            if is_due {
                findings.push(D2Finding {
                    subject: row.id.clone(),
                    field: "verb".to_owned(),
                    reason: D2Reason::MissingVerb,
                    detail: "active construction is missing D-2 obligation `verb`".to_owned(),
                });
            } else {
                missing_obligations.push("verb".to_owned());
            }
        } else if !verbs.contains(row.verb.trim()) {
            findings.push(D2Finding {
                subject: row.id.clone(),
                field: "verb".to_owned(),
                reason: D2Reason::UnknownVerb,
                detail: format!(
                    "verb `{}` is not registered in `{VERBS_PATH}`",
                    row.verb.trim()
                ),
            });
        }

        // Obligation 3: failing_test.{test, control}
        if row.failing_test.test.trim().is_empty() {
            if is_due {
                findings.push(D2Finding {
                    subject: row.id.clone(),
                    field: "failing_test.test".to_owned(),
                    reason: D2Reason::MissingFailingTest,
                    detail: "active construction is missing D-2 obligation `failing_test.test`"
                        .to_owned(),
                });
            } else {
                missing_obligations.push("failing_test.test".to_owned());
            }
        } else if let Err(detail) = check_test_exists_in_tree(root, row.failing_test.test.trim()) {
            findings.push(D2Finding {
                subject: row.id.clone(),
                field: "failing_test.test".to_owned(),
                reason: D2Reason::UnresolvedFailingTest,
                detail,
            });
        }

        if row.failing_test.control.trim().is_empty() {
            if is_due {
                findings.push(D2Finding {
                    subject: row.id.clone(),
                    field: "failing_test.control".to_owned(),
                    reason: D2Reason::MissingControl,
                    detail: "active construction is missing D-2 obligation `failing_test.control`"
                        .to_owned(),
                });
            } else {
                missing_obligations.push("failing_test.control".to_owned());
            }
        } else {
            let cid = row.failing_test.control.trim();
            match controls.get(cid) {
                None => findings.push(D2Finding {
                    subject: row.id.clone(),
                    field: "failing_test.control".to_owned(),
                    reason: D2Reason::UnknownControl,
                    detail: format!("control `{cid}` is absent from `{CONTROLS_PATH}`"),
                }),
                Some(ctrl) => {
                    if ctrl.state != ControlState::Runnable {
                        findings.push(D2Finding {
                            subject: row.id.clone(),
                            field: "failing_test.control".to_owned(),
                            reason: D2Reason::ControlNotRunnable,
                            detail: format!(
                                "control `{cid}` is in state `obligation` (only `runnable` discharges D-2)"
                            ),
                        });
                    }
                    let caught = ctrl.last_seen.as_ref().is_some_and(|ls| ls.caught);
                    if !caught {
                        findings.push(D2Finding {
                            subject: row.id.clone(),
                            field: "failing_test.control".to_owned(),
                            reason: D2Reason::UncaughtControl,
                            detail: format!(
                                "control `{cid}` does not have `last_seen.caught = true`"
                            ),
                        });
                    }
                }
            }
        }

        // Obligation 4: payoff.{gate, measured, by}
        let has_payoff_anchor =
            !row.payoff.gate.trim().is_empty() || !row.payoff.by.trim().is_empty();
        if !has_payoff_anchor {
            if is_due {
                findings.push(D2Finding {
                    subject: row.id.clone(),
                    field: "payoff".to_owned(),
                    reason: D2Reason::MissingPayoff,
                    detail: "active construction must name `payoff.gate` or `payoff.by`".to_owned(),
                });
            } else {
                missing_obligations.push("payoff".to_owned());
            }
        }
        if let Some(by_num) = parse_milestone_num(row.payoff.by.trim()) {
            let by_passed =
                opts.current_milestone > by_num || opts.exited_milestones.contains(&by_num);
            if by_passed && row.payoff.measured.trim().is_empty() {
                findings.push(D2Finding {
                    subject: row.id.clone(),
                    field: "payoff.measured".to_owned(),
                    reason: D2Reason::PayoffOverdue,
                    detail: format!(
                        "milestone `{}` passed with empty `payoff.measured` (measure or move to `status = \"parked\"` via ADR)",
                        row.payoff.by.trim()
                    ),
                });
            }
        }

        // Contract document check (always checked if `contract` is non-empty; required when due).
        if row.contract.trim().is_empty() {
            if is_due {
                findings.push(D2Finding {
                    subject: row.id.clone(),
                    field: "contract".to_owned(),
                    reason: D2Reason::MissingContract,
                    detail:
                        "active construction past/at its first gate milestone has empty `contract`"
                            .to_owned(),
                });
            } else {
                missing_obligations.push("contract".to_owned());
            }
        } else {
            let rel = row.contract.trim();
            if !is_safe_workspace_rel(rel) || !root.join(rel).is_file() {
                findings.push(D2Finding {
                    subject: row.id.clone(),
                    field: "contract".to_owned(),
                    reason: D2Reason::MissingContract,
                    detail: format!("contract file `{rel}` does not exist"),
                });
            } else {
                match fs::read_to_string(root.join(rel)) {
                    Ok(text) => {
                        let (_, shape_findings) =
                            validate_contract_shape(&row.id, &text, &row.statements);
                        findings.extend(shape_findings);
                        findings.extend(validate_contract_reading_rules(&row.id, &text));
                    }
                    Err(e) => {
                        findings.push(D2Finding {
                            subject: row.id.clone(),
                            field: "contract".to_owned(),
                            reason: D2Reason::MissingContract,
                            detail: format!("contract file `{rel}` could not be read: {e}"),
                        });
                    }
                }
            }
        }

        // Cross-registry theorem cards (`N12-06`): pending before first gate milestone when
        // `registries/compendium/theorems.toml` does not exist yet; fails at/after first gate milestone.
        if !row.cards.is_empty() {
            match theorems {
                None => {
                    if is_due {
                        findings.push(D2Finding {
                            subject: row.id.clone(),
                            field: "cards".to_owned(),
                            reason: D2Reason::MissingTheoremsRegistry,
                            detail: format!(
                                "theorem-card list `{THEOREMS_PATH}` is absent at/after first gate milestone"
                            ),
                        });
                    } else {
                        missing_obligations.push("cards(theorems.toml)".to_owned());
                    }
                }
                Some(card_set) => {
                    for card in &row.cards {
                        if !card_set.contains(card) {
                            findings.push(D2Finding {
                                subject: row.id.clone(),
                                field: "cards".to_owned(),
                                reason: D2Reason::UnknownTheoremCard,
                                detail: format!(
                                    "theorem card `{card}` is absent from `{THEOREMS_PATH}`"
                                ),
                            });
                        }
                    }
                }
            }
        }

        if !missing_obligations.is_empty() {
            pending.push(PendingConstruction {
                id: row.id.clone(),
                first_milestone: first_ms.map(|m| format!("M{m}")),
                missing_fields: missing_obligations,
            });
        } else if findings.len() == row_findings_before {
            active_discharged += 1;
        }
    }

    findings.sort();
    findings.dedup();
    pending.sort();

    D2Report {
        register_blake3: reg.content_blake3.clone(),
        current_milestone: format!("M{}", opts.current_milestone),
        total_rows: reg.rows.len(),
        active_discharged,
        pending,
        inactive_rows,
        findings,
    }
}

/// Load every registry from `root` and run the full D-2 check.
pub fn check_tree(root: &Path, opts: &CheckOptions) -> Result<D2Report, String> {
    let reg = load_constructions(root).map_err(|e| e.to_string())?;
    let (controls, _) = Controls::load(root).map_err(|e| e.to_string())?;
    check_in_tree(root, &reg, &controls, opts)
}

/// Check an in-memory register and control history against the same dependencies
/// as the full tree. Negative controls never modify the registries of record.
pub(crate) fn check_in_tree(
    root: &Path,
    reg: &ConstructionRegister,
    controls: &Controls,
    opts: &CheckOptions,
) -> Result<D2Report, String> {
    let gates = GateRegistry::load(root).map_err(|e| e.to_string())?;
    let (known_answers, _) = KnownAnswers::load(root).map_err(|e| e.to_string())?;
    let verbs = load_verb_names(root)?;
    let theorems = load_theorem_cards(root)?;
    let ctx = D2Context {
        gates: &gates,
        controls,
        known_answers: &known_answers,
        verbs: &verbs,
        theorems: theorems.as_ref(),
    };
    Ok(check_register(root, reg, &ctx, opts))
}

fn git_commit_and_dirty_ro(root: &Path) -> (String, bool) {
    let git_dir = if root.join(".git").exists() {
        root.to_path_buf()
    } else {
        default_workspace_root().unwrap_or_else(|_| root.to_path_buf())
    };
    let commit = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&git_dir)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_owned());
    let dirty = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&git_dir)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .is_some_and(|o| !o.stdout.is_empty());
    (commit, dirty)
}

fn read_toolchain_channel(root: &Path) -> String {
    let path = root.join("rust-toolchain.toml");
    if let Ok(bytes) = fs::read(&path)
        && let Ok(doc) = toml::parse(&bytes)
        && let Some(Value::Table(tc)) = doc.get("toolchain")
        && let Some(Value::Str(ch)) = tc.get("channel")
        && !ch.trim().is_empty()
    {
        return ch.clone();
    }
    "unknown".to_owned()
}

fn host_fingerprint_hex() -> String {
    let seed = format!("{}:{}", env::consts::OS, env::consts::ARCH);
    hash_blob(seed.as_bytes()).to_hex()
}

fn utc_now_iso8601() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Civil date conversion (Howard Hinnant algorithm) — pure std, zero external deps.
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let h = sod / 3600;
    let m = (sod % 3600) / 60;
    let s = sod % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if mo <= 2 { y + 1 } else { y };
    format!("{yr:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

/// Build and write a hash-named G0 Gauntlet receipt (`frob.gauntlet.receipt/1`, `N38a-02`)
/// recording the commit and `constructions.toml` BLAKE3 content hash (`N10a-01` AC7).
pub fn write_d2_receipt(
    root: &Path,
    receipts_dir: &Path,
    report: &D2Report,
    wall_ms: u64,
    session: &str,
) -> Result<(GauntletReceipt, PathBuf, String), ReceiptError> {
    let (commit, dirty) = git_commit_and_dirty_ro(root);
    let toolchain = read_toolchain_channel(root);
    let fingerprint = host_fingerprint_hex();
    let profile = if cfg!(debug_assertions) {
        "debug".to_owned()
    } else {
        "release".to_owned()
    };

    let outcome = if report.is_ok() { "pass" } else { "fail" }.to_owned();
    let first_diff = report.findings.first().map(ToString::to_string);
    let entry = ReceiptEntry {
        id: "doctrine:d2".to_owned(),
        site: Site::Host,
        outcome,
        measured: Some(ReceiptMeasured {
            name: "constructions_register_blake3".to_owned(),
            value: report.register_blake3.clone(),
            unit: "blake3".to_owned(),
            threshold: format!(
                "rows={} active={} pending={} failing=0",
                report.total_rows,
                report.active_discharged,
                report.pending.len()
            ),
        }),
        first_diff,
        determinism: Some(DetClass::D0Exact),
        synthetic: false,
        reduced: None,
    };

    let counts = ReceiptCounts {
        pass: u64::from(report.is_ok()),
        fail: u64::from(!report.is_ok()),
        refused: 0,
        skipped: 0,
        obligations: report.pending.len() as u64,
    };

    let receipt = GauntletReceipt {
        schema: GAUNTLET_RECEIPT_SCHEMA.to_owned(),
        tier: Tier::G0Laws,
        filter: "d2".to_owned(),
        commit,
        dirty,
        toolchain,
        fingerprint,
        seed: 0,
        profile,
        started: utc_now_iso8601(),
        wall_ms,
        entries: vec![entry],
        controls: Vec::new(),
        gates: Vec::new(),
        counts,
        session: session.to_owned(),
        stack_receipt: BUILT_UNDER.receipt.to_string(),
        stack_dev: BUILT_UNDER.dev,
        build_identity: BUILD_IDENTITY_MODE.to_owned(),
    };

    let (path, hash) = write_receipt(receipts_dir, &receipt)?;
    Ok((receipt, path, hash))
}

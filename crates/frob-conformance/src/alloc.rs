#![deny(unsafe_code)]

//! Post-plan-time number allocation ledger and validator for `KA` (`> 835`) and
//! `CX` (`> 384`) registries (`N38a-40`, §38.1, §38.6, §38.14, §38.17, §38.18,
//! INV-GAUNT-07, GATE-GAUNT-02).
//!
//! Authority: `crates/frob-conformance/registry/allocations.toml`
//! (schema `frob.gauntlet.alloc/1`).
//!
//! Enforces all six allocation rules:
//! 1. Disjoint and contiguous blocks per registry family (order-independent under
//!    `[[block]]` permutation), starting at `836` (`ka`) and `385` (`cx`).
//! 2. Every post-plan-time number (`KA > 835`, `CX > 384`) lies in an issued block
//!    owned by its chapter and is never `void` (`reason=unallocated-number`).
//! 3. Amended contiguity: every number `1..=max_present` is present, inside a
//!    `reserved`/`filling` block, or recorded in `void`; holes outside such blocks
//!    are refused (`reason=missing-number`).
//! 4. Append-only history: blocks never move, shrink, or disappear, and `void`
//!    numbers are never removed or reissued.
//! 5. Provisional tags past their owner's milestone are refused
//!    (`reason=provisional-tag-past-due`) across registries, tests, and derivations,
//!    with exact exemptions for a numbered row's own `slug` field and a numbered
//!    counterexample entry's plant id where it names that plant.
//! 6. Pending requests (omitting `first`/`last`) are issued in committed file order
//!    idempotently by [`issue_pending`].
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::fs;
use std::path::Path;

use frob_core::registry::toml::{self, Fields, Value};
use frob_core::testkit::registry::{
    CONTROLS_PATH, COUNTEREXAMPLES_PATH, Controls, Counterexample, Counterexamples,
    KNOWN_ANSWERS_PATH, KnownAnswers, Row,
};

use crate::counterexamples::chapters::cx_number;
use crate::known_answers::ka_number;
use crate::reasons::HarnessReason;
use crate::register::row::parse_milestone_ord;

/// Repository-relative path of the allocation ledger.
pub const ALLOCATIONS_PATH: &str = "crates/frob-conformance/registry/allocations.toml";

/// Expected schema identifier for `allocations.toml`.
pub const ALLOCATIONS_SCHEMA: &str = "frob.gauntlet.alloc/1";

/// Maximum plan-time known-answer numeric identifier (`KA-835`).
pub const PLAN_TIME_KA_MAX: u64 = 835;

/// First post-plan-time known-answer numeric identifier (`KA-836`).
pub const FIRST_FREE_KA: u64 = PLAN_TIME_KA_MAX + 1;

/// Maximum plan-time counterexample numeric identifier (`CX-384`).
pub const PLAN_TIME_CX_MAX: u64 = 384;

/// First post-plan-time counterexample numeric identifier (`CX-385`).
pub const FIRST_FREE_CX: u64 = PLAN_TIME_CX_MAX + 1;

/// Reference entry for an owner's documented request on file (Round-4 review
/// including Notes 1, 2 (`N15-CX`, 4), and 3 (`N17-CX`, 2)). Fixes neither
/// number nor order — commit order decides via [`issue_pending`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestOnFile {
    pub registry: RegistryKind,
    pub owner: &'static str,
    pub count: Option<u64>,
    pub section: &'static str,
    pub notes: &'static str,
}

/// Known-answer requests on file (228 explicit + `N20-KA` sensor pulse rows).
pub const REQUESTS_ON_FILE_KA: &[RequestOnFile] = &[
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N10c-04",
        count: Some(2),
        section: "§10",
        notes: "C-32 late rows",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N10c-09",
        count: Some(1),
        section: "§10",
        notes: "C-39 late row",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N13-KA",
        count: Some(4),
        section: "§13",
        notes: "Marrow turn-count answers",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N14-KA",
        count: Some(5),
        section: "§14",
        notes: "Skeleton late rows",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N15-KA",
        count: Some(2),
        section: "§15.15",
        notes: "tags sinew-late-01, sinew-late-02 (GATE-SINEW-10)",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N16-KA",
        count: Some(21),
        section: "§16",
        notes: "Kinesis late rows",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N18-KA",
        count: Some(4),
        section: "§18.19, §18.20",
        notes: "response-batch and swept-arc hand fixtures",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N19c-28",
        count: Some(8),
        section: "§19.21, §19.22",
        notes: "tags HKA-A to HKA-H",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N20-KA",
        count: None,
        section: "§20",
        notes: "late pulse rows filed by N20b-45 from N20b-20 slots",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N22c-04",
        count: Some(8),
        section: "§22",
        notes: "Reflex hand-fixture pack",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N23-KA",
        count: Some(5),
        section: "§23.25, §23.26, §23.27, §23.28, §23.29",
        notes: "Cortex late rows",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N23a-37",
        count: Some(1),
        section: "§23",
        notes: "tag offpolicy-01",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N24-KA",
        count: Some(8),
        section: "§24",
        notes: "Arena late rows",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N25-KA",
        count: Some(18),
        section: "§25.29, §25.30, §25.31, §25.32, §25.33, §25.34, §25.35, §25.36, §25.37, §25.38, §25.39",
        notes: "includes late-03 (N25e-09 / GATE-AUGUR-26)",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N27-KA",
        count: Some(2),
        section: "§27",
        notes: "Autopsy late rows",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N29-KA",
        count: Some(3),
        section: "§29",
        notes: "Chronicle late rows",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N30-KA",
        count: Some(1),
        section: "§30",
        notes: "Ground late row",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N37-KA",
        count: Some(15),
        section: "§37",
        notes: "Safety late rows",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N39-KA",
        count: Some(30),
        section: "§39.16, §39.17, §39.20, §39.22",
        notes: "Ten-fold harness rows",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N40-KA",
        count: Some(32),
        section: "§40, §42.4, §43",
        notes: "tags R-01 to R-32; cites Rule 5 slug exemption",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "N41-KA",
        count: Some(40),
        section: "§41, §42, §45.10, §45.11, §46, §47",
        notes: "tags K41-01 to K41-40 (Review Note 1: slug-only after numbering)",
    },
    RequestOnFile {
        registry: RegistryKind::Ka,
        owner: "NJLx-02",
        count: Some(18),
        section: "Appendix J, Appendix L",
        notes: "verb registry and nine worked artifacts",
    },
];

/// Counterexample requests on file (269 base + 4 `N15-CX` per Round-4 Note 2 + 2 `N17-CX`
/// per Round-4 Note 3 = 275 total).
pub const REQUESTS_ON_FILE_CX: &[RequestOnFile] = &[
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N13-CX",
        count: Some(1),
        section: "§13",
        notes: "Marrow turn-count case",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N14-CX",
        count: Some(3),
        section: "§14",
        notes: "Skeleton late cases",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N15-CX",
        count: Some(4),
        section: "§15.15",
        notes: "Round-4 Note 2: tags CX-SINEW-a to -d; slugs coupled-torque-box, shared-rotor-diagonal, power-balance-sign-blind, linkage-constant-ratio",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N16-CX",
        count: Some(15),
        section: "§16",
        notes: "Kinesis late cases",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N17-CX",
        count: Some(2),
        section: "§17.21",
        notes: "Round-4 Note 3: slugs limb-packet-standing, limb-packet-singular",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N18-CX",
        count: Some(4),
        section: "§18",
        notes: "trac-arc, trac-resid, trac-lambda, trac-mode in order",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N19-CX",
        count: Some(4),
        section: "§19.21, §19.22",
        notes: "tags CXH-A to CXH-D",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N20-CX",
        count: Some(4),
        section: "§20",
        notes: "filed by N20b-45",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N22-CX",
        count: Some(9),
        section: "§22",
        notes: "Reflex appended entries",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N23-CX",
        count: Some(5),
        section: "§23",
        notes: "Cortex late cases",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N24-CX",
        count: Some(8),
        section: "§24",
        notes: "Arena late cases",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N25-CX",
        count: Some(11),
        section: "§25",
        notes: "Augur late cases",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N26-CX",
        count: Some(6),
        section: "§26",
        notes: "nemesis-late-01 to nemesis-late-06",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N27-CX",
        count: Some(2),
        section: "§27",
        notes: "Autopsy late cases",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N28-CX",
        count: Some(2),
        section: "§28",
        notes: "Atelier late cases",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N29-CX",
        count: Some(6),
        section: "§29",
        notes: "Chronicle late cases",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N30-CX",
        count: Some(15),
        section: "§30.3, §30.5, §30.8, §30.9, §30.10, §30.12, §30.13, §30.14, §30.18, §30.22, §30.23, §30.24",
        notes: "tags CX-G-01 to CX-G-15",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N31-CX",
        count: Some(6),
        section: "§31",
        notes: "Foundry late cases",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N32-CX",
        count: Some(3),
        section: "§32",
        notes: "Tether late cases",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N33-CX",
        count: Some(9),
        section: "§33.6, §33.17, §33.18",
        notes: "Suite consumption late cases",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N34-CX",
        count: Some(1),
        section: "§34",
        notes: "Workspace late case",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N39-CX",
        count: Some(27),
        section: "§39",
        notes: "Ten-fold harness counterexamples",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N40-CX",
        count: Some(70),
        section: "§40",
        notes: "tags RC-01 to RC-70",
    },
    RequestOnFile {
        registry: RegistryKind::Cx,
        owner: "N41-CX",
        count: Some(58),
        section: "§41.3, §41.4, §41.5, §42.1, §45.10, §45.11, §46, §47",
        notes: "tags X41-01 to X41-58",
    },
];

/// Numbered registry family governed by `allocations.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RegistryKind {
    Ka,
    Cx,
}

impl RegistryKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ka => "ka",
            Self::Cx => "cx",
        }
    }

    #[must_use]
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Ka => "KA-",
            Self::Cx => "CX-",
        }
    }

    #[must_use]
    pub const fn plan_time_max(self) -> u64 {
        match self {
            Self::Ka => PLAN_TIME_KA_MAX,
            Self::Cx => PLAN_TIME_CX_MAX,
        }
    }

    #[must_use]
    pub const fn first_free(self) -> u64 {
        self.plan_time_max() + 1
    }

    #[must_use]
    pub fn format_id(self, n: u64) -> String {
        format!("{}{n:03}", self.prefix())
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "ka" => Some(Self::Ka),
            "cx" => Some(Self::Cx),
            _ => None,
        }
    }
}

impl fmt::Display for RegistryKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lifecycle state of an allocated block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BlockStatus {
    Reserved,
    Filling,
    Filled,
    Closed,
}

impl BlockStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reserved => "reserved",
            Self::Filling => "filling",
            Self::Filled => "filled",
            Self::Closed => "closed",
        }
    }

    /// Holes inside `reserved` and `filling` blocks are permitted while a block's rows
    /// land across milestones (Rule 3).
    #[must_use]
    pub const fn allows_holes(self) -> bool {
        matches!(self, Self::Reserved | Self::Filling)
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "reserved" => Some(Self::Reserved),
            "filling" => Some(Self::Filling),
            "filled" => Some(Self::Filled),
            "closed" => Some(Self::Closed),
            _ => None,
        }
    }
}

impl fmt::Display for BlockStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One `[[block]]` entry in `crates/frob-conformance/registry/allocations.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocBlock {
    pub registry: RegistryKind,
    pub first: Option<u64>,
    pub last: Option<u64>,
    pub owner: String,
    pub section: String,
    pub count: u64,
    pub status: BlockStatus,
    pub void: Vec<u64>,
    pub milestone: Option<String>,
    pub tags: Vec<String>,
}

impl AllocBlock {
    /// Returns `true` if `first` and `last` are both assigned.
    #[must_use]
    pub const fn is_issued(&self) -> bool {
        self.first.is_some() && self.last.is_some()
    }

    /// Returns `true` if `first` and `last` are both omitted (pending request).
    #[must_use]
    pub const fn is_pending(&self) -> bool {
        self.first.is_none() && self.last.is_none()
    }

    /// Returns `true` if this block is issued and contains `num`.
    #[must_use]
    pub fn contains(&self, num: u64) -> bool {
        match (self.first, self.last) {
            (Some(lo), Some(hi)) => num >= lo && num <= hi,
            _ => false,
        }
    }

    /// Returns `true` if `num` is recorded as `void` in this block.
    #[must_use]
    pub fn is_void(&self, num: u64) -> bool {
        self.void.contains(&num)
    }

    /// Extract the set of chapter numbers authorized by this block's `section` and `owner`.
    /// Empty means no numeric chapter restriction could be inferred (e.g. an Appendix-only owner).
    #[must_use]
    pub fn allowed_chapters(&self) -> BTreeSet<u32> {
        let mut out = extract_section_chapters(&self.section);
        if let Some(ch) = extract_owner_chapter(&self.owner) {
            out.insert(ch);
        }
        out
    }

    /// Deterministic tag-to-number table for an issued block carrying provisional `tags`.
    #[must_use]
    pub fn tag_assignments(&self) -> Vec<TagAssignment> {
        let Some(first) = self.first else {
            return Vec::new();
        };
        self.tags
            .iter()
            .enumerate()
            .map(|(i, tag)| {
                let num = first + i as u64;
                TagAssignment {
                    owner: self.owner.clone(),
                    registry: self.registry,
                    tag: tag.clone(),
                    number: num,
                    id: self.registry.format_id(num),
                }
            })
            .collect()
    }
}

/// Complete parsed `allocations.toml` ledger (`frob.gauntlet.alloc/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocationLedger {
    pub schema: String,
    pub blocks: Vec<AllocBlock>,
}

impl Default for AllocationLedger {
    fn default() -> Self {
        Self {
            schema: ALLOCATIONS_SCHEMA.to_owned(),
            blocks: Vec::new(),
        }
    }
}

/// Typed refusal returned by the allocation ledger parser and validator.
///
/// Always formats with `reason=<id>` so logs and tests can assert the exact
/// `N38-REF` reason identifier (`unallocated-number`, `missing-number`,
/// `provisional-tag-past-due`, `reused`, `removed`, `out-of-order`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocError {
    pub file: String,
    pub target: Option<String>,
    pub reason: HarnessReason,
    pub message: String,
}

impl AllocError {
    #[must_use]
    pub fn new(
        file: impl Into<String>,
        target: Option<String>,
        reason: HarnessReason,
        message: impl Into<String>,
    ) -> Self {
        Self {
            file: file.into(),
            target,
            reason,
            message: message.into(),
        }
    }
}

impl fmt::Display for AllocError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "reason={} {}", self.reason.as_str(), self.file)?;
        if let Some(ref target) = self.target {
            write!(f, " [{target}]")?;
        }
        write!(f, ": {}", self.message)
    }
}

impl std::error::Error for AllocError {}

/// Summary emitted by [`validate_ledger`] (order-independent under block permutation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocReport {
    pub ka_blocks: Vec<IssuedBlockSummary>,
    pub cx_blocks: Vec<IssuedBlockSummary>,
    pub ka_pending: usize,
    pub cx_pending: usize,
    pub ka_next_free: u64,
    pub cx_next_free: u64,
}

/// Canonical summary of one issued block, sorted by `(registry, first)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedBlockSummary {
    pub registry: RegistryKind,
    pub first: u64,
    pub last: u64,
    pub count: u64,
    pub owner: String,
    pub section: String,
    pub status: BlockStatus,
    pub void: Vec<u64>,
}

/// Mapping from a provisional tag to its issued registry number in table order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagAssignment {
    pub owner: String,
    pub registry: RegistryKind,
    pub tag: String,
    pub number: u64,
    pub id: String,
}

/// Result of running [`issue_pending`] on an [`AllocationLedger`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueReport {
    pub newly_issued: Vec<IssuedBlockSummary>,
    pub tag_table: Vec<TagAssignment>,
    pub ka_next_free: u64,
    pub cx_next_free: u64,
}

impl IssueReport {
    /// Deterministic, human-readable tag-to-number table printed by `--ignored issue`.
    #[must_use]
    pub fn format_tag_table(&self) -> String {
        let mut out = String::new();
        for b in &self.newly_issued {
            let _ = writeln!(
                out,
                "issued registry={} owner={} first={} last={} count={} ({}..={})",
                b.registry.as_str(),
                b.owner,
                b.first,
                b.last,
                b.count,
                b.registry.format_id(b.first),
                b.registry.format_id(b.last)
            );
        }
        for row in &self.tag_table {
            let _ = writeln!(
                out,
                "tag_map owner={} registry={} tag={} -> {}",
                row.owner,
                row.registry.as_str(),
                row.tag,
                row.id
            );
        }
        out
    }
}

/// Specification of a provisional tag tracked for Rule 5 (`provisional-tag-past-due`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionalTagSpec {
    pub tag: String,
    pub owner: String,
    pub registry: RegistryKind,
    /// Milestone at which the provisional tag becomes past due once the owner's block is issued.
    pub milestone: String,
}

/// One Rule-5 violation naming the exact file and field/location.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct TagViolation {
    pub file: String,
    pub field: String,
    pub tag: String,
    pub owner: String,
    pub reason: HarnessReason,
    pub detail: String,
}

impl fmt::Display for TagViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "reason={} {} [{}]: provisional tag `{}` (owner `{}`): {}",
            self.reason.as_str(),
            self.file,
            self.field,
            self.tag,
            self.owner,
            self.detail
        )
    }
}

impl AllocationLedger {
    /// Load `crates/frob-conformance/registry/allocations.toml` under `root`.
    /// Returns `Ok(None)` when the file does not exist.
    pub fn load_optional(root: &Path) -> Result<Option<Self>, AllocError> {
        let path = root.join(ALLOCATIONS_PATH);
        match fs::read(&path) {
            Ok(bytes) => Self::parse_bytes(&bytes, ALLOCATIONS_PATH).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(AllocError::new(
                ALLOCATIONS_PATH,
                None,
                HarnessReason::UnallocatedNumber,
                format!("failed reading `{}`: {e}", path.display()),
            )),
        }
    }

    /// Load `crates/frob-conformance/registry/allocations.toml` under `root` (must exist).
    pub fn load(root: &Path) -> Result<Self, AllocError> {
        let path = root.join(ALLOCATIONS_PATH);
        let bytes = fs::read(&path).map_err(|e| {
            AllocError::new(
                ALLOCATIONS_PATH,
                None,
                HarnessReason::MissingNumber,
                format!("failed reading `{}`: {e}", path.display()),
            )
        })?;
        Self::parse_bytes(&bytes, ALLOCATIONS_PATH)
    }

    /// Parse strict TOML text into an [`AllocationLedger`].
    pub fn parse_str(input: &str, file: &str) -> Result<Self, AllocError> {
        Self::parse_bytes(input.as_bytes(), file)
    }

    /// Parse strict TOML bytes into an [`AllocationLedger`].
    pub fn parse_bytes(bytes: &[u8], file: &str) -> Result<Self, AllocError> {
        let root = toml::parse(bytes).map_err(|e| {
            AllocError::new(
                file,
                None,
                HarnessReason::UnallocatedNumber,
                format!("TOML parse error: {e}"),
            )
        })?;
        let mut top = Fields::new(root, file);
        let schema = top.require_str("schema").map_err(|e| {
            AllocError::new(file, None, HarnessReason::UnallocatedNumber, e.to_string())
        })?;
        if schema != ALLOCATIONS_SCHEMA {
            return Err(AllocError::new(
                file,
                None,
                HarnessReason::UnallocatedNumber,
                format!("expected schema `{ALLOCATIONS_SCHEMA}`, found `{schema}`"),
            ));
        }

        let mut blocks = Vec::new();
        if let Some(arr) = top.opt_array("block").map_err(|e| {
            AllocError::new(file, None, HarnessReason::UnallocatedNumber, e.to_string())
        })? {
            for (idx, sp) in arr.into_iter().enumerate() {
                let ctx = format!("block[{idx}]");
                let Value::Table(tbl) = sp.value else {
                    return Err(AllocError::new(
                        file,
                        Some(ctx),
                        HarnessReason::UnallocatedNumber,
                        "each `[[block]]` entry must be a TOML table",
                    ));
                };
                let mut f = Fields::new(tbl, &ctx);
                let reg_s = f.require_str("registry").map_err(|e| {
                    AllocError::new(
                        file,
                        Some(ctx.clone()),
                        HarnessReason::UnallocatedNumber,
                        e.to_string(),
                    )
                })?;
                let Some(registry) = RegistryKind::parse(&reg_s) else {
                    return Err(AllocError::new(
                        file,
                        Some(ctx),
                        HarnessReason::UnallocatedNumber,
                        format!("invalid `registry` `{reg_s}` (expected `ka` or `cx`)"),
                    ));
                };
                let first = parse_opt_pos_u64(&mut f, "first", file, &ctx)?;
                let last = parse_opt_pos_u64(&mut f, "last", file, &ctx)?;
                let owner = f.require_str("owner").map_err(|e| {
                    AllocError::new(
                        file,
                        Some(ctx.clone()),
                        HarnessReason::UnallocatedNumber,
                        e.to_string(),
                    )
                })?;
                let section = f.require_str("section").map_err(|e| {
                    AllocError::new(
                        file,
                        Some(ctx.clone()),
                        HarnessReason::UnallocatedNumber,
                        e.to_string(),
                    )
                })?;
                let count_i = f.require_int("count").map_err(|e| {
                    AllocError::new(
                        file,
                        Some(ctx.clone()),
                        HarnessReason::UnallocatedNumber,
                        e.to_string(),
                    )
                })?;
                if count_i <= 0 {
                    return Err(AllocError::new(
                        file,
                        Some(ctx),
                        HarnessReason::UnallocatedNumber,
                        format!("`count` must be positive, found {count_i}"),
                    ));
                }
                let count = count_i as u64;
                let status_s = f.require_str("status").map_err(|e| {
                    AllocError::new(
                        file,
                        Some(ctx.clone()),
                        HarnessReason::UnallocatedNumber,
                        e.to_string(),
                    )
                })?;
                let Some(status) = BlockStatus::parse(&status_s) else {
                    return Err(AllocError::new(
                        file,
                        Some(ctx),
                        HarnessReason::UnallocatedNumber,
                        format!(
                            "invalid `status` `{status_s}` (expected `reserved`, `filling`, `filled`, or `closed`)"
                        ),
                    ));
                };

                let mut void = Vec::new();
                if let Some(varr) = f.opt_array("void").map_err(|e| {
                    AllocError::new(
                        file,
                        Some(ctx.clone()),
                        HarnessReason::UnallocatedNumber,
                        e.to_string(),
                    )
                })? {
                    for (vi, vsp) in varr.into_iter().enumerate() {
                        let Some(v) = vsp.value.as_int() else {
                            return Err(AllocError::new(
                                file,
                                Some(ctx),
                                HarnessReason::UnallocatedNumber,
                                format!("`void[{vi}]` must be a positive integer"),
                            ));
                        };
                        if v <= 0 {
                            return Err(AllocError::new(
                                file,
                                Some(ctx),
                                HarnessReason::UnallocatedNumber,
                                format!("`void[{vi}]` must be positive, found {v}"),
                            ));
                        }
                        void.push(v as u64);
                    }
                }

                let milestone = f.opt_str("milestone").map_err(|e| {
                    AllocError::new(
                        file,
                        Some(ctx.clone()),
                        HarnessReason::UnallocatedNumber,
                        e.to_string(),
                    )
                })?;

                let mut tags = Vec::new();
                if let Some(tarr) = f.opt_array("tags").map_err(|e| {
                    AllocError::new(
                        file,
                        Some(ctx.clone()),
                        HarnessReason::UnallocatedNumber,
                        e.to_string(),
                    )
                })? {
                    for (ti, tsp) in tarr.into_iter().enumerate() {
                        let Some(ts) = tsp.value.as_str() else {
                            return Err(AllocError::new(
                                file,
                                Some(ctx),
                                HarnessReason::UnallocatedNumber,
                                format!("`tags[{ti}]` must be a string"),
                            ));
                        };
                        tags.push(ts.to_owned());
                    }
                }

                f.finish().map_err(|e| {
                    AllocError::new(
                        file,
                        Some(ctx),
                        HarnessReason::UnallocatedNumber,
                        e.to_string(),
                    )
                })?;

                blocks.push(AllocBlock {
                    registry,
                    first,
                    last,
                    owner,
                    section,
                    count,
                    status,
                    void,
                    milestone,
                    tags,
                });
            }
        }
        top.finish().map_err(|e| {
            AllocError::new(file, None, HarnessReason::UnallocatedNumber, e.to_string())
        })?;

        Ok(Self { schema, blocks })
    }

    /// Serialize deterministically to canonical `frob.gauntlet.alloc/1` TOML.
    #[must_use]
    pub fn to_canonical_toml(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "schema = {}", quote_toml(&self.schema));
        for b in &self.blocks {
            out.push_str("\n[[block]]\n");
            let _ = writeln!(out, "registry = {}", quote_toml(b.registry.as_str()));
            if let Some(first) = b.first {
                let _ = writeln!(out, "first = {first}");
            }
            if let Some(last) = b.last {
                let _ = writeln!(out, "last = {last}");
            }
            let _ = writeln!(out, "owner = {}", quote_toml(&b.owner));
            let _ = writeln!(out, "section = {}", quote_toml(&b.section));
            let _ = writeln!(out, "count = {}", b.count);
            let _ = writeln!(out, "status = {}", quote_toml(b.status.as_str()));
            if !b.void.is_empty() {
                let mut vs = b.void.clone();
                vs.sort_unstable();
                let parts: Vec<String> = vs.iter().map(u64::to_string).collect();
                let _ = writeln!(out, "void = [{}]", parts.join(", "));
            }
            if let Some(ref ms) = b.milestone {
                let _ = writeln!(out, "milestone = {}", quote_toml(ms));
            }
            if !b.tags.is_empty() {
                let parts: Vec<String> = b.tags.iter().map(|t| quote_toml(t)).collect();
                let _ = writeln!(out, "tags = [{}]", parts.join(", "));
            }
        }
        out
    }

    /// Look up the issued block containing `(registry, num)`.
    #[must_use]
    pub fn block_for(&self, registry: RegistryKind, num: u64) -> Option<&AllocBlock> {
        self.blocks
            .iter()
            .find(|b| b.registry == registry && b.contains(num))
    }

    /// Look up all issued blocks owned by `owner` in `registry`.
    #[must_use]
    pub fn issued_blocks_for_owner(&self, registry: RegistryKind, owner: &str) -> Vec<&AllocBlock> {
        self.blocks
            .iter()
            .filter(|b| b.registry == registry && b.is_issued() && b.owner == owner)
            .collect()
    }
}

fn parse_opt_pos_u64(
    f: &mut Fields,
    key: &str,
    file: &str,
    ctx: &str,
) -> Result<Option<u64>, AllocError> {
    match f.opt_int(key) {
        Ok(None) => Ok(None),
        Ok(Some(v)) if v > 0 => Ok(Some(v as u64)),
        Ok(Some(v)) => Err(AllocError::new(
            file,
            Some(ctx.to_owned()),
            HarnessReason::UnallocatedNumber,
            format!("`{key}` must be a positive integer, found {v}"),
        )),
        Err(e) => Err(AllocError::new(
            file,
            Some(ctx.to_owned()),
            HarnessReason::UnallocatedNumber,
            e.to_string(),
        )),
    }
}

fn quote_toml(s: &str) -> String {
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

/// Primary entry point matching `registry::alloc::validate`: validates the allocation ledger
/// structure (Rule 1) and returns an order-independent [`AllocReport`].
pub fn validate(ledger: &AllocationLedger, file: &str) -> Result<AllocReport, AllocError> {
    validate_ledger(ledger, file)
}

/// Validate Rule 1 (disjoint and contiguous blocks per registry family, independent of block
/// order in the file).
pub fn validate_ledger(ledger: &AllocationLedger, file: &str) -> Result<AllocReport, AllocError> {
    if ledger.schema != ALLOCATIONS_SCHEMA {
        return Err(AllocError::new(
            file,
            None,
            HarnessReason::UnallocatedNumber,
            format!(
                "invalid allocation ledger schema `{}` (expected `{ALLOCATIONS_SCHEMA}`)",
                ledger.schema
            ),
        ));
    }

    let mut ka_issued: Vec<&AllocBlock> = Vec::new();
    let mut cx_issued: Vec<&AllocBlock> = Vec::new();
    let mut ka_pending = 0usize;
    let mut cx_pending = 0usize;

    for (idx, b) in ledger.blocks.iter().enumerate() {
        let target = format!("{}:{}[{idx}]", b.registry.as_str(), b.owner);
        if b.owner.trim().is_empty() {
            return Err(AllocError::new(
                file,
                Some(target),
                HarnessReason::UnallocatedNumber,
                "block `owner` must be non-empty",
            ));
        }
        if b.section.trim().is_empty() {
            return Err(AllocError::new(
                file,
                Some(target),
                HarnessReason::UnallocatedNumber,
                "block `section` must be non-empty",
            ));
        }
        if b.count == 0 {
            return Err(AllocError::new(
                file,
                Some(target),
                HarnessReason::UnallocatedNumber,
                "block `count` must be at least 1",
            ));
        }
        if !b.tags.is_empty() && b.tags.len() as u64 > b.count {
            return Err(AllocError::new(
                file,
                Some(target),
                HarnessReason::UnallocatedNumber,
                format!(
                    "block declares {} provisional tags, exceeding `count = {}`",
                    b.tags.len(),
                    b.count
                ),
            ));
        }

        match (b.first, b.last) {
            (Some(first), Some(last)) => {
                let expected_last = first.checked_add(b.count - 1).ok_or_else(|| {
                    AllocError::new(
                        file,
                        Some(target.clone()),
                        HarnessReason::UnallocatedNumber,
                        "block range overflow",
                    )
                })?;
                if last != expected_last {
                    return Err(AllocError::new(
                        file,
                        Some(target),
                        HarnessReason::UnallocatedNumber,
                        format!(
                            "block range {first}..={last} disagrees with `count = {}` (expected last = {expected_last})",
                            b.count
                        ),
                    ));
                }
                let mut seen_void = BTreeSet::new();
                for &v in &b.void {
                    if v < first || v > last {
                        return Err(AllocError::new(
                            file,
                            Some(target.clone()),
                            HarnessReason::UnallocatedNumber,
                            format!("void number {v} lies outside block range {first}..={last}"),
                        ));
                    }
                    if !seen_void.insert(v) {
                        return Err(AllocError::new(
                            file,
                            Some(target.clone()),
                            HarnessReason::Reused,
                            format!("duplicate void number {v} in block `{}`", b.owner),
                        ));
                    }
                }
                match b.registry {
                    RegistryKind::Ka => ka_issued.push(b),
                    RegistryKind::Cx => cx_issued.push(b),
                }
            }
            (None, None) => {
                if !b.void.is_empty() {
                    return Err(AllocError::new(
                        file,
                        Some(target),
                        HarnessReason::UnallocatedNumber,
                        "pending request without `first`/`last` cannot declare `void` numbers",
                    ));
                }
                if b.status != BlockStatus::Reserved {
                    return Err(AllocError::new(
                        file,
                        Some(target),
                        HarnessReason::UnallocatedNumber,
                        format!(
                            "pending request without `first`/`last` must have status `reserved`, found `{}`",
                            b.status
                        ),
                    ));
                }
                match b.registry {
                    RegistryKind::Ka => ka_pending += 1,
                    RegistryKind::Cx => cx_pending += 1,
                }
            }
            _ => {
                return Err(AllocError::new(
                    file,
                    Some(target),
                    HarnessReason::UnallocatedNumber,
                    "block must specify both `first` and `last` or omit both",
                ));
            }
        }
    }

    let (ka_blocks, ka_next_free) = validate_family_blocks(RegistryKind::Ka, ka_issued, file)?;
    let (cx_blocks, cx_next_free) = validate_family_blocks(RegistryKind::Cx, cx_issued, file)?;

    Ok(AllocReport {
        ka_blocks,
        cx_blocks,
        ka_pending,
        cx_pending,
        ka_next_free,
        cx_next_free,
    })
}

fn validate_family_blocks(
    kind: RegistryKind,
    mut blocks: Vec<&AllocBlock>,
    file: &str,
) -> Result<(Vec<IssuedBlockSummary>, u64), AllocError> {
    // Sort by (first, last, owner) so permuting `[[block]]` order never changes the verdict.
    blocks.sort_by(|a, b| {
        a.first
            .cmp(&b.first)
            .then_with(|| a.last.cmp(&b.last))
            .then_with(|| a.owner.cmp(&b.owner))
    });

    let mut expected_next = kind.first_free();
    let mut summaries = Vec::with_capacity(blocks.len());

    for b in blocks {
        let first = b.first.expect("issued block has first");
        let last = b.last.expect("issued block has last");
        let target = format!("{}:{} ({first}..={last})", kind.as_str(), b.owner);

        if first < kind.first_free() {
            return Err(AllocError::new(
                file,
                Some(target),
                HarnessReason::Reused,
                format!(
                    "block starts at {first}, overlapping plan-time range 1..={}",
                    kind.plan_time_max()
                ),
            ));
        }

        if first < expected_next {
            return Err(AllocError::new(
                file,
                Some(target),
                HarnessReason::Reused,
                format!(
                    "block overlaps previous block (starts at {first}, expected {expected_next})"
                ),
            ));
        }

        if first > expected_next {
            return Err(AllocError::new(
                file,
                Some(target),
                HarnessReason::MissingNumber,
                format!(
                    "hole between blocks: expected next `{}` block to start at {expected_next} ({}), found {first}",
                    kind.as_str(),
                    kind.format_id(expected_next)
                ),
            ));
        }

        expected_next = last + 1;
        let mut void = b.void.clone();
        void.sort_unstable();
        summaries.push(IssuedBlockSummary {
            registry: kind,
            first,
            last,
            count: b.count,
            owner: b.owner.clone(),
            section: b.section.clone(),
            status: b.status,
            void,
        });
    }

    Ok((summaries, expected_next))
}

/// Issue `first` and `last` for every pending `[[block]]` request in committed file order
/// (Rule 6). Re-running on an already-issued ledger is a strict no-op (idempotent).
pub fn issue_pending(ledger: &mut AllocationLedger, file: &str) -> Result<IssueReport, AllocError> {
    let initial = validate_ledger(ledger, file)?;
    let mut next_ka = initial.ka_next_free;
    let mut next_cx = initial.cx_next_free;

    let mut newly_issued = Vec::new();
    let mut tag_table = Vec::new();

    for b in &mut ledger.blocks {
        if b.is_pending() {
            let next = match b.registry {
                RegistryKind::Ka => &mut next_ka,
                RegistryKind::Cx => &mut next_cx,
            };
            let first = *next;
            let last = first.checked_add(b.count - 1).ok_or_else(|| {
                AllocError::new(
                    file,
                    Some(b.owner.clone()),
                    HarnessReason::UnallocatedNumber,
                    "allocation counter overflow",
                )
            })?;
            b.first = Some(first);
            b.last = Some(last);
            *next = last + 1;

            newly_issued.push(IssuedBlockSummary {
                registry: b.registry,
                first,
                last,
                count: b.count,
                owner: b.owner.clone(),
                section: b.section.clone(),
                status: b.status,
                void: Vec::new(),
            });
            tag_table.extend(b.tag_assignments());
        }
    }

    // Re-validate post-issue invariants.
    let final_report = validate_ledger(ledger, file)?;
    Ok(IssueReport {
        newly_issued,
        tag_table,
        ka_next_free: final_report.ka_next_free,
        cx_next_free: final_report.cx_next_free,
    })
}

/// Validate append-only block history between a previous snapshot and the current ledger
/// (Rule 4: no block moved, removed, or shrunk; no `void` number removed or reissued).
pub fn validate_history(
    previous: &AllocationLedger,
    current: &AllocationLedger,
    used_numbers_ka: Option<&BTreeSet<u64>>,
    used_numbers_cx: Option<&BTreeSet<u64>>,
    file: &str,
) -> Result<(), AllocError> {
    validate_ledger(previous, file)?;
    validate_ledger(current, file)?;

    for prev in previous.blocks.iter().filter(|b| b.is_issued()) {
        let prev_first = prev.first.expect("issued");
        let prev_last = prev.last.expect("issued");
        let target = format!(
            "{}:{} ({prev_first}..={prev_last})",
            prev.registry, prev.owner
        );

        // Locate matching block by (registry, owner, first) — or detect move/removal.
        let matched = current.blocks.iter().find(|c| {
            c.registry == prev.registry && c.owner == prev.owner && c.first == prev.first
        });

        let Some(curr) = matched else {
            let moved = current
                .blocks
                .iter()
                .find(|c| c.registry == prev.registry && c.owner == prev.owner && c.is_issued());
            if let Some(m) = moved {
                return Err(AllocError::new(
                    file,
                    Some(target),
                    HarnessReason::Renumbered,
                    format!(
                        "block `{}` moved from {prev_first}..={prev_last} to {}..={} (blocks are append-only)",
                        prev.owner,
                        m.first.unwrap_or(0),
                        m.last.unwrap_or(0)
                    ),
                ));
            }
            return Err(AllocError::new(
                file,
                Some(target),
                HarnessReason::Removed,
                format!(
                    "previously issued block `{}` ({prev_first}..={prev_last}) was removed",
                    prev.owner
                ),
            ));
        };

        let curr_last = curr.last.expect("issued");
        if curr_last < prev_last || curr.count < prev.count {
            return Err(AllocError::new(
                file,
                Some(target),
                HarnessReason::Removed,
                format!(
                    "block `{}` shrunk from {prev_first}..={prev_last} (count {}) to {prev_first}..={curr_last} (count {})",
                    prev.owner, prev.count, curr.count
                ),
            ));
        }

        // Check void monotonicity: every previously void number stays void and is never reissued.
        for &v in &prev.void {
            if !curr.is_void(v) {
                return Err(AllocError::new(
                    file,
                    Some(target.clone()),
                    HarnessReason::Reused,
                    format!(
                        "void number {} ({}) was removed from block `{}` (void numbers are never reissued)",
                        v,
                        prev.registry.format_id(v),
                        prev.owner
                    ),
                ));
            }
        }
    }

    // Check against active used numbers if supplied: no used number may fall outside its block
    // or collide with a void number.
    for (kind, used_opt) in [
        (RegistryKind::Ka, used_numbers_ka),
        (RegistryKind::Cx, used_numbers_cx),
    ] {
        if let Some(used) = used_opt {
            for &num in used {
                if num > kind.plan_time_max() {
                    let Some(blk) = current.block_for(kind, num) else {
                        return Err(AllocError::new(
                            file,
                            Some(kind.format_id(num)),
                            HarnessReason::UnallocatedNumber,
                            format!(
                                "used number {} lies outside any issued `{}` block (block shrunk below used number or missing)",
                                kind.format_id(num),
                                kind.as_str()
                            ),
                        ));
                    };
                    if blk.is_void(num) {
                        return Err(AllocError::new(
                            file,
                            Some(kind.format_id(num)),
                            HarnessReason::Reused,
                            format!(
                                "number {} is marked `void` in block `{}` and cannot be reissued",
                                kind.format_id(num),
                                blk.owner
                            ),
                        ));
                    }
                }
            }
        }
    }

    Ok(())
}

/// Extract numeric chapter numbers (`§20.16` -> `20`, `§38.17, §38.18` -> `38`, `C-12` -> `10`,
/// `Part 0` -> `0`) from a section string.
#[must_use]
pub fn extract_section_chapters(section: &str) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    let trimmed = section.trim();
    if trimmed.is_empty() {
        return out;
    }
    if trimmed.starts_with("C-") || trimmed.contains(" C-") {
        out.insert(10);
    }
    if trimmed.starts_with("Part 0") || trimmed.starts_with("§0") {
        out.insert(0);
    }
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // UTF-8 encoding of '§' is [0xC2, 0xA7].
        if i + 1 < bytes.len() && bytes[i] == 0xC2 && bytes[i + 1] == 0xA7 {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 2
                && let Ok(ch) = trimmed[i + 2..j].parse::<u32>()
            {
                out.insert(ch);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// Extract a chapter number from an owner bead key such as `N38-KA`, `N20-KA`, `N15-CX`,
/// `N10c-04`, `N19c-28`, `N22c-04`, `N23a-37`.
#[must_use]
pub fn extract_owner_chapter(owner: &str) -> Option<u32> {
    let rest = owner.trim().strip_prefix('N')?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<u32>().ok()
}

/// Validate known-answer rows against an [`AllocationLedger`] (Rules 1, 2, 3).
///
/// When `pending_plan_ranges` is `Some(ranges)`, plan-time chapter blocks that have entered zero
/// rows so far are exempted from the `1..=835` hole check (mirroring [`validate_cx_rows`]) while
/// holes inside any entered block or anywhere above `835` outside a `reserved`/`filling` block
/// are refused with `missing-number`.
pub fn validate_ka_rows(
    ledger: &AllocationLedger,
    rows: &[Row],
    file: &str,
    check_contiguity: bool,
    pending_plan_ranges: Option<&[(u64, u64)]>,
) -> Result<(), AllocError> {
    validate_ledger(ledger, ALLOCATIONS_PATH)?;

    let mut present = BTreeSet::new();
    for row in rows {
        if row.id.trim().is_empty() {
            continue;
        }
        let Some(num) = ka_number(&row.id) else {
            continue;
        };
        present.insert(num);

        if num > PLAN_TIME_KA_MAX {
            let Some(blk) = ledger.block_for(RegistryKind::Ka, num) else {
                return Err(AllocError::new(
                    file,
                    Some(row.id.clone()),
                    HarnessReason::UnallocatedNumber,
                    format!(
                        "`{}` exceeds plan-time maximum KA-{PLAN_TIME_KA_MAX} and lies in no issued `ka` block of `{ALLOCATIONS_PATH}`",
                        row.id
                    ),
                ));
            };
            if blk.is_void(num) {
                return Err(AllocError::new(
                    file,
                    Some(row.id.clone()),
                    HarnessReason::UnallocatedNumber,
                    format!(
                        "`{}` is marked `void` in block `{}` and can never be reissued",
                        row.id, blk.owner
                    ),
                ));
            }
            let allowed = blk.allowed_chapters();
            let row_chapters = extract_section_chapters(&row.section);
            if !allowed.is_empty() && !row_chapters.is_empty() && row_chapters.is_disjoint(&allowed)
            {
                return Err(AllocError::new(
                    file,
                    Some(row.id.clone()),
                    HarnessReason::UnallocatedNumber,
                    format!(
                        "`{}` (section `{}`) belongs to chapter {:?}, outside block `{}` ({}..={}, section `{}`)",
                        row.id,
                        row.section,
                        row_chapters,
                        blk.owner,
                        blk.first.unwrap_or(0),
                        blk.last.unwrap_or(0),
                        blk.section
                    ),
                ));
            }
        }
    }

    if check_contiguity {
        check_amended_contiguity(
            RegistryKind::Ka,
            ledger,
            &present,
            pending_plan_ranges,
            file,
        )?;
    }

    Ok(())
}

/// Validate counterexample rows against an [`AllocationLedger`] (Rules 1, 2, 3).
///
/// When `pending_plan_ranges` is `Some(ranges)`, plan-time chapters that have entered zero rows
/// so far are exempted from the `1..=384` hole check while holes inside any entered chapter or
/// anywhere above `384` outside a `reserved`/`filling` block are refused with `missing-number`.
pub fn validate_cx_rows(
    ledger: &AllocationLedger,
    rows: &[Counterexample],
    file: &str,
    check_contiguity: bool,
    pending_plan_ranges: Option<&[(u64, u64)]>,
) -> Result<(), AllocError> {
    validate_ledger(ledger, ALLOCATIONS_PATH)?;

    let mut present = BTreeSet::new();
    for row in rows {
        let Some(num) = cx_number(&row.id) else {
            continue;
        };
        present.insert(num);

        if num > PLAN_TIME_CX_MAX {
            let Some(blk) = ledger.block_for(RegistryKind::Cx, num) else {
                return Err(AllocError::new(
                    file,
                    Some(row.id.clone()),
                    HarnessReason::UnallocatedNumber,
                    format!(
                        "`{}` exceeds plan-time maximum CX-{PLAN_TIME_CX_MAX} and lies in no issued `cx` block of `{ALLOCATIONS_PATH}`",
                        row.id
                    ),
                ));
            };
            if blk.is_void(num) {
                return Err(AllocError::new(
                    file,
                    Some(row.id.clone()),
                    HarnessReason::UnallocatedNumber,
                    format!(
                        "`{}` is marked `void` in block `{}` and can never be reissued",
                        row.id, blk.owner
                    ),
                ));
            }
            let allowed = blk.allowed_chapters();
            let row_chapters = extract_section_chapters(&row.defined_in);
            if !allowed.is_empty() && !row_chapters.is_empty() && row_chapters.is_disjoint(&allowed)
            {
                return Err(AllocError::new(
                    file,
                    Some(row.id.clone()),
                    HarnessReason::UnallocatedNumber,
                    format!(
                        "`{}` (defined_in `{}`) belongs to chapter {:?}, outside block `{}` ({}..={}, section `{}`)",
                        row.id,
                        row.defined_in,
                        row_chapters,
                        blk.owner,
                        blk.first.unwrap_or(0),
                        blk.last.unwrap_or(0),
                        blk.section
                    ),
                ));
            }
        }
    }

    if check_contiguity {
        check_amended_contiguity(
            RegistryKind::Cx,
            ledger,
            &present,
            pending_plan_ranges,
            file,
        )?;
    }

    Ok(())
}

/// Rule 3 amended contiguity check shared by KA and CX loaders.
pub fn check_amended_contiguity(
    kind: RegistryKind,
    ledger: &AllocationLedger,
    present: &BTreeSet<u64>,
    pending_plan_ranges: Option<&[(u64, u64)]>,
    file: &str,
) -> Result<(), AllocError> {
    let Some(&max_present) = present.iter().next_back() else {
        return Ok(());
    };

    for n in 1..=max_present {
        if present.contains(&n) {
            continue;
        }
        if n <= kind.plan_time_max() {
            if let Some(ranges) = pending_plan_ranges
                && ranges.iter().any(|&(lo, hi)| n >= lo && n <= hi)
            {
                continue;
            }
            return Err(AllocError::new(
                file,
                Some(kind.format_id(n)),
                HarnessReason::MissingNumber,
                format!(
                    "missing plan-time identifier `{}` (hole outside any reserved/filling block)",
                    kind.format_id(n)
                ),
            ));
        }

        match ledger.block_for(kind, n) {
            Some(blk) if blk.status.allows_holes() || blk.is_void(n) => {}
            Some(blk) => {
                return Err(AllocError::new(
                    file,
                    Some(kind.format_id(n)),
                    HarnessReason::MissingNumber,
                    format!(
                        "missing `{}` inside `{}` block `{}` (not marked `void`)",
                        kind.format_id(n),
                        blk.status,
                        blk.owner
                    ),
                ));
            }
            None => {
                return Err(AllocError::new(
                    file,
                    Some(kind.format_id(n)),
                    HarnessReason::MissingNumber,
                    format!(
                        "missing `{}` outside any issued block of `{ALLOCATIONS_PATH}`",
                        kind.format_id(n)
                    ),
                ));
            }
        }
    }

    // Also verify every `filled` or `closed` block has no missing non-void numbers even above
    // `max_present`.
    for blk in ledger
        .blocks
        .iter()
        .filter(|b| b.registry == kind && b.is_issued() && !b.status.allows_holes())
    {
        let first = blk.first.expect("issued");
        let last = blk.last.expect("issued");
        for n in first..=last {
            if present.contains(&n) {
                continue;
            }
            if blk.status == BlockStatus::Closed && blk.is_void(n) {
                continue;
            }
            return Err(AllocError::new(
                file,
                Some(kind.format_id(n)),
                HarnessReason::MissingNumber,
                format!(
                    "block `{}` has status `{}` but `{}` is neither present nor `void`",
                    blk.owner,
                    blk.status,
                    kind.format_id(n)
                ),
            ));
        }
    }

    Ok(())
}

/// Rule 5: Audit registries, test files, and derivation files under `root` for provisional tags
/// that are past due at `current_milestone` (once the owner's block has been issued in `ledger`).
///
/// Exact exemptions (Rule 5 + Round-4 Review Note 1):
/// 1. The `slug` field of a numbered `KA` or `CX` row (`id != ""`).
/// 2. The plant id `<planting-bead>:<name>` of a numbered `CX` entry wherever it names that
///    plant:
///    - in the numbered `CX` entry's `plant` list,
///    - in a `KA` row's `control` cell text naming that exact plant id,
///    - in a `controls.toml` entry's `target`, `feature`, or `fixture` derived from that plant.
///
/// Every other occurrence (unnumbered row, `id`, `same_as`, `nc`, `case_supplied_by`,
/// `gates.toml` citation, test function name, derivation filename or body) fails with
/// `HarnessReason::ProvisionalTagPastDue` naming the file and field.
pub fn validate_provisional_tags(
    root: &Path,
    ledger: &AllocationLedger,
    current_milestone: &str,
    extra_tags: &[ProvisionalTagSpec],
) -> Result<(), Vec<TagViolation>> {
    let Some(curr_ord) = parse_milestone_ord(current_milestone) else {
        return Err(vec![TagViolation {
            file: ALLOCATIONS_PATH.to_owned(),
            field: "milestone".to_owned(),
            tag: String::new(),
            owner: String::new(),
            reason: HarnessReason::ProvisionalTagPastDue,
            detail: format!("invalid current milestone `{current_milestone}`"),
        }]);
    };

    // Collect every past-due provisional tag: block is issued for `(registry, owner)` AND
    // owner's milestone <= current_milestone.
    let mut active_tags: Vec<ProvisionalTagSpec> = Vec::new();
    for blk in ledger.blocks.iter().filter(|b| b.is_issued()) {
        if let Some(ref ms) = blk.milestone
            && let Some(ord) = parse_milestone_ord(ms)
            && ord <= curr_ord
        {
            for tag in &blk.tags {
                if !tag.trim().is_empty() {
                    active_tags.push(ProvisionalTagSpec {
                        tag: tag.clone(),
                        owner: blk.owner.clone(),
                        registry: blk.registry,
                        milestone: ms.clone(),
                    });
                }
            }
        }
    }
    for spec in extra_tags {
        if spec.tag.trim().is_empty() {
            continue;
        }
        let has_block = !ledger
            .issued_blocks_for_owner(spec.registry, &spec.owner)
            .is_empty();
        let ms_due = parse_milestone_ord(&spec.milestone).is_some_and(|ord| ord <= curr_ord);
        if has_block && ms_due {
            active_tags.push(spec.clone());
        }
    }

    if active_tags.is_empty() {
        return Ok(());
    }

    // Parse live/scratch CX, KA, and controls registries when present.
    let cxs = load_cxs_optional(root);
    let kas = load_kas_optional(root);
    let ctrls = load_controls_optional(root);

    // Build set of exempt plant ids declared on numbered CX entries, plus the plant suffix
    // names derived from those plant ids (e.g. `N18b-40:trac-resid` -> suffix `trac-resid`)
    // and which numbered CX ids own them.
    let mut exempt_plant_ids: BTreeSet<String> = BTreeSet::new();
    let mut exempt_plant_suffixes_by_cx: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut all_exempt_plant_suffixes: BTreeSet<String> = BTreeSet::new();

    if let Some(ref cx_reg) = cxs {
        for row in cx_reg.all() {
            if !row.id.trim().is_empty() {
                for p in &row.plant {
                    let pid = p.id.trim();
                    if !pid.is_empty() {
                        exempt_plant_ids.insert(pid.to_owned());
                        if let Some((_, suffix)) = pid.split_once(':') {
                            let s = suffix.trim();
                            if !s.is_empty() {
                                exempt_plant_suffixes_by_cx
                                    .entry(row.id.clone())
                                    .or_default()
                                    .insert(s.to_owned());
                                all_exempt_plant_suffixes.insert(s.to_owned());
                            }
                        }
                    }
                }
            }
        }
    }

    let mut violations = Vec::new();

    // 1. Audit `counterexamples.toml`.
    if let Some(ref cx_reg) = cxs {
        for row in cx_reg.all() {
            let is_numbered = !row.id.trim().is_empty();
            for spec in &active_tags {
                let tag = spec.tag.as_str();
                if contains_token(&row.id, tag) {
                    push_tag_violation(
                        &mut violations,
                        COUNTEREXAMPLES_PATH,
                        &format!("{}.id", row.id),
                        spec,
                        "provisional tag appears in counterexample `id`",
                    );
                }
                if !is_numbered && row.slug.as_deref().is_some_and(|s| contains_token(s, tag)) {
                    push_tag_violation(
                        &mut violations,
                        COUNTEREXAMPLES_PATH,
                        "unnumbered.slug",
                        spec,
                        "unnumbered counterexample still carries past-due provisional tag",
                    );
                }
                if contains_token(&row.same_as, tag) {
                    push_tag_violation(
                        &mut violations,
                        COUNTEREXAMPLES_PATH,
                        &format!("{}.same_as", row.id),
                        spec,
                        "provisional tag appears in `same_as`",
                    );
                }
                if contains_token(&row.case_supplied_by, tag) {
                    push_tag_violation(
                        &mut violations,
                        COUNTEREXAMPLES_PATH,
                        &format!("{}.case_supplied_by", row.id),
                        spec,
                        "provisional tag appears in `case_supplied_by`",
                    );
                }
                if contains_token(&row.rule, tag)
                    || row.rule_ids.iter().any(|r| contains_token(r, tag))
                {
                    push_tag_violation(
                        &mut violations,
                        COUNTEREXAMPLES_PATH,
                        &format!("{}.rule", row.id),
                        spec,
                        "provisional tag appears in `rule`/`rule_ids`",
                    );
                }
                // `plant`: exempt when the CX row is numbered and `plant.id` is an exempt plant id
                // (`<bead>:<name>`).
                for p in &row.plant {
                    if !is_numbered && contains_token(&p.id, tag) {
                        push_tag_violation(
                            &mut violations,
                            COUNTEREXAMPLES_PATH,
                            "unnumbered.plant",
                            spec,
                            "provisional tag in plant of unnumbered counterexample",
                        );
                    }
                }
            }
        }
    } else if let Ok(raw_cx) = fs::read_to_string(root.join(COUNTEREXAMPLES_PATH)) {
        for spec in &active_tags {
            if contains_token(&raw_cx, &spec.tag) {
                push_tag_violation(
                    &mut violations,
                    COUNTEREXAMPLES_PATH,
                    "raw",
                    spec,
                    "provisional tag appears in unparsed `counterexamples.toml`",
                );
            }
        }
    }

    // 2. Audit `known_answers.toml`.
    if let Some(ref ka_reg) = kas {
        for row in ka_reg.all() {
            let is_numbered = !row.id.trim().is_empty();
            let rkey = if is_numbered {
                row.id.as_str()
            } else {
                row.slug.as_str()
            };
            for spec in &active_tags {
                let tag = spec.tag.as_str();
                if contains_token(&row.id, tag) {
                    push_tag_violation(
                        &mut violations,
                        KNOWN_ANSWERS_PATH,
                        &format!("{rkey}.id"),
                        spec,
                        "provisional tag appears in known-answer `id`",
                    );
                }
                // `slug` is exempt ONLY on a numbered row (`id != ""`).
                if !is_numbered && contains_token(&row.slug, tag) {
                    push_tag_violation(
                        &mut violations,
                        KNOWN_ANSWERS_PATH,
                        &format!("{rkey}.slug"),
                        spec,
                        "unnumbered known-answer row still carries past-due provisional tag",
                    );
                }
                if contains_token(&row.same_as, tag) {
                    push_tag_violation(
                        &mut violations,
                        KNOWN_ANSWERS_PATH,
                        &format!("{rkey}.same_as"),
                        spec,
                        "provisional tag appears in `same_as`",
                    );
                }
                if contains_token(&row.owner, tag) {
                    push_tag_violation(
                        &mut violations,
                        KNOWN_ANSWERS_PATH,
                        &format!("{rkey}.owner"),
                        spec,
                        "provisional tag appears in `owner`",
                    );
                }
                if contains_token(&row.derivation, tag) {
                    push_tag_violation(
                        &mut violations,
                        KNOWN_ANSWERS_PATH,
                        &format!("{rkey}.derivation"),
                        spec,
                        "provisional tag appears in `derivation` path",
                    );
                }
                for nc in &row.control.nc {
                    if contains_token(nc, tag) {
                        push_tag_violation(
                            &mut violations,
                            KNOWN_ANSWERS_PATH,
                            &format!("{rkey}.control.nc"),
                            spec,
                            "provisional tag appears in `control.nc`",
                        );
                    }
                }
                // `control.text`: exempt ONLY where the occurrence is inside an exempt plant id
                // `<bead>:<name>` belonging to a numbered CX entry.
                if contains_non_exempt_plant_token(&row.control.text, tag, &exempt_plant_ids) {
                    push_tag_violation(
                        &mut violations,
                        KNOWN_ANSWERS_PATH,
                        &format!("{rkey}.control.text"),
                        spec,
                        "provisional tag appears in `control.text` outside an exempt numbered plant id",
                    );
                }
            }
        }
    } else if let Ok(raw_ka) = fs::read_to_string(root.join(KNOWN_ANSWERS_PATH)) {
        for spec in &active_tags {
            if contains_token(&raw_ka, &spec.tag) {
                push_tag_violation(
                    &mut violations,
                    KNOWN_ANSWERS_PATH,
                    "raw",
                    spec,
                    "provisional tag appears in unparsed `known_answers.toml`",
                );
            }
        }
    }

    // 3. Audit `controls.toml`.
    if let Some(ref ctrl_reg) = ctrls {
        for ctrl in ctrl_reg.all() {
            // Check whether this control belongs to a numbered CX entry with an exempt plant id.
            let target_is_exempt_plant = exempt_plant_ids.contains(ctrl.target.trim());
            let seeded_from_exempt_cx = exempt_plant_suffixes_by_cx.contains_key(ctrl.seed.trim());
            let ctrl_exempt_suffixes = exempt_plant_suffixes_by_cx.get(ctrl.seed.trim());

            for spec in &active_tags {
                let tag = spec.tag.as_str();
                if contains_token(&ctrl.id, tag) {
                    push_tag_violation(
                        &mut violations,
                        CONTROLS_PATH,
                        &format!("{}.id", ctrl.id),
                        spec,
                        "provisional tag appears in control `id`",
                    );
                }
                if contains_token(&ctrl.seed, tag) {
                    push_tag_violation(
                        &mut violations,
                        CONTROLS_PATH,
                        &format!("{}.seed", ctrl.id),
                        spec,
                        "provisional tag appears in control `seed`",
                    );
                }
                for g in &ctrl.gate {
                    if contains_token(g, tag) {
                        push_tag_violation(
                            &mut violations,
                            CONTROLS_PATH,
                            &format!("{}.gate", ctrl.id),
                            spec,
                            "provisional tag appears in control `gate`",
                        );
                    }
                }
                // `target`: exempt when it names an exempt plant id of a numbered CX entry.
                if !target_is_exempt_plant && contains_token(&ctrl.target, tag) {
                    push_tag_violation(
                        &mut violations,
                        CONTROLS_PATH,
                        &format!("{}.target", ctrl.id),
                        spec,
                        "provisional tag appears in control `target` outside an exempt plant id",
                    );
                }
                // `feature` / `fixture`: exempt when derived from an exempt plant of a numbered CX.
                let feature_exempt = (target_is_exempt_plant || seeded_from_exempt_cx)
                    && (ctrl_exempt_suffixes.is_some_and(|s| s.contains(tag))
                        || all_exempt_plant_suffixes.contains(tag));
                if !feature_exempt {
                    if let Some(ref feat) = ctrl.feature
                        && contains_token(feat, tag)
                    {
                        push_tag_violation(
                            &mut violations,
                            CONTROLS_PATH,
                            &format!("{}.feature", ctrl.id),
                            spec,
                            "provisional tag appears in control `feature` outside an exempt plant",
                        );
                    }
                    if let Some(ref fixt) = ctrl.fixture
                        && contains_token(fixt, tag)
                    {
                        push_tag_violation(
                            &mut violations,
                            CONTROLS_PATH,
                            &format!("{}.fixture", ctrl.id),
                            spec,
                            "provisional tag appears in control `fixture` outside an exempt plant",
                        );
                    }
                }
            }
        }
    }

    // 4. Audit `registries/gates.toml` citations if present.
    let gates_path = root.join("registries/gates.toml");
    if let Ok(gates_text) = fs::read_to_string(&gates_path) {
        for spec in &active_tags {
            if contains_token(&gates_text, &spec.tag) {
                push_tag_violation(
                    &mut violations,
                    "registries/gates.toml",
                    "gate",
                    spec,
                    "provisional tag still cited in `registries/gates.toml`",
                );
            }
        }
    }

    // 5. Audit Rust test names under `tests/` and `crates/*/tests/`.
    let mut test_files = Vec::new();
    collect_files_with_ext(&root.join("tests"), "rs", &mut test_files);
    if let Ok(entries) = fs::read_dir(root.join("crates")) {
        let mut dirs: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for crate_dir in dirs {
            collect_files_with_ext(&crate_dir.join("tests"), "rs", &mut test_files);
        }
    }
    test_files.sort();
    for tf in test_files {
        let rel = tf
            .strip_prefix(root)
            .unwrap_or(&tf)
            .to_string_lossy()
            .replace('\\', "/");
        // Skip this allocator's own test file if scanning the live workspace.
        if rel.ends_with("tests/registry_allocations.rs") {
            continue;
        }
        if let Ok(text) = fs::read_to_string(&tf) {
            for fn_name in extract_rust_fn_names(&text) {
                for spec in &active_tags {
                    if ident_contains_tag(&fn_name, &spec.tag) {
                        push_tag_violation(
                            &mut violations,
                            &rel,
                            &format!("fn {fn_name}"),
                            spec,
                            "provisional tag appears in test function name",
                        );
                    }
                }
            }
        }
    }

    // 6. Audit derivation files (`docs/derivations/**/*.md`) — both file name and body.
    let mut deriv_files = Vec::new();
    collect_files_with_ext(&root.join("docs/derivations"), "md", &mut deriv_files);
    deriv_files.sort();
    for df in deriv_files {
        let rel = df
            .strip_prefix(root)
            .unwrap_or(&df)
            .to_string_lossy()
            .replace('\\', "/");
        let fname = df
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let body = fs::read_to_string(&df).unwrap_or_default();
        for spec in &active_tags {
            if contains_token(&fname, &spec.tag) {
                push_tag_violation(
                    &mut violations,
                    &rel,
                    "filename",
                    spec,
                    "provisional tag appears in derivation file name",
                );
            } else if contains_token(&body, &spec.tag) {
                push_tag_violation(
                    &mut violations,
                    &rel,
                    "body",
                    spec,
                    "provisional tag appears in derivation file body",
                );
            }
        }
    }

    violations.sort();
    violations.dedup();
    if violations.is_empty() {
        Ok(())
    } else {
        Err(violations)
    }
}

fn push_tag_violation(
    out: &mut Vec<TagViolation>,
    file: &str,
    field: &str,
    spec: &ProvisionalTagSpec,
    detail: &str,
) {
    out.push(TagViolation {
        file: file.to_owned(),
        field: field.to_owned(),
        tag: spec.tag.clone(),
        owner: spec.owner.clone(),
        reason: HarnessReason::ProvisionalTagPastDue,
        detail: detail.to_owned(),
    });
}

fn load_cxs_optional(root: &Path) -> Option<Counterexamples> {
    let path = root.join(COUNTEREXAMPLES_PATH);
    let bytes = fs::read(&path).ok()?;
    Counterexamples::parse_bytes(&bytes, COUNTEREXAMPLES_PATH).ok()
}

fn load_kas_optional(root: &Path) -> Option<KnownAnswers> {
    let path = root.join(KNOWN_ANSWERS_PATH);
    let bytes = fs::read(&path).ok()?;
    KnownAnswers::parse_bytes(&bytes, KNOWN_ANSWERS_PATH).ok()
}

fn load_controls_optional(root: &Path) -> Option<Controls> {
    let path = root.join(CONTROLS_PATH);
    let bytes = fs::read(&path).ok()?;
    Controls::parse_bytes(&bytes, CONTROLS_PATH).ok()
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// Whole-token match for `needle` inside `haystack` (boundaries are non-identifier chars).
#[must_use]
pub fn contains_token(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let left_ok = abs == 0 || !is_ident_char(hb[abs - 1]);
        let right_idx = abs + nb.len();
        let right_ok = right_idx == hb.len() || !is_ident_char(hb[right_idx]);
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
        while start < haystack.len() && !haystack.is_char_boundary(start) {
            start += 1;
        }
    }
    false
}

/// Match a hyphenated or underscored provisional `tag` inside a Rust snake_case identifier
/// (treating `_` as a word separator so `fn test_suite_chord_bound_case` matches
/// `suite-chord-bound`).
fn ident_contains_tag(ident: &str, tag: &str) -> bool {
    if tag.is_empty() {
        return false;
    }
    let norm_ident = ident.to_ascii_lowercase();
    let norm_tag = tag.replace('-', "_").to_ascii_lowercase();
    if norm_ident.len() < norm_tag.len() {
        return false;
    }
    let hb = norm_ident.as_bytes();
    let nb = norm_tag.as_bytes();
    let mut start = 0;
    while let Some(pos) = norm_ident[start..].find(&norm_tag) {
        let abs = start + pos;
        let left_ok = abs == 0 || !hb[abs - 1].is_ascii_alphanumeric();
        let right_idx = abs + nb.len();
        let right_ok = right_idx == hb.len() || !hb[right_idx].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

/// Returns `true` if `tag` appears in `text` outside any exempt `<bead>:<name>` plant id.
fn contains_non_exempt_plant_token(
    text: &str,
    tag: &str,
    exempt_plant_ids: &BTreeSet<String>,
) -> bool {
    if !contains_token(text, tag) {
        return false;
    }
    let mut scrubbed = text.to_owned();
    for pid in exempt_plant_ids {
        scrubbed = scrubbed.replace(pid, " ");
    }
    contains_token(&scrubbed, tag)
}

fn extract_rust_fn_names(src: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in src.lines() {
        let trimmed = line.trim();
        let rest = trimmed
            .strip_prefix("fn ")
            .or_else(|| trimmed.strip_prefix("pub fn "))
            .or_else(|| trimmed.strip_prefix("async fn "))
            .or_else(|| trimmed.strip_prefix("pub async fn "));
        if let Some(after) = rest {
            let ident: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !ident.is_empty() {
                names.push(ident);
            }
        }
    }
    names
}

fn collect_files_with_ext(dir: &Path, ext: &str, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_files_with_ext(&path, ext, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some(ext) {
            out.push(path);
        }
    }
}

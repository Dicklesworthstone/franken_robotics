#![deny(unsafe_code)]

//! Expected-value matrix and Moonshot queue registry loader (`registries/ev_matrix.toml`,
//! schema `frob.evmatrix/1`, `NAB-17`, `NAB-21`, Appendix C.1).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr printing (rule L-7);
//! pure `std` over `crate::registry::toml`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use crate::registry::toml::{self, Fields, Spanned, TomlError, Value};

/// Required top-level `schema` value of `registries/ev_matrix.toml`.
pub const EV_MATRIX_SCHEMA: &str = "frob.evmatrix/1";

/// Repository-relative path of the EV matrix registry.
pub const EV_MATRIX_REL: &str = "registries/ev_matrix.toml";

/// Doctrine rule D-6 hard cap on concurrently active Moonshot (`[M]`) items (`NAB-21`, `N10a-02`).
pub const MOONSHOT_CAP: usize = 4;

/// Plan-time cardinality of `[[moonshot_queue]]` (`MQ-01`..`MQ-21`, Appendix C.1.4).
pub const MOONSHOT_QUEUE_LEN: usize = 21;

/// Four standing notes qualifying the Moonshot queue table (`NAB-21` step 5, Appendix C.1.4).
pub const MOONSHOT_QUEUE_NOTES: [&str; 4] = [
    "Pilot sizes and costs in the table are TARGETs and estimates taken from the sections that own the items.",
    "Kernel reflection is tiered [F] and is not counted against the cap; if its kill gate (KILL-REFLECT) fires it moves to the parked table of the matrix.",
    "Payload slosh by an equivalent mechanical model, robot-advected films and articulated cord and rug proxies are [F] and are likewise outside the cap; resolved free-surface fluid, cloth and rods exist only inside item 2.",
    "For items 9, 10 and 11 the [M] part is funded only after the [F] part of the same section has passed its own gate (`frontier_part_first = true`).",
];

/// One of the three tables of Appendix C.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EvTable {
    Solid,
    FrontierMoonshot,
    Parked,
}

impl EvTable {
    pub const ALL: [Self; 3] = [Self::Solid, Self::FrontierMoonshot, Self::Parked];

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "solid" => Some(Self::Solid),
            "frontier-moonshot" => Some(Self::FrontierMoonshot),
            "parked" => Some(Self::Parked),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::FrontierMoonshot => "frontier-moonshot",
            Self::Parked => "parked",
        }
    }
}

impl fmt::Display for EvTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Machine-readable decision vocabulary of an EV matrix row (`NAB-17` step 1 & step 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EvDecision {
    Adopted,
    Admitted,
    Parked,
    Deferred,
    Rejected,
    KeptAsSummary,
    LeftToSibling,
}

impl EvDecision {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "adopted" => Some(Self::Adopted),
            "admitted" => Some(Self::Admitted),
            "parked" => Some(Self::Parked),
            "deferred" => Some(Self::Deferred),
            "rejected" => Some(Self::Rejected),
            "kept-as-summary" => Some(Self::KeptAsSummary),
            "left-to-sibling" => Some(Self::LeftToSibling),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Adopted => "adopted",
            Self::Admitted => "admitted",
            Self::Parked => "parked",
            Self::Deferred => "deferred",
            Self::Rejected => "rejected",
            Self::KeptAsSummary => "kept-as-summary",
            Self::LeftToSibling => "left-to-sibling",
        }
    }
}

impl fmt::Display for EvDecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Maturity tier named in a row's decision (`S`, `F`, `M`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EvTier {
    S,
    F,
    M,
}

impl EvTier {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "S" => Some(Self::S),
            "F" => Some(Self::F),
            "M" => Some(Self::M),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::S => "S",
            Self::F => "F",
            Self::M => "M",
        }
    }
}

impl fmt::Display for EvTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lifecycle state of a `[[moonshot_queue]]` item (`NAB-21`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum QueueState {
    Queued,
    Active,
    Passed,
    Killed,
    Falsified,
    Expired,
    Deferred,
}

impl QueueState {
    /// Complete closed seven-word state vocabulary (`NAB-21` step 1).
    pub const ALL: [Self; 7] = [
        Self::Queued,
        Self::Active,
        Self::Passed,
        Self::Killed,
        Self::Falsified,
        Self::Expired,
        Self::Deferred,
    ];

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "queued" => Some(Self::Queued),
            "active" => Some(Self::Active),
            "passed" => Some(Self::Passed),
            "killed" => Some(Self::Killed),
            "falsified" => Some(Self::Falsified),
            "expired" => Some(Self::Expired),
            "deferred" => Some(Self::Deferred),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Active => "active",
            Self::Passed => "passed",
            Self::Killed => "killed",
            Self::Falsified => "falsified",
            Self::Expired => "expired",
            Self::Deferred => "deferred",
        }
    }

    /// True iff an item in this state occupies one of the four D-6 Moonshot slots.
    #[must_use]
    pub const fn holds_slot(self) -> bool {
        matches!(self, Self::Active)
    }

    /// True iff transitioning an `active` item to this state frees its D-6 slot (`NAB-21` step 3).
    #[must_use]
    pub const fn frees_slot(self) -> bool {
        matches!(
            self,
            Self::Passed | Self::Killed | Self::Falsified | Self::Expired
        )
    }
}

impl fmt::Display for QueueState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Append-only milestone-exit re-score record (`[[family.history]]`, `NAB-17` step 1 & `NAB-22`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub exit: String,
    pub impact: u8,
    pub confidence: u8,
    pub effort: u8,
    pub score: String,
    pub decision: Option<EvDecision>,
    pub reason: String,
    pub evidence: Vec<String>,
    pub session: String,
    pub unchanged: bool,
    pub looked_at: Vec<String>,
    pub table_move: String,
}

impl HistoryEntry {
    /// Returns true iff this history entry satisfies `ev.history-without-evidence`:
    /// either `unchanged == true` with non-empty `looked_at`, or `unchanged == false`
    /// with non-empty `evidence` (every element non-blank).
    #[must_use]
    pub fn has_valid_evidence(&self) -> bool {
        if self.unchanged {
            !self.looked_at.is_empty() && self.looked_at.iter().all(|s| !s.trim().is_empty())
        } else {
            !self.evidence.is_empty() && self.evidence.iter().all(|s| !s.trim().is_empty())
        }
    }

    /// Parse `move = "<from> → <to>"` (or `"<from> -> <to>"`) when non-empty.
    pub fn parsed_move(&self) -> Result<Option<(EvTable, EvTable)>, String> {
        let trimmed = self.table_move.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let parts: Option<(&str, &str)> =
            trimmed.split_once('→').or_else(|| trimmed.split_once("->"));
        let Some((lhs, rhs)) = parts else {
            return Err(format!(
                "invalid history `move` value `{trimmed}` (expected `<from> → <to>`)"
            ));
        };
        let from = EvTable::parse(lhs.trim())
            .ok_or_else(|| format!("unknown source table `{}` in history `move`", lhs.trim()))?;
        let to = EvTable::parse(rhs.trim()).ok_or_else(|| {
            format!(
                "unknown destination table `{}` in history `move`",
                rhs.trim()
            )
        })?;
        Ok(Some((from, to)))
    }
}

/// One mechanism-family row (`[[family]]`) of `registries/ev_matrix.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyRow {
    pub id: String,
    pub table: EvTable,
    pub family: String,
    pub where_refs: Vec<String>,
    pub impact: u8,
    pub confidence: u8,
    pub effort: u8,
    pub score: String,
    pub decision: EvDecision,
    pub tiers: Vec<EvTier>,
    pub decision_text: String,
    pub kill_gates: Vec<String>,
    pub gates: Vec<String>,
    pub bets: Vec<String>,
    pub killed_idea: Vec<String>,
    pub reason: String,
    pub reopen_on: String,
    pub needed_by: String,
    pub carried: bool,
    pub rescored_from: String,
    pub queue: Vec<String>,
    pub history: Vec<HistoryEntry>,
}

impl FamilyRow {
    /// Exact integer tenths of `(impact * confidence) / effort` rounded half away from zero.
    ///
    /// Validated rows always have factors in `1..=5`.
    #[must_use]
    pub fn derived_score_tenths(&self) -> u16 {
        score_tenths_unchecked(self.impact, self.confidence, self.effort)
    }

    /// Derived score formatted to one decimal place (e.g. `"2.3"`, `"20.0"`).
    #[must_use]
    pub fn derived_score(&self) -> String {
        format_tenths(self.derived_score_tenths())
    }

    /// True when the row's derived score is strictly below `2.0`.
    #[must_use]
    pub fn is_below_two(&self) -> bool {
        self.derived_score_tenths() < 20
    }
}

/// One Moonshot queue record (`[[moonshot_queue]]`, `NAB-21`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoonshotQueueItem {
    pub id: String,
    pub order: u32,
    pub item: String,
    pub where_refs: Vec<String>,
    pub pilot: String,
    pub pilot_gate: String,
    pub kill_gate: String,
    pub fallback: String,
    pub milestone: String,
    pub milestone_note: String,
    pub register_milestone: String,
    pub waits_for: Vec<String>,
    pub frontier_part_first: bool,
    pub family: Vec<String>,
    pub state: QueueState,
    pub feature_flag: String,
    pub epic: String,
    pub pilot_id: String,
    pub falsifier: String,
    pub expiry_gate: String,
    pub activated_at: String,
    pub adr: String,
}

/// Loaded `registries/ev_matrix.toml` document (`frob.evmatrix/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvMatrix {
    pub schema: String,
    pub families: Vec<FamilyRow>,
    pub moonshot_queue: Vec<MoonshotQueueItem>,
}

impl EvMatrix {
    /// Iterate over families belonging to `table`, preserving file order.
    pub fn families_in_table(&self, table: EvTable) -> impl Iterator<Item = &FamilyRow> {
        self.families.iter().filter(move |row| row.table == table)
    }

    /// Look up a family row by exact identifier (e.g. `"EV-F26"`).
    #[must_use]
    pub fn family_by_id(&self, id: &str) -> Option<&FamilyRow> {
        self.families.iter().find(|row| row.id == id)
    }

    /// Look up a Moonshot queue record by exact identifier (e.g. `"MQ-12"`).
    #[must_use]
    pub fn queue_by_id(&self, id: &str) -> Option<&MoonshotQueueItem> {
        self.moonshot_queue.iter().find(|item| item.id == id)
    }
}

/// Typed error code emitted by the EV matrix loader (`NAB-17`, `NAB-21`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvMatrixErrorCode {
    Io,
    Schema,
    DuplicateId,
    Unsorted,
    HistoryWithoutEvidence,
    QueueUnrecordedChange,
    QueueMissingFallback,
}

impl EvMatrixErrorCode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Io => "ev.io",
            Self::Schema => "ev.schema",
            Self::DuplicateId => "ev.duplicate-id",
            Self::Unsorted => "ev.unsorted",
            Self::HistoryWithoutEvidence => "ev.history-without-evidence",
            Self::QueueUnrecordedChange => "ev.queue-unrecorded-change",
            Self::QueueMissingFallback => "ev.queue-missing-fallback",
        }
    }
}

impl fmt::Display for EvMatrixErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Structured error returned by the EV matrix loader and score calculator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvMatrixError {
    pub code: EvMatrixErrorCode,
    pub path: String,
    pub subject: Option<String>,
    pub message: String,
}

impl EvMatrixError {
    fn new(
        code: EvMatrixErrorCode,
        path: &str,
        subject: Option<&str>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            path: path.to_owned(),
            subject: subject.map(str::to_owned),
            message: message.into(),
        }
    }

    fn from_toml(path: &str, subject: Option<&str>, err: &TomlError) -> Self {
        Self::new(
            EvMatrixErrorCode::Schema,
            path,
            subject,
            err.with_path(path),
        )
    }
}

impl fmt::Display for EvMatrixError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.subject {
            Some(s) => write!(f, "[{}] {} ({s}): {}", self.code, self.path, self.message),
            None => write!(f, "[{}] {}: {}", self.code, self.path, self.message),
        }
    }
}

impl std::error::Error for EvMatrixError {}

/// Compute exact integer tenths `t = (20 * i * c + e) / (2 * e)` (half away from zero).
#[must_use]
fn score_tenths_unchecked(impact: u8, confidence: u8, effort: u8) -> u16 {
    let i = u32::from(impact);
    let c = u32::from(confidence);
    let e = u32::from(effort);
    if e == 0 {
        return 0;
    }
    let t = (20 * i * c + e) / (2 * e);
    u16::try_from(t).unwrap_or(u16::MAX)
}

/// Format tenths as `<whole>.<frac>` with one digit after the decimal point.
#[must_use]
pub fn format_tenths(tenths: u16) -> String {
    format!("{}.{}", tenths / 10, tenths % 10)
}

/// Exact integer tenths of `(impact * confidence) / effort`, rounded half away from zero.
///
/// Refuses any factor outside `1..=5`.
pub fn score_tenths(impact: u8, confidence: u8, effort: u8) -> Result<u16, EvMatrixError> {
    if !(1..=5).contains(&impact) {
        return Err(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            "<score>",
            None,
            format!("impact must be in 1..=5, got {impact}"),
        ));
    }
    if !(1..=5).contains(&confidence) {
        return Err(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            "<score>",
            None,
            format!("confidence must be in 1..=5, got {confidence}"),
        ));
    }
    if !(1..=5).contains(&effort) {
        return Err(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            "<score>",
            None,
            format!("effort must be in 1..=5, got {effort}"),
        ));
    }
    Ok(score_tenths_unchecked(impact, confidence, effort))
}

/// Exact EV score `score(i, c, e)` rounded half away from zero to one decimal place (`NAB-17` step 2).
///
/// Computed strictly in integer arithmetic: `t = (20 * i * c + e) / (2 * e)`,
/// printed as `{t / 10}.{t % 10}`.
pub fn score(impact: u8, confidence: u8, effort: u8) -> Result<String, EvMatrixError> {
    score_tenths(impact, confidence, effort).map(format_tenths)
}

/// Parse and strictly validate `registries/ev_matrix.toml` from disk, enforcing
/// schema rules AND the two loader refusals (`ev.history-without-evidence`, `ev.unsorted`).
pub fn load(path: &Path) -> Result<EvMatrix, EvMatrixError> {
    let display = path.display().to_string();
    let src = fs::read_to_string(path).map_err(|e| {
        EvMatrixError::new(
            EvMatrixErrorCode::Io,
            &display,
            None,
            format!("failed to read EV matrix registry: {e}"),
        )
    })?;
    parse_str(&src, &display)
}

/// Parse `registries/ev_matrix.toml` from UTF-8 text and enforce the loader's
/// refusals (`ev.history-without-evidence` and `ev.unsorted`).
pub fn parse_str(src: &str, path: &str) -> Result<EvMatrix, EvMatrixError> {
    let matrix = parse_raw_str(src, path)?;
    for row in &matrix.families {
        for (idx, h) in row.history.iter().enumerate() {
            if !h.has_valid_evidence() {
                return Err(EvMatrixError::new(
                    EvMatrixErrorCode::HistoryWithoutEvidence,
                    path,
                    Some(&row.id),
                    format!(
                        "history entry #{idx} (exit `{}`) must carry non-empty `evidence`, or `unchanged = true` with non-empty `looked_at`",
                        h.exit
                    ),
                ));
            }
        }
    }
    for table in EvTable::ALL {
        let mut prev: Option<(&str, u16)> = None;
        for row in matrix.families_in_table(table) {
            let cur = row.derived_score_tenths();
            if let Some((prev_id, prev_t)) = prev
                && cur > prev_t
            {
                return Err(EvMatrixError::new(
                    EvMatrixErrorCode::Unsorted,
                    path,
                    Some(&row.id),
                    format!(
                        "table `{table}` is unsorted: `{}` (score {}) precedes `{}` (score {})",
                        prev_id,
                        format_tenths(prev_t),
                        row.id,
                        format_tenths(cur),
                    ),
                ));
            }
            prev = Some((&row.id, cur));
        }
    }

    // Moonshot queue invariants (`NAB-21` AC1, AC3, AC5).
    let mut seen_orders: BTreeSet<u32> = BTreeSet::new();
    let queue_ids: BTreeSet<&str> = matrix
        .moonshot_queue
        .iter()
        .map(|q| q.id.as_str())
        .collect();
    for q in &matrix.moonshot_queue {
        if !seen_orders.insert(q.order) {
            return Err(EvMatrixError::new(
                EvMatrixErrorCode::Schema,
                path,
                Some(&q.id),
                format!("duplicate moonshot_queue `order` value {}", q.order),
            ));
        }
        if q.kill_gate.is_empty() && q.fallback.trim().is_empty() {
            return Err(EvMatrixError::new(
                EvMatrixErrorCode::QueueMissingFallback,
                path,
                Some(&q.id),
                "moonshot_queue item carries neither `kill_gate` nor a non-empty `fallback`",
            ));
        }
        for dep in &q.waits_for {
            if dep == &q.id {
                return Err(EvMatrixError::new(
                    EvMatrixErrorCode::Schema,
                    path,
                    Some(&q.id),
                    format!("moonshot_queue item `{}` cannot wait for itself", q.id),
                ));
            }
            if matrix.moonshot_queue.len() >= MOONSHOT_QUEUE_LEN
                && !queue_ids.contains(dep.as_str())
            {
                return Err(EvMatrixError::new(
                    EvMatrixErrorCode::Schema,
                    path,
                    Some(&q.id),
                    format!("`waits_for` references unknown queue item `{dep}`"),
                ));
            }
        }
        if let Some((pt_order, pt_state)) = plan_time_order_and_state(&q.id)
            && (q.order != pt_order || q.state != pt_state)
            && q.adr.trim().is_empty()
        {
            return Err(EvMatrixError::new(
                EvMatrixErrorCode::QueueUnrecordedChange,
                path,
                Some(&q.id),
                format!(
                    "moonshot_queue item `{}` differs from plan-time (order={pt_order}, state={pt_state}) with (order={}, state={}) and empty `adr`",
                    q.id, q.order, q.state
                ),
            ));
        }
    }
    if matrix.moonshot_queue.len() == MOONSHOT_QUEUE_LEN {
        for expected in 1..=(MOONSHOT_QUEUE_LEN as u32) {
            if !seen_orders.contains(&expected) {
                return Err(EvMatrixError::new(
                    EvMatrixErrorCode::Schema,
                    path,
                    None,
                    format!(
                        "moonshot_queue `order` values must cover 1..={MOONSHOT_QUEUE_LEN} without gaps (missing {expected})"
                    ),
                ));
            }
        }
    }

    Ok(matrix)
}

/// Parse `registries/ev_matrix.toml` from UTF-8 text, validating schema structure,
/// types, field names, ID formats, factor ranges, and duplicate IDs, while deferring
/// lint-level checks (`ev.unsorted`, `ev.history-without-evidence`, `ev.score-mismatch`,
/// table rules, cross-register rules) to the conformance lint suite.
pub fn parse_raw_str(src: &str, path: &str) -> Result<EvMatrix, EvMatrixError> {
    let root = toml::parse(src.as_bytes()).map_err(|e| EvMatrixError::from_toml(path, None, &e))?;
    let mut f = Fields::new(root, "ev_matrix");

    let schema = f
        .require_str("schema")
        .map_err(|e| EvMatrixError::from_toml(path, None, &e))?;
    if schema != EV_MATRIX_SCHEMA {
        return Err(f.fail(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            None,
            format!("expected schema `{EV_MATRIX_SCHEMA}`, got `{schema}`"),
        )));
    }

    let raw_families = f
        .opt_array("family")
        .map_err(|e| EvMatrixError::from_toml(path, None, &e))?
        .unwrap_or_default();
    let raw_queue = f
        .opt_array("moonshot_queue")
        .map_err(|e| EvMatrixError::from_toml(path, None, &e))?
        .unwrap_or_default();
    f.finish()
        .map_err(|e| EvMatrixError::from_toml(path, None, &e))?;

    let mut families = Vec::with_capacity(raw_families.len());
    let mut seen_family_ids: BTreeSet<String> = BTreeSet::new();
    for (idx, item) in raw_families.into_iter().enumerate() {
        let label = format!("family[{idx}]");
        let tbl = match item.value {
            Value::Table(t) => t,
            other => {
                return Err(EvMatrixError::new(
                    EvMatrixErrorCode::Schema,
                    path,
                    Some(&label),
                    format!("expected table for [[family]], got {}", other.type_name()),
                ));
            }
        };
        let row = parse_family_row(tbl, path, &label)?;
        if !seen_family_ids.insert(row.id.clone()) {
            return Err(EvMatrixError::new(
                EvMatrixErrorCode::DuplicateId,
                path,
                Some(&row.id),
                format!("duplicate family id `{}`", row.id),
            ));
        }
        families.push(row);
    }

    let mut moonshot_queue = Vec::with_capacity(raw_queue.len());
    let mut seen_queue_ids: BTreeSet<String> = BTreeSet::new();
    for (idx, item) in raw_queue.into_iter().enumerate() {
        let label = format!("moonshot_queue[{idx}]");
        let tbl = match item.value {
            Value::Table(t) => t,
            other => {
                return Err(EvMatrixError::new(
                    EvMatrixErrorCode::Schema,
                    path,
                    Some(&label),
                    format!(
                        "expected table for [[moonshot_queue]], got {}",
                        other.type_name()
                    ),
                ));
            }
        };
        let q = parse_queue_item(tbl, path, &label)?;
        if !seen_queue_ids.insert(q.id.clone()) {
            return Err(EvMatrixError::new(
                EvMatrixErrorCode::DuplicateId,
                path,
                Some(&q.id),
                format!("duplicate moonshot_queue id `{}`", q.id),
            ));
        }
        moonshot_queue.push(q);
    }

    Ok(EvMatrix {
        schema,
        families,
        moonshot_queue,
    })
}

fn parse_family_row(
    tbl: toml::Table,
    path: &str,
    fallback_label: &str,
) -> Result<FamilyRow, EvMatrixError> {
    // Extract every field and finish `Fields` before domain validation or child
    // table parsing so no early `Err` can drop an active `Fields` guard and panic
    // in debug builds.
    let mut f = Fields::new(tbl, fallback_label);
    let id = f
        .require_str("id")
        .map_err(|e| EvMatrixError::from_toml(path, Some(fallback_label), &e))?;
    let subj = Some(id.as_str());
    let table_str = f
        .require_str("table")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let family = f
        .require_str("family")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let where_raw = f
        .require_array("where")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let impact_raw = f
        .require_int("impact")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let confidence_raw = f
        .require_int("confidence")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let effort_raw = f
        .require_int("effort")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let score_str = f
        .require_str("score")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let decision_str = f
        .require_str("decision")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let tiers_raw = f
        .require_array("tiers")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let decision_text = f
        .require_str("decision_text")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let kill_gates_raw = f
        .opt_array("kill_gates")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let gates_raw = f
        .opt_array("gates")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let bets_raw = f
        .opt_array("bets")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let killed_idea_raw = f
        .opt_array("killed_idea")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let reason = f
        .opt_str("reason")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let reopen_on = f
        .opt_str("reopen_on")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let needed_by = f
        .opt_str("needed_by")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let carried = f
        .opt_bool("carried")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or(false);
    let rescored_from = f
        .opt_str("rescored_from")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let queue_raw = f
        .opt_array("queue")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let raw_history = f
        .opt_array("history")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    f.finish()
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;

    if !is_valid_family_id(&id) {
        return Err(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            format!("invalid family id `{id}` (expected `EV-Snn`, `EV-Fnn`, or `EV-Pnn`)"),
        ));
    }

    let table = EvTable::parse(&table_str).ok_or_else(|| {
        EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            format!(
                "unknown table `{table_str}` (expected `solid`, `frontier-moonshot`, or `parked`)"
            ),
        )
    })?;

    if family.trim().is_empty() {
        return Err(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            "`family` must be non-empty",
        ));
    }

    let where_refs = parse_str_list(where_raw, path, &id, "where", true)?;
    let impact = parse_factor(impact_raw, path, &id, "impact", 1)?;
    let confidence = parse_factor(confidence_raw, path, &id, "confidence", 1)?;
    let effort = parse_factor(effort_raw, path, &id, "effort", 1)?;

    if !is_valid_score_str(&score_str) {
        return Err(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            format!(
                "invalid `score` format `{score_str}` (expected digits, `.`, one decimal digit)"
            ),
        ));
    }

    let decision = EvDecision::parse(&decision_str).ok_or_else(|| {
        EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            format!("unknown `decision` value `{decision_str}`"),
        )
    })?;

    let tier_strs = parse_str_list(tiers_raw, path, &id, "tiers", true)?;
    let mut tiers = Vec::with_capacity(tier_strs.len());
    let mut seen_tiers = BTreeSet::new();
    for ts in tier_strs {
        let t = EvTier::parse(&ts).ok_or_else(|| {
            EvMatrixError::new(
                EvMatrixErrorCode::Schema,
                path,
                subj,
                format!("unknown tier `{ts}` (expected `S`, `F`, or `M`)"),
            )
        })?;
        if !seen_tiers.insert(t) {
            return Err(EvMatrixError::new(
                EvMatrixErrorCode::Schema,
                path,
                subj,
                format!("duplicate tier `{ts}` in `tiers`"),
            ));
        }
        tiers.push(t);
    }

    if decision_text.trim().is_empty() {
        return Err(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            "`decision_text` must be non-empty",
        ));
    }

    let kill_gates = match kill_gates_raw {
        Some(arr) => parse_str_list(arr, path, &id, "kill_gates", true)?,
        None => Vec::new(),
    };
    for kg in &kill_gates {
        if !is_valid_kill_gate_id(kg) {
            return Err(EvMatrixError::new(
                EvMatrixErrorCode::Schema,
                path,
                subj,
                format!("invalid kill gate id `{kg}` (expected `KILL-...`)"),
            ));
        }
    }
    let gates = match gates_raw {
        Some(arr) => parse_str_list(arr, path, &id, "gates", true)?,
        None => Vec::new(),
    };
    let bets = match bets_raw {
        Some(arr) => parse_str_list(arr, path, &id, "bets", true)?,
        None => Vec::new(),
    };
    let killed_idea = match killed_idea_raw {
        Some(arr) => parse_str_list(arr, path, &id, "killed_idea", true)?,
        None => Vec::new(),
    };
    for ki in &killed_idea {
        if !is_valid_killed_idea_id(ki) {
            return Err(EvMatrixError::new(
                EvMatrixErrorCode::Schema,
                path,
                subj,
                format!("invalid killed_idea id `{ki}` (expected `KI-nn`)"),
            ));
        }
    }

    if !rescored_from.is_empty() && !is_valid_score_str(&rescored_from) {
        return Err(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            format!("invalid `rescored_from` score `{rescored_from}`"),
        ));
    }

    let queue = match queue_raw {
        Some(arr) => parse_str_list(arr, path, &id, "queue", true)?,
        None => Vec::new(),
    };
    for mq in &queue {
        if !is_valid_queue_id(mq) {
            return Err(EvMatrixError::new(
                EvMatrixErrorCode::Schema,
                path,
                subj,
                format!("invalid queue id `{mq}` (expected `MQ-nn`)"),
            ));
        }
    }

    let mut history = Vec::with_capacity(raw_history.len());
    for (hidx, item) in raw_history.into_iter().enumerate() {
        let hlabel = format!("{id}.history[{hidx}]");
        let htbl = match item.value {
            Value::Table(t) => t,
            other => {
                return Err(EvMatrixError::new(
                    EvMatrixErrorCode::Schema,
                    path,
                    Some(&hlabel),
                    format!(
                        "expected table for [[family.history]], got {}",
                        other.type_name()
                    ),
                ));
            }
        };
        history.push(parse_history_entry(htbl, path, &hlabel)?);
    }

    Ok(FamilyRow {
        id,
        table,
        family,
        where_refs,
        impact,
        confidence,
        effort,
        score: score_str,
        decision,
        tiers,
        decision_text,
        kill_gates,
        gates,
        bets,
        killed_idea,
        reason,
        reopen_on,
        needed_by,
        carried,
        rescored_from,
        queue,
        history,
    })
}

fn parse_history_entry(
    tbl: toml::Table,
    path: &str,
    label: &str,
) -> Result<HistoryEntry, EvMatrixError> {
    let mut f = Fields::new(tbl, label);
    let subj = Some(label);

    let exit = f
        .require_str("exit")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let impact_raw = f
        .opt_int("impact")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or(0);
    let confidence_raw = f
        .opt_int("confidence")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or(0);
    let effort_raw = f
        .opt_int("effort")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or(0);
    let score_str = f
        .opt_str("score")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let decision_raw = f
        .opt_str("decision")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let reason = f
        .opt_str("reason")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let evidence_raw = f
        .opt_array("evidence")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let session = f
        .opt_str("session")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let unchanged = f
        .opt_bool("unchanged")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or(false);
    let looked_at_raw = f
        .opt_array("looked_at")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let table_move = f
        .opt_str("move")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();

    f.finish()
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;

    if !is_valid_exit_id(&exit) {
        return Err(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            format!("invalid history `exit` milestone `{exit}` (expected `M0`..`M8`)"),
        ));
    }

    let impact = parse_factor(impact_raw, path, label, "impact", 0)?;
    let confidence = parse_factor(confidence_raw, path, label, "confidence", 0)?;
    let effort = parse_factor(effort_raw, path, label, "effort", 0)?;

    if !score_str.is_empty() && !is_valid_score_str(&score_str) {
        return Err(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            format!("invalid history `score` `{score_str}`"),
        ));
    }

    let decision = if decision_raw.is_empty() {
        None
    } else {
        Some(EvDecision::parse(&decision_raw).ok_or_else(|| {
            EvMatrixError::new(
                EvMatrixErrorCode::Schema,
                path,
                subj,
                format!("unknown history `decision` `{decision_raw}`"),
            )
        })?)
    };

    let evidence = match evidence_raw {
        Some(arr) => parse_str_list(arr, path, label, "evidence", true)?,
        None => Vec::new(),
    };
    let looked_at = match looked_at_raw {
        Some(arr) => parse_str_list(arr, path, label, "looked_at", true)?,
        None => Vec::new(),
    };

    let entry = HistoryEntry {
        exit,
        impact,
        confidence,
        effort,
        score: score_str,
        decision,
        reason,
        evidence,
        session,
        unchanged,
        looked_at,
        table_move,
    };
    if let Err(msg) = entry.parsed_move() {
        return Err(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            msg,
        ));
    }
    Ok(entry)
}

fn parse_queue_item(
    tbl: toml::Table,
    path: &str,
    fallback_label: &str,
) -> Result<MoonshotQueueItem, EvMatrixError> {
    let mut f = Fields::new(tbl, fallback_label);
    let id = f
        .require_str("id")
        .map_err(|e| EvMatrixError::from_toml(path, Some(fallback_label), &e))?;
    if !is_valid_queue_id(&id) {
        return Err(f.fail(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            Some(&id),
            format!("invalid moonshot_queue id `{id}` (expected `MQ-nn`)"),
        )));
    }
    let subj = Some(id.as_str());

    let order_raw = f
        .require_int("order")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let order = u32::try_from(order_raw)
        .ok()
        .filter(|&n| n >= 1)
        .ok_or_else(|| {
            f.fail(EvMatrixError::new(
                EvMatrixErrorCode::Schema,
                path,
                subj,
                format!("`order` must be a positive integer, got {order_raw}"),
            ))
        })?;

    let item = f
        .require_str("item")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    if item.trim().is_empty() {
        return Err(f.fail(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            "`item` must be non-empty",
        )));
    }

    let where_raw = f
        .require_array("where")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let where_refs = parse_str_list(where_raw, path, &id, "where", true).map_err(|e| f.fail(e))?;

    let pilot = f
        .require_str("pilot")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let pilot_gate = f
        .opt_str("pilot_gate")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let kill_gate = f
        .opt_str("kill_gate")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    if !kill_gate.is_empty() && !is_valid_kill_gate_id(&kill_gate) {
        return Err(f.fail(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            format!("invalid `kill_gate` id `{kill_gate}`"),
        )));
    }
    let fallback = f
        .require_str("fallback")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let milestone = f
        .require_str("milestone")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    if !milestone.is_empty() && !is_valid_exit_id(&milestone) {
        return Err(f.fail(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            format!(
                "invalid moonshot_queue `milestone` `{milestone}` (expected `M0`..`M8` or `\"\"`)"
            ),
        )));
    }
    let milestone_note = f
        .opt_str("milestone_note")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let register_milestone = f
        .opt_str("register_milestone")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    if !register_milestone.is_empty() && !is_valid_exit_id(&register_milestone) {
        return Err(f.fail(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            format!(
                "invalid moonshot_queue `register_milestone` `{register_milestone}` (expected `M0`..`M8` or `\"\"`)"
            ),
        )));
    }

    let waits_for = parse_opt_str_list(&mut f, "waits_for", path, &id).map_err(|e| f.fail(e))?;
    for dep in &waits_for {
        if !is_valid_queue_id(dep) {
            return Err(f.fail(EvMatrixError::new(
                EvMatrixErrorCode::Schema,
                path,
                subj,
                format!("invalid `waits_for` queue id `{dep}`"),
            )));
        }
    }

    let frontier_part_first = f
        .opt_bool("frontier_part_first")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or(false);

    let family = parse_opt_str_list(&mut f, "family", path, &id).map_err(|e| f.fail(e))?;
    for fam in &family {
        if !is_valid_family_id(fam) {
            return Err(f.fail(EvMatrixError::new(
                EvMatrixErrorCode::Schema,
                path,
                subj,
                format!("invalid `family` id `{fam}` in moonshot_queue"),
            )));
        }
    }

    let state_str = f
        .require_str("state")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;
    let state = QueueState::parse(&state_str).ok_or_else(|| {
        f.fail(EvMatrixError::new(
            EvMatrixErrorCode::Schema,
            path,
            subj,
            format!("unknown moonshot_queue `state` `{state_str}`"),
        ))
    })?;

    let feature_flag = f
        .opt_str("feature_flag")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let epic = f
        .opt_str("epic")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let pilot_id = f
        .opt_str("pilot_id")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let falsifier = f
        .opt_str("falsifier")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let expiry_gate = f
        .opt_str("expiry_gate")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let activated_at = f
        .opt_str("activated_at")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();
    let adr = f
        .opt_str("adr")
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?
        .unwrap_or_default();

    f.finish()
        .map_err(|e| EvMatrixError::from_toml(path, subj, &e))?;

    Ok(MoonshotQueueItem {
        id,
        order,
        item,
        where_refs,
        pilot,
        pilot_gate,
        kill_gate,
        fallback,
        milestone,
        milestone_note,
        register_milestone,
        waits_for,
        frontier_part_first,
        family,
        state,
        feature_flag,
        epic,
        pilot_id,
        falsifier,
        expiry_gate,
        activated_at,
        adr,
    })
}

fn parse_factor(
    raw: i64,
    path: &str,
    subject: &str,
    field: &str,
    min: u8,
) -> Result<u8, EvMatrixError> {
    let val = u8::try_from(raw)
        .ok()
        .filter(|&v| v >= min && v <= 5)
        .ok_or_else(|| {
            EvMatrixError::new(
                EvMatrixErrorCode::Schema,
                path,
                Some(subject),
                format!("`{field}` must be in {min}..=5, got {raw}"),
            )
        })?;
    Ok(val)
}

fn parse_opt_str_list(
    f: &mut Fields,
    key: &str,
    path: &str,
    subject: &str,
) -> Result<Vec<String>, EvMatrixError> {
    match f
        .opt_array(key)
        .map_err(|e| EvMatrixError::from_toml(path, Some(subject), &e))?
    {
        Some(arr) => parse_str_list(arr, path, subject, key, true),
        None => Ok(Vec::new()),
    }
}

fn parse_str_list(
    items: Vec<Spanned<Value>>,
    path: &str,
    subject: &str,
    field: &str,
    non_empty_elems: bool,
) -> Result<Vec<String>, EvMatrixError> {
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.into_iter().enumerate() {
        let s = match item.value {
            Value::Str(s) => s,
            other => {
                return Err(EvMatrixError::new(
                    EvMatrixErrorCode::Schema,
                    path,
                    Some(subject),
                    format!(
                        "`{field}[{idx}]` must be a string, got {}",
                        other.type_name()
                    ),
                ));
            }
        };
        if non_empty_elems && s.trim().is_empty() {
            return Err(EvMatrixError::new(
                EvMatrixErrorCode::Schema,
                path,
                Some(subject),
                format!("`{field}[{idx}]` must be non-empty"),
            ));
        }
        out.push(s);
    }
    Ok(out)
}

/// Validate `EV-Snn`, `EV-Fnn`, or `EV-Pnn` identifier format.
#[must_use]
pub fn is_valid_family_id(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 6
        && b[0] == b'E'
        && b[1] == b'V'
        && b[2] == b'-'
        && matches!(b[3], b'S' | b'F' | b'P')
        && b[4].is_ascii_digit()
        && b[5].is_ascii_digit()
}

/// Validate `MQ-nn` Moonshot queue identifier format.
#[must_use]
pub fn is_valid_queue_id(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 5
        && b[0] == b'M'
        && b[1] == b'Q'
        && b[2] == b'-'
        && b[3].is_ascii_digit()
        && b[4].is_ascii_digit()
}

/// Validate `KILL-[A-Z0-9-]+` identifier format.
#[must_use]
pub fn is_valid_kill_gate_id(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("KILL-") else {
        return false;
    };
    !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
}

/// Validate `KI-nn` killed-idea identifier format.
#[must_use]
pub fn is_valid_killed_idea_id(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 5
        && b[0] == b'K'
        && b[1] == b'I'
        && b[2] == b'-'
        && b[3].is_ascii_digit()
        && b[4].is_ascii_digit()
}

/// Parse a milestone identifier (`M0`..`M8`) into its ordinal index `0..=8`.
#[must_use]
pub fn milestone_index(milestone: &str) -> Option<u8> {
    let b = milestone.as_bytes();
    if b.len() == 2 && b[0] == b'M' && (b'0'..=b'8').contains(&b[1]) {
        Some(b[1] - b'0')
    } else {
        None
    }
}

/// Plan-time `(order, state)` baseline for `MQ-01`..`MQ-21` (`NAB-21` step 1 & step 2).
///
/// `MQ-01`..`MQ-20` start at `order = 1..=20`, `state = queued`; `MQ-21` starts at
/// `order = 21`, `state = deferred`. Any change away from these values with an empty
/// `adr` is rejected (`ev.queue-unrecorded-change`).
#[must_use]
pub fn plan_time_order_and_state(id: &str) -> Option<(u32, QueueState)> {
    let b = id.as_bytes();
    if b.len() != 5
        || b[0] != b'M'
        || b[1] != b'Q'
        || b[2] != b'-'
        || !b[3].is_ascii_digit()
        || !b[4].is_ascii_digit()
    {
        return None;
    }
    let n = u32::from((b[3] - b'0') * 10 + (b[4] - b'0'));
    match n {
        1..=20 => Some((n, QueueState::Queued)),
        21 => Some((21, QueueState::Deferred)),
        _ => None,
    }
}

/// Count Moonshot queue items currently holding one of the four D-6 active slots.
///
/// Only `state == QueueState::Active` occupies a slot; `passed`, `killed`,
/// `falsified`, and `expired` release their slot (`NAB-21` step 3).
#[must_use]
pub fn active_moonshot_count(queue: &[MoonshotQueueItem]) -> usize {
    queue.iter().filter(|q| q.state.holds_slot()).count()
}

/// Pure D0 next-entry selector for the Moonshot queue (`NAB-21` step 4) under the
/// default D-6 cap (`4`) and with no Frontier gates recorded as passed.
///
/// Among items with `state == QueueState::Queued`, keeps those whose `milestone`
/// is reached by `now_milestone`, whose `waits_for` dependencies all have state
/// `QueueState::Passed`, and (where `frontier_part_first` is true) whose Frontier
/// gate has passed; sorts by `(order, id)`; returns the first `4 - active_count`
/// identifiers (or an empty vector whenever `active_count >= 4`).
#[must_use]
pub fn next_entries(
    queue: &[MoonshotQueueItem],
    now_milestone: &str,
    active_count: usize,
) -> Vec<String> {
    let empty_gates = BTreeSet::new();
    next_entries_with_gates(
        queue,
        now_milestone,
        active_count,
        &empty_gates,
        MOONSHOT_CAP,
    )
}

/// Pure D0 next-entry selector (`NAB-21` step 4) accepting the set of Frontier
/// gates with recorded passes (for `frontier_part_first` items `MQ-09`, `MQ-10`,
/// `MQ-11`) and an owner-configured cap (clamped to [`MOONSHOT_CAP`], since
/// doctrine rule D-6 permits lowering the cap via ADR but never raising it above 4).
#[must_use]
pub fn next_entries_with_gates(
    queue: &[MoonshotQueueItem],
    now_milestone: &str,
    active_count: usize,
    passed_frontier_gates: &BTreeSet<String>,
    cap: usize,
) -> Vec<String> {
    let effective_cap = cap.min(MOONSHOT_CAP);
    if active_count >= effective_cap {
        return Vec::new();
    }
    let Some(now_idx) = milestone_index(now_milestone) else {
        return Vec::new();
    };
    let slots = effective_cap - active_count;

    let state_by_id: BTreeMap<&str, QueueState> =
        queue.iter().map(|q| (q.id.as_str(), q.state)).collect();

    let mut eligible: Vec<&MoonshotQueueItem> = queue
        .iter()
        .filter(|q| {
            if q.state != QueueState::Queued {
                return false;
            }
            let Some(item_ms) = milestone_index(&q.milestone) else {
                return false;
            };
            if item_ms > now_idx {
                return false;
            }
            if !q
                .waits_for
                .iter()
                .all(|dep| state_by_id.get(dep.as_str()) == Some(&QueueState::Passed))
            {
                return false;
            }
            if q.frontier_part_first
                && (q.pilot_gate.is_empty()
                    || !passed_frontier_gates.contains(q.pilot_gate.as_str()))
            {
                return false;
            }
            true
        })
        .collect();

    eligible.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
    eligible
        .into_iter()
        .take(slots)
        .map(|q| q.id.clone())
        .collect()
}

/// Validate milestone exit identifier `M0`..`M8`.
#[must_use]
pub fn is_valid_exit_id(s: &str) -> bool {
    milestone_index(s).is_some()
}

/// Validate printed score format (`^[0-9]+\.[0-9]$`).
#[must_use]
pub fn is_valid_score_str(s: &str) -> bool {
    let Some((whole, frac)) = s.split_once('.') else {
        return false;
    };
    !whole.is_empty()
        && whole.bytes().all(|b| b.is_ascii_digit())
        && frac.len() == 1
        && frac.bytes().all(|b| b.is_ascii_digit())
}

/// Extract construction numbers (`1..=40`) referenced as `C-01`..`C-40` inside a row's `where` entries.
///
/// Handles both bare `"C-14"` entries and qualified entries like `"C-34, lane 1"`.
#[must_use]
pub fn extract_constructions(where_refs: &[String]) -> BTreeSet<u8> {
    let mut found = BTreeSet::new();
    for entry in where_refs {
        let bytes = entry.as_bytes();
        let mut i = 0;
        while i + 4 <= bytes.len() {
            if bytes[i] == b'C'
                && bytes[i + 1] == b'-'
                && bytes[i + 2].is_ascii_digit()
                && bytes[i + 3].is_ascii_digit()
            {
                let before_ok = i == 0
                    || !(bytes[i - 1].is_ascii_alphanumeric()
                        || bytes[i - 1] == b'-'
                        || bytes[i - 1] == b'_');
                let after_ok = i + 4 == bytes.len()
                    || !(bytes[i + 4].is_ascii_alphanumeric()
                        || bytes[i + 4] == b'-'
                        || bytes[i + 4] == b'_');
                if before_ok && after_ok {
                    let num = (bytes[i + 2] - b'0') * 10 + (bytes[i + 3] - b'0');
                    if (1..=40).contains(&num) {
                        found.insert(num);
                    }
                    i += 4;
                    continue;
                }
            }
            i += 1;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn family_and_history_validation_errors_return_err_without_fields_drop_panic() {
        // Invalid family id with remaining unconsumed keys in the table must return `Err`,
        // not panic inside `Fields::drop`.
        let bad_id = concat!(
            "schema = \"frob.ev-matrix/1\"\n",
            "[[family]]\n",
            "id = \"BAD-ID\"\n",
            "table = \"solid\"\n",
            "family = \"test\"\n",
            "where = [\"C-01\"]\n",
            "impact = 4\n",
            "confidence = 4\n",
            "effort = 2\n",
            "score = \"8.0\"\n",
            "decision = \"build\"\n",
            "tiers = [\"S\"]\n",
            "decision_text = \"ok\"\n",
        );
        let err =
            parse_raw_str(bad_id, "test.toml").expect_err("invalid family id must return Err");
        assert_eq!(err.code, EvMatrixErrorCode::Schema);

        // Invalid nested `[[family.history]]` entry (bad exit milestone + bad score) must also
        // return `Err` cleanly while the parent `[[family]]` table is already finished.
        let bad_history = concat!(
            "schema = \"frob.ev-matrix/1\"\n",
            "[[family]]\n",
            "id = \"EV-S01\"\n",
            "table = \"solid\"\n",
            "family = \"test\"\n",
            "where = [\"C-01\"]\n",
            "impact = 4\n",
            "confidence = 4\n",
            "effort = 2\n",
            "score = \"8.0\"\n",
            "decision = \"build\"\n",
            "tiers = [\"S\"]\n",
            "decision_text = \"ok\"\n",
            "[[family.history]]\n",
            "exit = \"M99\"\n",
            "score = \"bad\"\n",
            "reason = \"stale\"\n",
        );
        let herr = parse_raw_str(bad_history, "test.toml")
            .expect_err("invalid history entry must return Err without panic");
        assert_eq!(herr.code, EvMatrixErrorCode::Schema);
    }
}

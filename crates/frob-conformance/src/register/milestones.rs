#![deny(unsafe_code)]

//! Milestone registry (`registries/milestones.toml`, schema `frob.milestones/1`, `N40-06`).
//!
//! Stores the nine delivery milestones (`M0`..`M8`), critical-path membership, DESIGN planning
//! estimates (with append-only dated `[[amendment]]` overrides), exit observables, dependencies,
//! stop rules, and event-backed start/exit timestamps (`RC-21`).
//!
//! Also provides [`threshold_cites_weeks`] (`RC-20`), enforced by `register::validate` so no gate
//! threshold in `registries/gates.toml` may ever cite planning week counts or `estimate_weeks`.
//!
//! Determinism class D0; zero `unsafe`; depends strictly on `std` and `frob-core`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::id::{Blake3, hash_blob};
use frob_core::registry::toml::{self, Fields, Table, Value};

/// Authoritative schema identifier for `registries/milestones.toml`.
pub const MILESTONES_SCHEMA: &str = "frob.milestones/1";

/// Repository-relative path of the milestone registry.
pub const MILESTONES_PATH: &str = "registries/milestones.toml";

/// Reason slug emitted by `register::validate` when a gate threshold cites week counts (`RC-20`).
pub const REASON_THRESHOLD_CITES_WEEKS: &str = "threshold-cites-weeks";

/// Reason slug emitted by [`MilestoneRegistry::times_supported`] when a timestamp lacks event proof (`RC-21`).
pub const REASON_EXIT_TIME_UNSUPPORTED: &str = "exit-time-unsupported";

const SECONDS_PER_WEEK: u64 = 7 * 86_400;

/// Closed enumeration of the nine FrankenRobotics milestones (`M0`..`M8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MilestoneId {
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

impl MilestoneId {
    /// All nine milestones in canonical delivery order.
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

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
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
    pub const fn index(self) -> usize {
        self as usize
    }
}

impl fmt::Display for MilestoneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Fixed numeric week estimate for a single non-per-epic milestone.
///
/// Separate from [`Estimate::PerEpic`] so summing per-epic milestones is impossible without
/// explicit validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FixedEstimate(pub u32);

impl FixedEstimate {
    #[must_use]
    pub const fn weeks(self) -> u32 {
        self.0
    }
}

/// Sum a slice of strictly fixed week estimates (`M6` and `M8` are excluded by type).
#[must_use]
pub fn sum_fixed_estimates(estimates: &[FixedEstimate]) -> u32 {
    estimates.iter().map(|e| e.0).sum()
}

/// Planning estimate attached to a milestone row (`estimate_weeks`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Estimate {
    Weeks(FixedEstimate),
    PerEpic,
}

impl Estimate {
    #[must_use]
    pub const fn as_fixed(self) -> Option<FixedEstimate> {
        match self {
            Self::Weeks(w) => Some(w),
            Self::PerEpic => None,
        }
    }
}

/// Exact non-negative rational week duration (`num / den` in lowest terms, `den > 0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RationalWeeks {
    pub num: u64,
    pub den: u64,
}

impl RationalWeeks {
    /// Construct a reduced rational `num / den`.
    ///
    /// # Panics
    /// Panics if `den == 0`.
    #[must_use]
    pub fn new(num: u64, den: u64) -> Self {
        assert!(den > 0, "RationalWeeks denominator must be > 0");
        if num == 0 {
            return Self { num: 0, den: 1 };
        }
        let g = gcd_u64(num, den);
        Self {
            num: num / g,
            den: den / g,
        }
    }

    #[must_use]
    pub const fn from_weeks(weeks: u32) -> Self {
        Self {
            num: weeks as u64,
            den: 1,
        }
    }

    #[must_use]
    pub fn mul_ratio(self, factor_num: u64, factor_den: u64) -> Self {
        Self::new(
            self.num.saturating_mul(factor_num),
            self.den.saturating_mul(factor_den),
        )
    }

    #[must_use]
    pub fn to_f64(self) -> f64 {
        (self.num as f64) / (self.den as f64)
    }

    /// Format exact terminating half/tenth/integer values cleanly (e.g. `21/2` -> `"10.5"`, `7/1` -> `"7.0"`).
    #[must_use]
    pub fn format_decimal(self) -> String {
        if self.den == 1 {
            format!("{}.0", self.num)
        } else if self.den == 2 {
            let whole = self.num / 2;
            format!("{whole}.5")
        } else if 10u64.is_multiple_of(self.den) {
            let scaled = self.num * (10 / self.den);
            format!("{}.{}", scaled / 10, scaled % 10)
        } else {
            format!("{:.6}", self.to_f64())
        }
    }
}

impl fmt::Display for RationalWeeks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.num, self.den)
    }
}

/// Missing-foundation policy recorded on a milestone row (`N40-07`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IfMissingPolicy {
    pub text: String,
    pub routes: Vec<String>,
}

/// One `[[milestone]]` row of `registries/milestones.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MilestoneRow {
    pub id: MilestoneId,
    pub name: String,
    pub critical_path: bool,
    pub estimate_weeks: Estimate,
    pub exit_observable: String,
    pub demonstrates: Vec<String>,
    pub work_packages: Vec<String>,
    pub needs: Vec<MilestoneId>,
    pub stop_rule: String,
    pub started: String,
    pub exited: String,
    pub exit_record: String,
    pub needs_note: String,
    pub if_missing: IfMissingPolicy,
}

/// One append-only `[[amendment]]` overriding a milestone's planning estimate (`N40-06`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EstimateAmendment {
    pub milestone: MilestoneId,
    pub estimate_weeks: FixedEstimate,
    pub date: String,
    pub reason: String,
    pub adr: String,
}

/// Event-log record used by [`MilestoneRegistry::times_supported`] (`RC-21`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MilestoneEvent {
    /// Earliest tracker commit where a bead tagged with `milestone` moved to `in_progress`.
    InProgress {
        milestone: MilestoneId,
        bead: String,
        commit: String,
        utc_ts: String,
    },
    /// Commit introducing the milestone's exit record `docs/delivery/exits/M<n>/EXIT.md`.
    ExitRecord {
        milestone: MilestoneId,
        path: String,
        commit: String,
        utc_ts: String,
    },
}

/// Errors produced when loading, validating, or querying `registries/milestones.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MilestoneError {
    Io(String),
    Toml(String),
    Schema {
        context: String,
        field: String,
        message: String,
    },
    PerEpicNotSummable {
        milestone: MilestoneId,
    },
    ExitTimeUnsupported {
        milestone: MilestoneId,
        field: &'static str,
        observed: String,
        expected: String,
    },
}

impl fmt::Display for MilestoneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "milestones I/O error: {msg}"),
            Self::Toml(msg) => write!(f, "milestones TOML error: {msg}"),
            Self::Schema {
                context,
                field,
                message,
            } => write!(f, "milestones schema error [{context}.{field}]: {message}"),
            Self::PerEpicNotSummable { milestone } => write!(
                f,
                "milestone `{milestone}` has per-epic estimate_weeks and cannot be summed"
            ),
            Self::ExitTimeUnsupported {
                milestone,
                field,
                observed,
                expected,
            } => write!(
                f,
                "{REASON_EXIT_TIME_UNSUPPORTED} [{milestone}.{field}]: observed `{observed}` not supported by recorded events (expected `{expected}`)"
            ),
        }
    }
}

impl std::error::Error for MilestoneError {}

/// Loaded and validated `registries/milestones.toml` registry (`frob.milestones/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MilestoneRegistry {
    pub schema: String,
    pub milestones: Vec<MilestoneRow>,
    pub amendments: Vec<EstimateAmendment>,
    pub digest: Blake3,
}

impl MilestoneRegistry {
    /// Load and strictly validate a `milestones.toml` file from disk.
    pub fn load(path: &Path) -> Result<Self, MilestoneError> {
        let bytes = fs::read(path)
            .map_err(|e| MilestoneError::Io(format!("failed to read `{}`: {e}", path.display())))?;
        Self::parse_bytes(&bytes)
    }

    /// Parse and strictly validate raw `milestones.toml` bytes (D0 pure function).
    pub fn parse_bytes(bytes: &[u8]) -> Result<Self, MilestoneError> {
        let root = toml::parse(bytes).map_err(|e| MilestoneError::Toml(e.to_string()))?;
        let mut top = Fields::new(root, "milestones");
        let schema = top
            .require_str("schema")
            .map_err(|e| MilestoneError::Toml(e.to_string()))?;
        if schema != MILESTONES_SCHEMA {
            return Err(top.fail(MilestoneError::Schema {
                context: "root".to_owned(),
                field: "schema".to_owned(),
                message: format!("expected `{MILESTONES_SCHEMA}`, got `{schema}`"),
            }));
        }
        let raw_milestones = top
            .require_array("milestone")
            .map_err(|e| MilestoneError::Toml(e.to_string()))?;
        let raw_amendments = top
            .opt_array("amendment")
            .map_err(|e| MilestoneError::Toml(e.to_string()))?
            .unwrap_or_default();
        top.finish()
            .map_err(|e| MilestoneError::Toml(e.to_string()))?;

        if raw_milestones.len() != MilestoneId::ALL.len() {
            return Err(MilestoneError::Schema {
                context: "root".to_owned(),
                field: "milestone".to_owned(),
                message: format!(
                    "expected exactly {} milestones (M0..M8), found {}",
                    MilestoneId::ALL.len(),
                    raw_milestones.len()
                ),
            });
        }

        let mut milestones = Vec::with_capacity(raw_milestones.len());
        let mut seen = BTreeSet::new();
        for (idx, sp) in raw_milestones.into_iter().enumerate() {
            let tbl = match sp.value {
                Value::Table(t) => t,
                other => {
                    return Err(MilestoneError::Schema {
                        context: format!("milestone[{idx}]"),
                        field: "milestone".to_owned(),
                        message: format!("expected table, got {}", other.type_name()),
                    });
                }
            };
            let row = parse_milestone_row(tbl, idx)?;
            if !seen.insert(row.id) {
                return Err(MilestoneError::Schema {
                    context: format!("milestone[{idx}]"),
                    field: "id".to_owned(),
                    message: format!("duplicate milestone identifier `{}`", row.id),
                });
            }
            let expected_id = MilestoneId::ALL[idx];
            if row.id != expected_id {
                return Err(MilestoneError::Schema {
                    context: format!("milestone[{idx}]"),
                    field: "id".to_owned(),
                    message: format!(
                        "milestones must appear in order M0..M8: expected `{expected_id}`, got `{}`",
                        row.id
                    ),
                });
            }
            milestones.push(row);
        }

        // Cross-row invariants from N40-06: M7 must not depend on M5 or M6.
        let m7 = &milestones[MilestoneId::M7.index()];
        if m7.needs.contains(&MilestoneId::M5) || m7.needs.contains(&MilestoneId::M6) {
            return Err(MilestoneError::Schema {
                context: "M7".to_owned(),
                field: "needs".to_owned(),
                message: "M5 and M6 do not gate M7".to_owned(),
            });
        }

        let mut amendments = Vec::with_capacity(raw_amendments.len());
        for (idx, sp) in raw_amendments.into_iter().enumerate() {
            let tbl = match sp.value {
                Value::Table(t) => t,
                other => {
                    return Err(MilestoneError::Schema {
                        context: format!("amendment[{idx}]"),
                        field: "amendment".to_owned(),
                        message: format!("expected table, got {}", other.type_name()),
                    });
                }
            };
            let am = parse_amendment(tbl, idx, &milestones)?;
            amendments.push(am);
        }

        Ok(Self {
            schema,
            milestones,
            amendments,
            digest: hash_blob(bytes),
        })
    }

    /// Look up a milestone row by [`MilestoneId`].
    #[must_use]
    pub fn row(&self, id: MilestoneId) -> &MilestoneRow {
        &self.milestones[id.index()]
    }

    /// Critical-path milestone identifiers in delivery order (`[M0, M1, M2, M3, M4, M7]`).
    #[must_use]
    pub fn critical_path(&self) -> Vec<MilestoneId> {
        self.milestones
            .iter()
            .filter(|m| m.critical_path)
            .map(|m| m.id)
            .collect()
    }

    /// Effective estimate for `id`: returns the latest `[[amendment]]` by ISO date if any
    /// applies to `id`, otherwise the row's originally registered `estimate_weeks`.
    #[must_use]
    pub fn estimate(&self, id: MilestoneId) -> Estimate {
        let latest_override = self
            .amendments
            .iter()
            .enumerate()
            .filter(|(_, a)| a.milestone == id)
            .max_by(|(idx_a, a), (idx_b, b)| a.date.cmp(&b.date).then_with(|| idx_a.cmp(idx_b)))
            .map(|(_, a)| a.estimate_weeks);
        match latest_override {
            Some(fixed) => Estimate::Weeks(fixed),
            None => self.row(id).estimate_weeks,
        }
    }

    /// Sum the effective week estimates for `ids`, refusing any per-epic milestone (`M6`/`M8`).
    pub fn estimate_sum(&self, ids: &[MilestoneId]) -> Result<u32, MilestoneError> {
        let mut fixed = Vec::with_capacity(ids.len());
        for &id in ids {
            match self.estimate(id) {
                Estimate::Weeks(w) => fixed.push(w),
                Estimate::PerEpic => {
                    return Err(MilestoneError::PerEpicNotSummable { milestone: id });
                }
            }
        }
        Ok(sum_fixed_estimates(&fixed))
    }

    /// Exact rational schedule-gate threshold `1.5 * (estimate(M0) + estimate(M1))` (`BET-12`).
    pub fn schedule_threshold_weeks(&self) -> Result<RationalWeeks, MilestoneError> {
        let m0_m1 = self.estimate_sum(&[MilestoneId::M0, MilestoneId::M1])?;
        Ok(RationalWeeks::from_weeks(m0_m1).mul_ratio(3, 2))
    }

    /// Transitive closure of `needs` prerequisites for `id`.
    #[must_use]
    pub fn transitive_needs(&self, id: MilestoneId) -> BTreeSet<MilestoneId> {
        let mut closure = BTreeSet::new();
        let mut stack: Vec<MilestoneId> = self.row(id).needs.clone();
        while let Some(cur) = stack.pop() {
            if closure.insert(cur) {
                stack.extend_from_slice(&self.row(cur).needs);
            }
        }
        closure
    }

    /// Exact rational elapsed weeks `exited - started` for `id`, or `Ok(None)` when either
    /// timestamp is not yet recorded.
    pub fn elapsed_weeks(&self, id: MilestoneId) -> Result<Option<RationalWeeks>, MilestoneError> {
        let row = self.row(id);
        if row.started.is_empty() || row.exited.is_empty() {
            return Ok(None);
        }
        let (_, start_secs) = parse_timestamp_entry(&row.started, id.as_str(), "started")?;
        let (_, exit_secs) = parse_timestamp_entry(&row.exited, id.as_str(), "exited")?;
        if exit_secs < start_secs {
            return Err(MilestoneError::Schema {
                context: id.as_str().to_owned(),
                field: "exited".to_owned(),
                message: format!("exited `{}` precedes started `{}`", row.exited, row.started),
            });
        }
        let delta = (exit_secs - start_secs) as u64;
        Ok(Some(RationalWeeks::new(delta, SECONDS_PER_WEEK)))
    }

    /// Verify that any non-empty `started` and `exited` timestamps on `id` match recorded tracker
    /// and exit-record events (`RC-21`, refusal `exit-time-unsupported`).
    pub fn times_supported(
        &self,
        id: MilestoneId,
        events: &[MilestoneEvent],
    ) -> Result<(), MilestoneError> {
        let row = self.row(id);

        let mut earliest_start: Option<(i64, &str, &str)> = None;
        let mut exit_ev: Option<(i64, &str, &str, &str)> = None;

        for ev in events {
            match ev {
                MilestoneEvent::InProgress {
                    milestone,
                    commit,
                    utc_ts,
                    ..
                } if *milestone == id => {
                    let (_, secs) = parse_timestamp_entry(utc_ts, id.as_str(), "event.started")?;
                    let replace = match earliest_start {
                        None => true,
                        Some((best_secs, _, _)) => secs < best_secs,
                    };
                    if replace {
                        earliest_start = Some((secs, commit.as_str(), utc_ts.as_str()));
                    }
                }
                MilestoneEvent::ExitRecord {
                    milestone,
                    path,
                    commit,
                    utc_ts,
                } if *milestone == id => {
                    let (_, secs) = parse_timestamp_entry(utc_ts, id.as_str(), "event.exited")?;
                    exit_ev = Some((secs, path.as_str(), commit.as_str(), utc_ts.as_str()));
                }
                _ => {}
            }
        }

        if !row.started.is_empty() {
            let (obs_commit, obs_secs) =
                parse_timestamp_entry(&row.started, id.as_str(), "started")?;
            let Some((exp_secs, exp_commit, exp_ts)) = earliest_start else {
                return Err(MilestoneError::ExitTimeUnsupported {
                    milestone: id,
                    field: "started",
                    observed: row.started.clone(),
                    expected: "no in-progress tracker event on record".to_owned(),
                });
            };
            let commit_ok = obs_commit.as_deref().is_none_or(|c| c == exp_commit);
            if obs_secs != exp_secs || !commit_ok {
                return Err(MilestoneError::ExitTimeUnsupported {
                    milestone: id,
                    field: "started",
                    observed: row.started.clone(),
                    expected: format!("{exp_commit} {exp_ts}"),
                });
            }
        }

        if !row.exited.is_empty() {
            let (obs_commit, obs_secs) = parse_timestamp_entry(&row.exited, id.as_str(), "exited")?;
            let Some((exp_secs, exp_path, exp_commit, exp_ts)) = exit_ev else {
                return Err(MilestoneError::ExitTimeUnsupported {
                    milestone: id,
                    field: "exited",
                    observed: row.exited.clone(),
                    expected: "no exit-record commit event on record".to_owned(),
                });
            };
            let commit_ok = obs_commit.as_deref().is_none_or(|c| c == exp_commit);
            let path_ok = row.exit_record.is_empty() || row.exit_record == exp_path;
            if obs_secs != exp_secs || !commit_ok || !path_ok {
                return Err(MilestoneError::ExitTimeUnsupported {
                    milestone: id,
                    field: "exited",
                    observed: row.exited.clone(),
                    expected: format!("{exp_commit} {exp_ts} ({exp_path})"),
                });
            }
        }

        Ok(())
    }

    /// Validate that every milestone row carries `N40-07`'s `needs_note` and `if_missing`
    /// metadata (`M0` and `M7` non-empty `needs_note`, the other seven empty; all nine
    /// non-empty `if_missing.text`).
    pub fn validate_firewall_fields(&self) -> Result<(), MilestoneError> {
        for row in &self.milestones {
            let id = row.id;
            let expects_note = matches!(id, MilestoneId::M0 | MilestoneId::M7);
            if expects_note && row.needs_note.trim().is_empty() {
                return Err(MilestoneError::Schema {
                    context: id.as_str().to_owned(),
                    field: "needs_note".to_owned(),
                    message: format!("milestone `{id}` must declare a non-empty `needs_note`"),
                });
            }
            if !expects_note && !row.needs_note.trim().is_empty() {
                return Err(MilestoneError::Schema {
                    context: id.as_str().to_owned(),
                    field: "needs_note".to_owned(),
                    message: format!("milestone `{id}` must have an empty `needs_note`"),
                });
            }
            if row.if_missing.text.trim().is_empty() {
                return Err(MilestoneError::Schema {
                    context: id.as_str().to_owned(),
                    field: "if_missing.text".to_owned(),
                    message: format!("milestone `{id}` must declare non-empty `if_missing.text`"),
                });
            }
        }
        Ok(())
    }
}

/// Top-level convenience loader (`register::milestones::load`).
pub fn load(path: &Path) -> Result<MilestoneRegistry, MilestoneError> {
    MilestoneRegistry::load(path)
}

/// Returns `true` iff a gate `threshold` string illegally cites `estimate_weeks` or a week count
/// (`N40-06`, control `RC-20`, refusal `threshold-cites-weeks`).
#[must_use]
pub fn threshold_cites_weeks(threshold: &str) -> bool {
    let lower = threshold.to_ascii_lowercase();
    if lower.contains("estimate_weeks") {
        return true;
    }

    let words: Vec<&str> = lower
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '.'))
        .filter(|w| !w.is_empty())
        .collect();

    for (idx, &w) in words.iter().enumerate() {
        // Hyphenated forms like "5-week", "2-weeks", "two-week".
        if let Some(prefix) = w.strip_suffix("-week").or_else(|| w.strip_suffix("-weeks"))
            && is_week_count_token(prefix)
        {
            return true;
        }
        // Separate count followed by "week" or "weeks", e.g. "5 weeks", "10.5 weeks", "two weeks".
        if (w == "week" || w == "weeks") && idx > 0 && is_week_count_token(words[idx - 1]) {
            return true;
        }
    }
    false
}

fn is_week_count_token(tok: &str) -> bool {
    let trimmed = tok.trim_matches(|c: char| c == '(' || c == ')' || c == ',');
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.bytes().any(|b| b.is_ascii_digit())
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        return true;
    }
    matches!(
        trimmed,
        "one"
            | "two"
            | "three"
            | "four"
            | "five"
            | "six"
            | "seven"
            | "eight"
            | "nine"
            | "ten"
            | "eleven"
            | "twelve"
    )
}

fn parse_milestone_row(tbl: Table, idx: usize) -> Result<MilestoneRow, MilestoneError> {
    let ctx = format!("milestone[{idx}]");
    let mut f = Fields::new(tbl, &ctx);

    let id_raw = require_non_empty(&mut f, "id", &ctx)?;
    let Some(id) = MilestoneId::parse(&id_raw) else {
        return Err(f.fail(MilestoneError::Schema {
            context: ctx,
            field: "id".to_owned(),
            message: format!("unknown milestone id `{id_raw}` (expected M0..M8)"),
        }));
    };
    let row_ctx = id.as_str().to_owned();

    let name = require_non_empty(&mut f, "name", &row_ctx)?;
    let critical_path = f
        .require_bool("critical_path")
        .map_err(|e| MilestoneError::Toml(e.to_string()))?;

    let estimate_weeks = parse_estimate_field(&mut f, id, &row_ctx)?;
    let exit_observable = require_non_empty(&mut f, "exit_observable", &row_ctx)?;
    let demonstrates = require_str_array(&mut f, "demonstrates", &row_ctx)?;
    let work_packages = require_str_array(&mut f, "work_packages", &row_ctx)?;
    let needs_raw = require_str_array(&mut f, "needs", &row_ctx)?;
    let mut needs = Vec::with_capacity(needs_raw.len());
    let mut seen_needs = BTreeSet::new();
    for raw_need in needs_raw {
        let Some(dep) = MilestoneId::parse(&raw_need) else {
            return Err(f.fail(MilestoneError::Schema {
                context: row_ctx,
                field: "needs".to_owned(),
                message: format!("unknown prerequisite milestone `{raw_need}`"),
            }));
        };
        if dep >= id {
            return Err(f.fail(MilestoneError::Schema {
                context: row_ctx,
                field: "needs".to_owned(),
                message: format!("milestone `{id}` cannot depend on `{dep}` (must precede `{id}`)"),
            }));
        }
        if !seen_needs.insert(dep) {
            return Err(f.fail(MilestoneError::Schema {
                context: row_ctx,
                field: "needs".to_owned(),
                message: format!("duplicate prerequisite `{dep}`"),
            }));
        }
        needs.push(dep);
    }

    let stop_rule = require_non_empty(&mut f, "stop_rule", &row_ctx)?;
    let started = f
        .require_str("started")
        .map_err(|e| MilestoneError::Toml(e.to_string()))?;
    let exited = f
        .require_str("exited")
        .map_err(|e| MilestoneError::Toml(e.to_string()))?;
    let exit_record = f
        .require_str("exit_record")
        .map_err(|e| MilestoneError::Toml(e.to_string()))?;
    let needs_note = f
        .opt_str("needs_note")
        .map_err(|e| MilestoneError::Toml(e.to_string()))?
        .unwrap_or_default();
    let if_missing = match f
        .opt_table("if_missing")
        .map_err(|e| MilestoneError::Toml(e.to_string()))?
    {
        Some(im_tbl) => {
            let im_ctx = format!("{row_ctx}.if_missing");
            let mut im = Fields::new(im_tbl, &im_ctx);
            let text = require_non_empty(&mut im, "text", &im_ctx)?;
            let routes = require_str_array(&mut im, "routes", &im_ctx)?;
            im.finish()
                .map_err(|e| MilestoneError::Toml(e.to_string()))?;
            IfMissingPolicy { text, routes }
        }
        None => IfMissingPolicy::default(),
    };
    f.finish()
        .map_err(|e| MilestoneError::Toml(e.to_string()))?;

    if !started.is_empty() {
        let (_, start_secs) = parse_timestamp_entry(&started, &row_ctx, "started")?;
        if !exited.is_empty() {
            let (_, exit_secs) = parse_timestamp_entry(&exited, &row_ctx, "exited")?;
            if exit_secs < start_secs {
                return Err(MilestoneError::Schema {
                    context: row_ctx,
                    field: "exited".to_owned(),
                    message: format!("exited `{exited}` precedes started `{started}`"),
                });
            }
        }
    } else if !exited.is_empty() {
        parse_timestamp_entry(&exited, &row_ctx, "exited")?;
    }

    Ok(MilestoneRow {
        id,
        name,
        critical_path,
        estimate_weeks,
        exit_observable,
        demonstrates,
        work_packages,
        needs,
        stop_rule,
        started,
        exited,
        exit_record,
        needs_note,
        if_missing,
    })
}

fn parse_estimate_field(
    f: &mut Fields,
    id: MilestoneId,
    ctx: &str,
) -> Result<Estimate, MilestoneError> {
    let Some(sp) = f.take("estimate_weeks") else {
        return Err(f.fail(MilestoneError::Schema {
            context: ctx.to_owned(),
            field: "estimate_weeks".to_owned(),
            message: "missing required `estimate_weeks`".to_owned(),
        }));
    };
    let is_per_epic_milestone = matches!(id, MilestoneId::M6 | MilestoneId::M8);
    match sp.value {
        Value::Str(s) if s == "per-epic" => {
            if !is_per_epic_milestone {
                return Err(f.fail(MilestoneError::Schema {
                    context: ctx.to_owned(),
                    field: "estimate_weeks".to_owned(),
                    message: format!("only M6 and M8 may use `per-epic`, not `{id}`"),
                }));
            }
            Ok(Estimate::PerEpic)
        }
        Value::Int(n) => {
            if is_per_epic_milestone {
                return Err(f.fail(MilestoneError::Schema {
                    context: ctx.to_owned(),
                    field: "estimate_weeks".to_owned(),
                    message: format!("`{id}` must use `estimate_weeks = \"per-epic\"`"),
                }));
            }
            let Ok(w) = u32::try_from(n) else {
                return Err(f.fail(MilestoneError::Schema {
                    context: ctx.to_owned(),
                    field: "estimate_weeks".to_owned(),
                    message: format!("estimate_weeks must be a positive integer, got {n}"),
                }));
            };
            if w == 0 {
                return Err(f.fail(MilestoneError::Schema {
                    context: ctx.to_owned(),
                    field: "estimate_weeks".to_owned(),
                    message: "estimate_weeks must be >= 1".to_owned(),
                }));
            }
            Ok(Estimate::Weeks(FixedEstimate(w)))
        }
        other => Err(f.fail(MilestoneError::Schema {
            context: ctx.to_owned(),
            field: "estimate_weeks".to_owned(),
            message: format!(
                "expected positive integer or `\"per-epic\"`, got {}",
                other.type_name()
            ),
        })),
    }
}

fn parse_amendment(
    tbl: Table,
    idx: usize,
    milestones: &[MilestoneRow],
) -> Result<EstimateAmendment, MilestoneError> {
    let ctx = format!("amendment[{idx}]");
    let mut f = Fields::new(tbl, &ctx);

    let ms_raw = require_non_empty(&mut f, "milestone", &ctx)?;
    let Some(milestone) = MilestoneId::parse(&ms_raw) else {
        return Err(f.fail(MilestoneError::Schema {
            context: ctx,
            field: "milestone".to_owned(),
            message: format!("unknown milestone `{ms_raw}` (expected M0..M8)"),
        }));
    };
    if matches!(
        milestones[milestone.index()].estimate_weeks,
        Estimate::PerEpic
    ) {
        return Err(f.fail(MilestoneError::Schema {
            context: ctx,
            field: "milestone".to_owned(),
            message: format!(
                "per-epic milestone `{milestone}` cannot take a numeric estimate amendment"
            ),
        }));
    }

    let weeks_raw = f
        .require_int("estimate_weeks")
        .map_err(|e| MilestoneError::Schema {
            context: ctx.clone(),
            field: "estimate_weeks".to_owned(),
            message: e.to_string(),
        })?;
    let Ok(w) = u32::try_from(weeks_raw) else {
        return Err(f.fail(MilestoneError::Schema {
            context: ctx,
            field: "estimate_weeks".to_owned(),
            message: format!("estimate_weeks must be positive, got {weeks_raw}"),
        }));
    };
    if w == 0 {
        return Err(f.fail(MilestoneError::Schema {
            context: ctx,
            field: "estimate_weeks".to_owned(),
            message: "estimate_weeks must be >= 1".to_owned(),
        }));
    }

    let date = require_non_empty(&mut f, "date", &ctx)?;
    if !is_valid_iso_date(&date) {
        return Err(f.fail(MilestoneError::Schema {
            context: ctx,
            field: "date".to_owned(),
            message: format!("expected YYYY-MM-DD date, got `{date}`"),
        }));
    }
    let reason = require_non_empty(&mut f, "reason", &ctx)?;
    let adr = require_non_empty(&mut f, "adr", &ctx)?;
    if !adr.starts_with("docs/adr/") || adr.contains("..") {
        return Err(f.fail(MilestoneError::Schema {
            context: ctx,
            field: "adr".to_owned(),
            message: format!("amendment adr `{adr}` must cite a repo path under `docs/adr/`"),
        }));
    }
    f.finish()
        .map_err(|e| MilestoneError::Toml(e.to_string()))?;

    Ok(EstimateAmendment {
        milestone,
        estimate_weeks: FixedEstimate(w),
        date,
        reason,
        adr,
    })
}

fn require_non_empty(f: &mut Fields, key: &str, ctx: &str) -> Result<String, MilestoneError> {
    let val = f.require_str(key).map_err(|e| MilestoneError::Schema {
        context: ctx.to_owned(),
        field: key.to_owned(),
        message: e.to_string(),
    })?;
    if val.trim().is_empty() {
        return Err(f.fail(MilestoneError::Schema {
            context: ctx.to_owned(),
            field: key.to_owned(),
            message: format!("`{key}` must be non-empty"),
        }));
    }
    Ok(val)
}

fn require_str_array(f: &mut Fields, key: &str, ctx: &str) -> Result<Vec<String>, MilestoneError> {
    let arr = f.require_array(key).map_err(|e| MilestoneError::Schema {
        context: ctx.to_owned(),
        field: key.to_owned(),
        message: e.to_string(),
    })?;
    let mut out = Vec::with_capacity(arr.len());
    for sp in arr {
        match sp.value {
            Value::Str(s) => out.push(s),
            other => {
                return Err(f.fail(MilestoneError::Schema {
                    context: ctx.to_owned(),
                    field: key.to_owned(),
                    message: format!("array element must be string, got {}", other.type_name()),
                }));
            }
        }
    }
    Ok(out)
}

/// Parse `"YYYY-MM-DDTHH:MMZ"`, `"YYYY-MM-DDTHH:MM:SSZ"`, or `"<commit> <utc-ts>"`.
fn parse_timestamp_entry(
    raw: &str,
    ctx: &str,
    field: &str,
) -> Result<(Option<String>, i64), MilestoneError> {
    let trimmed = raw.trim();
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    let (commit, ts_str) = match parts.as_slice() {
        [ts] => (None, *ts),
        [c, ts] => {
            let hex_ok = (7..=40).contains(&c.len())
                && c.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
            if !hex_ok {
                return Err(MilestoneError::Schema {
                    context: ctx.to_owned(),
                    field: field.to_owned(),
                    message: format!("invalid commit prefix `{c}` in `{raw}`"),
                });
            }
            (Some((*c).to_owned()), *ts)
        }
        _ => {
            return Err(MilestoneError::Schema {
                context: ctx.to_owned(),
                field: field.to_owned(),
                message: format!("expected `<utc>` or `<commit> <utc>`, got `{raw}`"),
            });
        }
    };
    let secs = parse_iso_utc_seconds(ts_str).ok_or_else(|| MilestoneError::Schema {
        context: ctx.to_owned(),
        field: field.to_owned(),
        message: format!(
            "invalid UTC timestamp `{ts_str}` (expected YYYY-MM-DDTHH:MMZ or YYYY-MM-DDTHH:MM:SSZ)"
        ),
    })?;
    Ok((commit, secs))
}

fn is_valid_iso_date(date: &str) -> bool {
    let b = date.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let Ok(y) = date[0..4].parse::<i64>() else {
        return false;
    };
    let Ok(m) = date[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(d) = date[8..10].parse::<u32>() else {
        return false;
    };
    (1..=12).contains(&m) && (1..=days_in_month(y, m)).contains(&d)
}

fn parse_iso_utc_seconds(ts: &str) -> Option<i64> {
    let core = ts.strip_suffix('Z')?;
    let (date_part, time_part) = core.split_once('T')?;
    if !is_valid_iso_date(date_part) {
        return None;
    }
    let y: i64 = date_part[0..4].parse().ok()?;
    let m: u32 = date_part[5..7].parse().ok()?;
    let d: u32 = date_part[8..10].parse().ok()?;

    let tb = time_part.as_bytes();
    let (hh, mm, ss): (u32, u32, u32) = match tb.len() {
        5 if tb[2] == b':' => (
            time_part[0..2].parse().ok()?,
            time_part[3..5].parse().ok()?,
            0,
        ),
        8 if tb[2] == b':' && tb[5] == b':' => (
            time_part[0..2].parse().ok()?,
            time_part[3..5].parse().ok()?,
            time_part[6..8].parse().ok()?,
        ),
        _ => return None,
    };
    if hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    let days = days_from_civil(y, m, d);
    Some(days * 86_400 + i64::from(hh) * 3_600 + i64::from(mm) * 60 + i64::from(ss))
}

fn is_leap_year(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(y) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Howard Hinnant's exact civil-date to days-since-1970-01-01 conversion.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y_adj = y - i64::from(m <= 2);
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = (y_adj - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + u64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

/// Return a map of `id -> name` for downstream consumers (`README`, `N38b-20`, `N40-04`).
#[must_use]
pub fn milestone_names(reg: &MilestoneRegistry) -> BTreeMap<MilestoneId, String> {
    reg.milestones
        .iter()
        .map(|m| (m.id, m.name.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::register::validate::{ValidationContext, parse_and_validate_bytes};

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("crates/frob-conformance sits two levels below repo root")
            .to_path_buf()
    }

    fn committed_bytes() -> Vec<u8> {
        if let Some(ov) = std::env::var_os("FROB_MILESTONES_FILE") {
            return fs::read(ov).expect("read FROB_MILESTONES_FILE");
        }
        fs::read(repo_root().join(MILESTONES_PATH)).expect("read registries/milestones.toml")
    }

    fn committed_registry() -> MilestoneRegistry {
        MilestoneRegistry::parse_bytes(&committed_bytes())
            .expect("registries/milestones.toml loads")
    }

    #[test]
    fn nine_rows_in_order() {
        let reg = committed_registry();
        assert_eq!(reg.schema, MILESTONES_SCHEMA);
        assert_eq!(reg.milestones.len(), 9);
        let ids: Vec<MilestoneId> = reg.milestones.iter().map(|m| m.id).collect();
        assert_eq!(ids, MilestoneId::ALL);

        let expected_observables = [
            (
                MilestoneId::M0,
                "The admission records, one kernel on three backends, and the incumbent phase ledger on `trj`",
            ),
            (
                MilestoneId::M1,
                "NS-01, NS-07 and the docking scenario demonstrated; the schedule gate (BET-12) met",
            ),
            (
                MilestoneId::M2,
                "Kill decisions for the kernel toolchain, contact, Metal and mixed batches recorded as ADRs",
            ),
            (
                MilestoneId::M3,
                "The partial ten-fold gate (GATE-TENFOLD-06) recorded, whatever the ratio",
            ),
            (
                MilestoneId::M4,
                "Rank agreement measured; the family-policy bets decided",
            ),
            (
                MilestoneId::M5,
                "The Reality lane has a record or a recorded no-claim",
            ),
            (MilestoneId::M6, "Per-epic plans and kill gates"),
            (
                MilestoneId::M7,
                "The measured ratio published with its phase ledger (GATE-TENFOLD-07)",
            ),
            (MilestoneId::M8, "Per-epic plans and stop rules"),
        ];
        for (id, expected) in expected_observables {
            assert_eq!(reg.row(id).exit_observable, expected);
        }

        // Negative controls: tenth row and duplicate identifier are rejected.
        let mut tenth = String::from_utf8(committed_bytes()).unwrap();
        tenth.push_str("\n[[milestone]]\nid = \"M9\"\nname = \"Extra\"\ncritical_path = false\nestimate_weeks = 1\nexit_observable = \"x\"\ndemonstrates = []\nwork_packages = []\nneeds = [\"M8\"]\nstop_rule = \"x\"\nstarted = \"\"\nexited = \"\"\nexit_record = \"\"\n");
        assert!(MilestoneRegistry::parse_bytes(tenth.as_bytes()).is_err());

        let dup =
            String::from_utf8(committed_bytes())
                .unwrap()
                .replacen("id = \"M2\"", "id = \"M1\"", 1);
        assert!(MilestoneRegistry::parse_bytes(dup.as_bytes()).is_err());
    }

    #[test]
    fn critical_path_is_six() {
        let reg = committed_registry();
        assert_eq!(
            reg.critical_path(),
            vec![
                MilestoneId::M0,
                MilestoneId::M1,
                MilestoneId::M2,
                MilestoneId::M3,
                MilestoneId::M4,
                MilestoneId::M7,
            ]
        );
    }

    #[test]
    fn critical_path_sum_33() {
        let reg = committed_registry();
        let cp = reg.critical_path();
        assert_eq!(reg.estimate_sum(&cp).unwrap(), 33);
    }

    #[test]
    fn m0_m1_sum_7_threshold_10_5() {
        let reg = committed_registry();
        let sum = reg
            .estimate_sum(&[MilestoneId::M0, MilestoneId::M1])
            .unwrap();
        assert_eq!(sum, 7);
        let threshold = reg.schedule_threshold_weeks().unwrap();
        assert_eq!(threshold, RationalWeeks { num: 21, den: 2 });
        assert_eq!(threshold.format_decimal(), "10.5");
    }

    #[test]
    fn per_epic_estimates_not_summed() {
        let reg = committed_registry();
        assert_eq!(reg.estimate(MilestoneId::M6), Estimate::PerEpic);
        assert_eq!(reg.estimate(MilestoneId::M8), Estimate::PerEpic);
        assert!(reg.estimate(MilestoneId::M6).as_fixed().is_none());
        assert!(reg.estimate(MilestoneId::M8).as_fixed().is_none());
        assert!(matches!(
            reg.estimate_sum(&[MilestoneId::M0, MilestoneId::M6]),
            Err(MilestoneError::PerEpicNotSummable {
                milestone: MilestoneId::M6
            })
        ));
        assert!(matches!(
            reg.estimate_sum(&[MilestoneId::M8]),
            Err(MilestoneError::PerEpicNotSummable {
                milestone: MilestoneId::M8
            })
        ));
    }

    #[test]
    fn elapsed_weeks() {
        let mut reg = committed_registry();
        assert_eq!(reg.elapsed_weeks(MilestoneId::M1).unwrap(), None);
        reg.milestones[MilestoneId::M1.index()].started = "2027-01-04T00:00Z".to_owned();
        reg.milestones[MilestoneId::M1.index()].exited = "2027-02-22T00:00Z".to_owned();
        let elapsed = reg.elapsed_weeks(MilestoneId::M1).unwrap().unwrap();
        assert_eq!(elapsed, RationalWeeks { num: 7, den: 1 });
        assert_eq!(elapsed.format_decimal(), "7.0");
    }

    #[test]
    fn m7_needs_m4_only() {
        let reg = committed_registry();
        let m7 = reg.row(MilestoneId::M7);
        assert_eq!(m7.needs, vec![MilestoneId::M4]);
        assert!(!m7.needs.contains(&MilestoneId::M5));
        assert!(!m7.needs.contains(&MilestoneId::M6));
        let closure = reg.transitive_needs(MilestoneId::M7);
        let expected: BTreeSet<MilestoneId> = [
            MilestoneId::M0,
            MilestoneId::M1,
            MilestoneId::M2,
            MilestoneId::M3,
            MilestoneId::M4,
        ]
        .into_iter()
        .collect();
        assert_eq!(closure, expected);
    }

    #[test]
    fn stop_rule_present() {
        let reg = committed_registry();
        for m in &reg.milestones {
            assert!(
                !m.stop_rule.trim().is_empty(),
                "milestone {} stop_rule must be non-empty",
                m.id
            );
        }

        // Negative control: planted empty stop_rule rejected.
        let mut raw = String::from_utf8(committed_bytes()).unwrap();
        let old = format!("stop_rule = {:?}", reg.row(MilestoneId::M8).stop_rule);
        assert!(raw.contains(&old));
        raw = raw.replacen(&old, "stop_rule = \"\"", 1);
        let err = MilestoneRegistry::parse_bytes(raw.as_bytes()).unwrap_err();
        assert!(matches!(
            err,
            MilestoneError::Schema { ref field, .. } if field == "stop_rule"
        ));
    }

    #[test]
    fn amendment_supersedes_estimate() {
        let base_str = String::from_utf8(committed_bytes()).unwrap();
        let with_am = format!(
            "{base_str}\n[[amendment]]\nmilestone = \"M2\"\nestimate_weeks = 8\ndate = \"2027-03-01\"\nreason = \"Re-planned batch backend cadence\"\nadr = \"docs/adr/ADR-REPLAN-M2.md\"\n"
        );
        let reg =
            MilestoneRegistry::parse_bytes(with_am.as_bytes()).expect("valid amendment loads");
        assert_eq!(
            reg.estimate(MilestoneId::M2),
            Estimate::Weeks(FixedEstimate(8))
        );
        assert_eq!(
            reg.row(MilestoneId::M2).estimate_weeks,
            Estimate::Weeks(FixedEstimate(6)),
            "row estimate_weeks must keep the registered baseline value"
        );

        // Negative control 1: missing date rejected naming `date`.
        let no_date = format!(
            "{base_str}\n[[amendment]]\nmilestone = \"M2\"\nestimate_weeks = 8\nreason = \"x\"\nadr = \"docs/adr/ADR-REPLAN-M2.md\"\n"
        );
        let e1 = MilestoneRegistry::parse_bytes(no_date.as_bytes()).unwrap_err();
        assert!(matches!(e1, MilestoneError::Schema { ref field, .. } if field == "date"));

        // Negative control 2: missing adr rejected naming `adr`.
        let no_adr = format!(
            "{base_str}\n[[amendment]]\nmilestone = \"M2\"\nestimate_weeks = 8\ndate = \"2027-03-01\"\nreason = \"x\"\n"
        );
        let e2 = MilestoneRegistry::parse_bytes(no_adr.as_bytes()).unwrap_err();
        assert!(matches!(e2, MilestoneError::Schema { ref field, .. } if field == "adr"));

        // Negative control 3: amendment naming per-epic M6 rejected naming `milestone`.
        let on_m6 = format!(
            "{base_str}\n[[amendment]]\nmilestone = \"M6\"\nestimate_weeks = 4\ndate = \"2027-03-01\"\nreason = \"x\"\nadr = \"docs/adr/ADR-REPLAN-M6.md\"\n"
        );
        let e3 = MilestoneRegistry::parse_bytes(on_m6.as_bytes()).unwrap_err();
        assert!(matches!(e3, MilestoneError::Schema { ref field, .. } if field == "milestone"));
    }

    #[test]
    fn exit_time_unsupported() {
        let mut reg = committed_registry();
        let events = vec![
            MilestoneEvent::InProgress {
                milestone: MilestoneId::M1,
                bead: "BD-101".to_owned(),
                commit: "1111111".to_owned(),
                utc_ts: "2027-01-04T00:00Z".to_owned(),
            },
            MilestoneEvent::InProgress {
                milestone: MilestoneId::M1,
                bead: "BD-102".to_owned(),
                commit: "2222222".to_owned(),
                utc_ts: "2027-01-10T00:00Z".to_owned(),
            },
            MilestoneEvent::ExitRecord {
                milestone: MilestoneId::M1,
                path: "docs/delivery/exits/M1/EXIT.md".to_owned(),
                commit: "3333333".to_owned(),
                utc_ts: "2027-02-22T00:00Z".to_owned(),
            },
        ];

        // When a subject file already supplies `started`/`exited` on M1 (e.g. planted RC-21
        // fixture from milestone_registry.sh), enforce `times_supported` on the loaded row directly.
        if !reg.row(MilestoneId::M1).started.is_empty()
            || !reg.row(MilestoneId::M1).exited.is_empty()
        {
            // Display, not Debug: the message carries the refusal slug `exit-time-unsupported`.
            if let Err(e) = reg.times_supported(MilestoneId::M1, &events) {
                panic!("loaded M1 timestamps must be supported by recorded events: {e}");
            }
        }

        reg.milestones[MilestoneId::M1.index()].started = "1111111 2027-01-04T00:00Z".to_owned();
        reg.milestones[MilestoneId::M1.index()].exited = "3333333 2027-02-22T00:00Z".to_owned();
        reg.milestones[MilestoneId::M1.index()].exit_record =
            "docs/delivery/exits/M1/EXIT.md".to_owned();
        assert!(reg.times_supported(MilestoneId::M1, &events).is_ok());

        // Negative control (RC-21): hand-typed exited 2027-02-15T00:00Z refused naming M1 and exited.
        reg.milestones[MilestoneId::M1.index()].exited = "3333333 2027-02-15T00:00Z".to_owned();
        let err = reg.times_supported(MilestoneId::M1, &events).unwrap_err();
        assert!(matches!(
            err,
            MilestoneError::ExitTimeUnsupported {
                milestone: MilestoneId::M1,
                field: "exited",
                ..
            }
        ));
        assert!(err.to_string().contains(REASON_EXIT_TIME_UNSUPPORTED));
        assert!(err.to_string().contains("M1"));
        assert!(err.to_string().contains("exited"));
    }

    #[test]
    fn estimate_not_cited_by_gate() {
        // Live committed registries/gates.toml must never cite week counts.
        let live_gates =
            fs::read(repo_root().join("registries/gates.toml")).expect("read gates.toml");
        let parsed = parse_and_validate_bytes(
            &live_gates,
            "registries/gates.toml",
            &ValidationContext::default(),
        )
        .expect("committed gates.toml must pass validation");
        for g in &parsed.gates {
            if let Some(ref thr) = g.threshold {
                assert!(
                    !threshold_cites_weeks(thr),
                    "live gate {} threshold illegally cites weeks: {thr}",
                    g.id
                );
            }
        }

        // Negative control 1: synthetic gate citing `estimate_weeks` is refused with `threshold-cites-weeks`.
        let cites_field = r#"
schema = "frob.gates/1"

[[gate]]
id = "GATE-TEST-01"
claim = "known-answer"
claim_id = "GATE-TEST-01"
section = "43.1"
threshold = "Delivered within estimate_weeks budget"
milestone = "M1"
tier = ["G0:host"]
controls = ["NC-0001"]
"#;
        let errs1 = parse_and_validate_bytes(
            cites_field.as_bytes(),
            "synthetic_estimate_weeks.toml",
            &ValidationContext::default(),
        )
        .unwrap_err();
        assert!(
            errs1
                .iter()
                .any(|v| v.reason == REASON_THRESHOLD_CITES_WEEKS
                    && v.gate_id.as_deref() == Some("GATE-TEST-01")),
            "expected threshold-cites-weeks naming GATE-TEST-01, got {errs1:?}"
        );

        // Negative control 2: synthetic gate citing "5 weeks" is refused with `threshold-cites-weeks`.
        let cites_five = cites_field.replace(
            "Delivered within estimate_weeks budget",
            "Completed inside 5 weeks on host",
        );
        let errs2 = parse_and_validate_bytes(
            cites_five.as_bytes(),
            "synthetic_five_weeks.toml",
            &ValidationContext::default(),
        )
        .unwrap_err();
        assert!(
            errs2
                .iter()
                .any(|v| v.reason == REASON_THRESHOLD_CITES_WEEKS
                    && v.gate_id.as_deref() == Some("GATE-TEST-01")),
            "expected threshold-cites-weeks naming GATE-TEST-01, got {errs2:?}"
        );
    }

    #[test]
    fn firewall_fields_present() {
        let reg = committed_registry();
        reg.validate_firewall_fields().expect(
            "committed milestones.toml must declare needs_note and if_missing on all 9 rows",
        );
        assert!(!reg.row(MilestoneId::M0).needs_note.is_empty());
        assert!(!reg.row(MilestoneId::M7).needs_note.is_empty());
        for m in [
            MilestoneId::M1,
            MilestoneId::M2,
            MilestoneId::M3,
            MilestoneId::M4,
            MilestoneId::M5,
            MilestoneId::M6,
            MilestoneId::M8,
        ] {
            assert!(reg.row(m).needs_note.is_empty());
        }
        assert!(
            reg.row(MilestoneId::M2)
                .if_missing
                .routes
                .contains(&"variant:no-gpu".to_owned())
        );

        // Negative control: empty M0 needs_note fails validate_firewall_fields.
        let mut bad = reg;
        bad.milestones[MilestoneId::M0.index()].needs_note.clear();
        let err = bad.validate_firewall_fields().unwrap_err();
        assert!(matches!(
            err,
            MilestoneError::Schema { ref field, .. } if field == "needs_note"
        ));
    }
}

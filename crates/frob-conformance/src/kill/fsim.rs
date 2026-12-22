#![deny(unsafe_code)]

//! `KILL-FSIM` trigger ledger schema, validator, pure D0 evaluator, and CLI (`N33a-10`).
//!
//! Guards bet `BET-04` (consuming FrankenSim by path behind `frob-fsim`) with three
//! pre-registered triggers:
//! 1. Effort clock: sum of `effort_clock.entries[*].hours >= 80` while `passed_on` is empty.
//! 2. Cold check over the machine envelope: newest INT-FSIM-01 cold-check record has
//!    `wall_s > 3600`, `peak_rss_bytes > 16 GiB`, or `cores > 8`.
//! 3. Upstream breakage share: more than 4 distinct weekday breakage days (`> 20%` of 20
//!    working days) in any 28-calendar-day window `[d, d + 27]`, where every entry's
//!    attribution is backed by a content-addressed `xtask check-stack --json` report.
//!
//! Pure D0 evaluation: writes nothing to `registries/gates.toml`, uses zero `unsafe`,
//! and parses TOML/JSON exclusively via `frob_core::registry::toml` and `frob_core::json`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use frob_core::canon::{self, CanonError, Canonical, CanonicalBytes, Value};
use frob_core::id::hash_blob;
use frob_core::json::{self, Limits};
use frob_core::registry::toml::{self, Fields, Table, Value as TomlValue};

use crate::admission::{AdmissionRecord, AdmissionStatus, MeasureNum};

/// Schema identifier of `docs/delivery/kill-fsim/ledger.toml` (`N33a-10`).
pub const LEDGER_SCHEMA: &str = "frob.kill-fsim-ledger/1";

/// Schema identifier of the canonical evaluation printed by `kill_fsim evaluate` (`N33a-10`).
pub const EVALUATION_SCHEMA: &str = "frob.kill-fsim-evaluation/1";

/// Default repository-relative path of the `KILL-FSIM` trigger ledger.
pub const DEFAULT_LEDGER_REL: &str = "docs/delivery/kill-fsim/ledger.toml";

/// Trigger 1 limit: two weeks of M0 effort (10 working days × 8 h = 80 h).
pub const EFFORT_LIMIT_HOURS: i64 = 80;

/// Trigger 2 wall-time envelope limit (1 hour = 3,600 s).
pub const COLD_WALL_LIMIT_S: i64 = 3_600;

/// Trigger 2 memory envelope limit (16 GiB = 16 × 2^30 bytes).
pub const COLD_RSS_LIMIT_BYTES: i64 = 16 * 1024 * 1024 * 1024;

/// Trigger 2 CPU-core envelope limit (8 cores).
pub const COLD_CORES_LIMIT: i64 = 8;

/// Trigger 3 rolling window span in calendar days (4 weeks = 28 consecutive days).
pub const BREAKAGE_WINDOW_CALENDAR_DAYS: i32 = 28;

/// Trigger 3 maximum non-firing distinct breakage days in any 28-day window (4/20 = 0.20; 5 fires).
pub const BREAKAGE_MAX_ALLOWED_DAYS: i64 = 4;

const ALLOWED_BREAKAGE_KINDS: &[&str] = &["build", "admission-gate", "parity-gate", "api-change"];

/// Exact non-negative decimal scaled by 1,000 (thousandths), keeping TOML parsing and
/// arithmetic strictly free of floating-point drift (D0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Dec3(pub i64);

impl Dec3 {
    /// Construct from an exact integer value (`n * 1000`).
    #[must_use]
    pub const fn from_int(n: i64) -> Self {
        Self(n * 1_000)
    }

    /// Construct directly from thousandths.
    #[must_use]
    pub const fn from_millis(millis: i64) -> Self {
        Self(millis)
    }

    /// Construct from a finite non-negative `f64`, rounded to the nearest thousandth.
    pub fn from_f64_rounded(x: f64) -> Result<Self, String> {
        if !x.is_finite() || x < 0.0 {
            return Err(format!("expected finite non-negative number, got {x}"));
        }
        let scaled = (x * 1_000.0).round();
        if scaled > (i64::MAX / 2) as f64 {
            return Err(format!("number out of range: {x}"));
        }
        Ok(Self(scaled as i64))
    }

    /// Construct from a `MeasureNum` read from an admission record.
    pub fn from_measure_num(m: MeasureNum) -> Result<Self, String> {
        match m {
            MeasureNum::Int(n) => {
                if n < 0 {
                    return Err(format!("negative integer {n}"));
                }
                n.checked_mul(1_000)
                    .map(Self)
                    .ok_or_else(|| format!("integer overflow scaling {n}"))
            }
            MeasureNum::Float(x) => Self::from_f64_rounded(x),
        }
    }

    /// Parse a non-negative integer or decimal string (up to 3 fractional digits, e.g. `"79.5"`, `"449.811"`).
    pub fn parse_str(raw: &str) -> Result<Self, String> {
        let s = raw.trim();
        if s.is_empty() || s.starts_with('-') || s.starts_with('+') {
            return Err(format!("expected non-negative decimal, got `{raw}`"));
        }
        let (whole_s, frac_s) = match s.split_once('.') {
            Some((w, f)) => (w, f),
            None => (s, ""),
        };
        if whole_s.is_empty()
            || !whole_s.bytes().all(|b| b.is_ascii_digit())
            || !frac_s.bytes().all(|b| b.is_ascii_digit())
            || frac_s.len() > 3
            || (s.contains('.') && frac_s.is_empty())
        {
            return Err(format!(
                "expected non-negative decimal with at most 3 fractional digits, got `{raw}`"
            ));
        }
        let whole: i64 = whole_s
            .parse()
            .map_err(|_| format!("integer out of range in `{raw}`"))?;
        let frac: i64 = if frac_s.is_empty() {
            0
        } else {
            let mut padded = frac_s.to_owned();
            while padded.len() < 3 {
                padded.push('0');
            }
            padded
                .parse()
                .map_err(|_| format!("fractional digits out of range in `{raw}`"))?
        };
        whole
            .checked_mul(1_000)
            .and_then(|v| v.checked_add(frac))
            .map(Self)
            .ok_or_else(|| format!("decimal overflow in `{raw}`"))
    }

    /// Parse either a TOML integer or quoted decimal string (`frob_core::registry::toml` subset).
    pub fn from_toml_value(val: &TomlValue, field: &str) -> Result<Self, String> {
        match val {
            TomlValue::Int(n) => {
                if *n < 0 {
                    return Err(format!("`{field}` must be non-negative, got {n}"));
                }
                n.checked_mul(1_000)
                    .map(Self)
                    .ok_or_else(|| format!("`{field}` overflow: {n}"))
            }
            TomlValue::Str(s) => Self::parse_str(s).map_err(|e| format!("`{field}`: {e}")),
            other => Err(format!(
                "`{field}` expected integer or decimal string, found {}",
                other.type_name()
            )),
        }
    }

    /// Checked addition of two `Dec3` values.
    #[must_use]
    pub fn saturating_add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }

    /// Convert to `f64` for shortest-decimal JSON emission when fractional.
    #[must_use]
    pub fn as_f64(self) -> f64 {
        (self.0 as f64) / 1_000.0
    }
}

impl Canonical for Dec3 {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        if self.0 % 1_000 == 0 {
            w.int53(self.0 / 1_000)
        } else {
            w.f64_shortest(self.as_f64())
        }
    }
}

impl fmt::Display for Dec3 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 % 1_000 == 0 {
            write!(f, "{}", self.0 / 1_000)
        } else {
            let whole = self.0 / 1_000;
            let frac = (self.0 % 1_000).abs();
            let frac_str = format!("{frac:03}");
            let trimmed = frac_str.trim_end_matches('0');
            write!(f, "{whole}.{trimmed}")
        }
    }
}

/// One effort-clock log entry inside `[effort_clock].entries`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffortEntry {
    pub date: String,
    pub session: String,
    pub hours: Dec3,
    pub note: String,
}

/// Trigger 1 series (`[effort_clock]`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EffortClock {
    pub started: String,
    pub entries: Vec<EffortEntry>,
    pub passed_on: String,
}

/// Trigger 2 row (`[[cold_check]]`): one per INT-FSIM-01 admission record that measured `cold_check_s`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColdCheckRow {
    pub record: String,
    pub wall_s: Dec3,
    pub peak_rss_bytes: i64,
    pub cores: i64,
    pub host: String,
}

/// Trigger 3 row (`[[breakage_day]]`): one upstream breakage incident backed by a `check-stack` report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreakageDayRow {
    pub date: String,
    pub pin_from: String,
    pub pin_to: String,
    pub kind: String,
    pub located: String,
    pub classified_by: String,
    pub evidence: String,
    pub cost_hours: Dec3,
}

/// Parsed `KILL-FSIM` trigger ledger (`frob.kill-fsim-ledger/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillFsimLedger {
    pub schema: String,
    pub effort_clock: Option<EffortClock>,
    pub cold_checks: Vec<ColdCheckRow>,
    pub breakage_days: Vec<BreakageDayRow>,
    /// BLAKE3 hex digest of the raw ledger bytes (computed automatically on load/parse).
    pub ledger_hash: String,
}

impl Default for KillFsimLedger {
    fn default() -> Self {
        Self {
            schema: LEDGER_SCHEMA.to_owned(),
            effort_clock: None,
            cold_checks: Vec::new(),
            breakage_days: Vec::new(),
            ledger_hash: hash_blob(b"").to_hex(),
        }
    }
}

impl KillFsimLedger {
    /// Load and parse a ledger file from `path` strictly via `frob_core::registry::toml`.
    pub fn load(path: &Path) -> Result<Self, KillFsimError> {
        let bytes = fs::read(path).map_err(|e| {
            KillFsimError::new(
                "io",
                path.display().to_string(),
                format!("failed to read ledger `{}`: {e}", path.display()),
            )
        })?;
        Self::parse_bytes(&bytes, &path.display().to_string())
    }

    /// Parse raw ledger TOML bytes strictly via `frob_core::registry::toml`.
    pub fn parse_bytes(bytes: &[u8], source_label: &str) -> Result<Self, KillFsimError> {
        let ledger_hash = hash_blob(bytes).to_hex();
        let root = toml::parse(bytes).map_err(|e| {
            KillFsimError::new(
                "parse-error",
                source_label,
                format!("TOML parse error in `{source_label}`: {e}"),
            )
        })?;
        let mut top = Fields::new(root, source_label);
        let raw_schema = top
            .opt_str("schema")
            .map_err(|e| KillFsimError::new("parse-error", source_label, e.to_string()))?;
        let raw_clock = top
            .opt_table("effort_clock")
            .map_err(|e| KillFsimError::new("parse-error", source_label, e.to_string()))?;
        let raw_cold = top
            .opt_array("cold_check")
            .map_err(|e| KillFsimError::new("parse-error", source_label, e.to_string()))?;
        let raw_break = top
            .opt_array("breakage_day")
            .map_err(|e| KillFsimError::new("parse-error", source_label, e.to_string()))?;
        top.finish()
            .map_err(|e| KillFsimError::new("parse-error", source_label, e.to_string()))?;

        let schema = raw_schema.ok_or_else(|| {
            KillFsimError::new(
                "schema",
                source_label,
                format!("missing required top-level `schema = \"{LEDGER_SCHEMA}\"`"),
            )
        })?;
        if schema != LEDGER_SCHEMA {
            return Err(KillFsimError::new(
                "schema",
                source_label,
                format!("expected schema `{LEDGER_SCHEMA}`, got `{schema}`"),
            ));
        }

        let effort_clock = match raw_clock {
            Some(tbl) => Some(parse_effort_clock(tbl, source_label)?),
            None => None,
        };

        let mut cold_checks = Vec::new();
        if let Some(items) = raw_cold {
            for (idx, sp) in items.into_iter().enumerate() {
                let ctx = format!("cold_check[{idx}]");
                let TomlValue::Table(tbl) = sp.value else {
                    return Err(KillFsimError::new(
                        "parse-error",
                        ctx,
                        format!("expected table, found {}", sp.value.type_name()),
                    ));
                };
                cold_checks.push(parse_cold_check_row(tbl, &ctx)?);
            }
        }

        let mut breakage_days = Vec::new();
        if let Some(items) = raw_break {
            for (idx, sp) in items.into_iter().enumerate() {
                let ctx = format!("breakage_day[{idx}]");
                let TomlValue::Table(tbl) = sp.value else {
                    return Err(KillFsimError::new(
                        "parse-error",
                        ctx,
                        format!("expected table, found {}", sp.value.type_name()),
                    ));
                };
                breakage_days.push(parse_breakage_day_row(tbl, &ctx)?);
            }
        }

        Ok(Self {
            schema,
            effort_clock,
            cold_checks,
            breakage_days,
            ledger_hash,
        })
    }
}

fn parse_effort_clock(table: Table, _source_label: &str) -> Result<EffortClock, KillFsimError> {
    let mut f = Fields::new(table, "effort_clock");
    let started = f
        .opt_str("started")
        .map_err(|e| KillFsimError::new("parse-error", "effort_clock", e.to_string()))?;
    let raw_entries = f
        .opt_array("entries")
        .map_err(|e| KillFsimError::new("parse-error", "effort_clock", e.to_string()))?;
    let passed_on = f
        .opt_str("passed_on")
        .map_err(|e| KillFsimError::new("parse-error", "effort_clock", e.to_string()))?;
    f.finish()
        .map_err(|e| KillFsimError::new("parse-error", "effort_clock", e.to_string()))?;

    let started = started.unwrap_or_default();
    let passed_on = passed_on.unwrap_or_default();
    let mut entries = Vec::new();
    if let Some(items) = raw_entries {
        for (idx, sp) in items.into_iter().enumerate() {
            let ctx = format!("effort_clock.entries[{idx}]");
            let TomlValue::Table(tbl) = sp.value else {
                return Err(KillFsimError::new(
                    "parse-error",
                    ctx,
                    format!("expected inline table, found {}", sp.value.type_name()),
                ));
            };
            let mut ef = Fields::new(tbl, &ctx);
            let date = ef
                .opt_str("date")
                .map_err(|e| KillFsimError::new("parse-error", &ctx, e.to_string()))?;
            let session = ef
                .opt_str("session")
                .map_err(|e| KillFsimError::new("parse-error", &ctx, e.to_string()))?;
            let raw_hours = ef.take("hours");
            let note = ef
                .opt_str("note")
                .map_err(|e| KillFsimError::new("parse-error", &ctx, e.to_string()))?;
            ef.finish()
                .map_err(|e| KillFsimError::new("parse-error", &ctx, e.to_string()))?;

            let date =
                date.ok_or_else(|| KillFsimError::new("parse-error", &ctx, "missing `date`"))?;
            let session = session
                .ok_or_else(|| KillFsimError::new("parse-error", &ctx, "missing `session`"))?;
            let note =
                note.ok_or_else(|| KillFsimError::new("parse-error", &ctx, "missing `note`"))?;
            let hours_sp = raw_hours
                .ok_or_else(|| KillFsimError::new("parse-error", &ctx, "missing `hours`"))?;
            let hours = Dec3::from_toml_value(&hours_sp.value, "hours")
                .map_err(|e| KillFsimError::new("parse-error", &ctx, e))?;
            entries.push(EffortEntry {
                date,
                session,
                hours,
                note,
            });
        }
    }

    Ok(EffortClock {
        started,
        entries,
        passed_on,
    })
}

fn parse_cold_check_row(table: Table, ctx: &str) -> Result<ColdCheckRow, KillFsimError> {
    let mut f = Fields::new(table, ctx);
    let record = f
        .opt_str("record")
        .map_err(|e| KillFsimError::new("parse-error", ctx, e.to_string()))?;
    let raw_wall = f.take("wall_s");
    let peak_rss_bytes = f
        .opt_int("peak_rss_bytes")
        .map_err(|e| KillFsimError::new("parse-error", ctx, e.to_string()))?;
    let cores = f
        .opt_int("cores")
        .map_err(|e| KillFsimError::new("parse-error", ctx, e.to_string()))?;
    let host = f
        .opt_str("host")
        .map_err(|e| KillFsimError::new("parse-error", ctx, e.to_string()))?;
    f.finish()
        .map_err(|e| KillFsimError::new("parse-error", ctx, e.to_string()))?;

    let record =
        record.ok_or_else(|| KillFsimError::new("parse-error", ctx, "missing `record`"))?;
    let wall_sp =
        raw_wall.ok_or_else(|| KillFsimError::new("parse-error", ctx, "missing `wall_s`"))?;
    let wall_s = Dec3::from_toml_value(&wall_sp.value, "wall_s")
        .map_err(|e| KillFsimError::new("parse-error", ctx, e))?;
    let peak_rss_bytes = peak_rss_bytes
        .ok_or_else(|| KillFsimError::new("parse-error", ctx, "missing `peak_rss_bytes`"))?;
    let cores = cores.ok_or_else(|| KillFsimError::new("parse-error", ctx, "missing `cores`"))?;
    let host = host.ok_or_else(|| KillFsimError::new("parse-error", ctx, "missing `host`"))?;

    Ok(ColdCheckRow {
        record,
        wall_s,
        peak_rss_bytes,
        cores,
        host,
    })
}

fn parse_breakage_day_row(table: Table, ctx: &str) -> Result<BreakageDayRow, KillFsimError> {
    let mut f = Fields::new(table, ctx);
    let date = f
        .opt_str("date")
        .map_err(|e| KillFsimError::new("parse-error", ctx, e.to_string()))?;
    let pin_from = f
        .opt_str("pin_from")
        .map_err(|e| KillFsimError::new("parse-error", ctx, e.to_string()))?;
    let pin_to = f
        .opt_str("pin_to")
        .map_err(|e| KillFsimError::new("parse-error", ctx, e.to_string()))?;
    let kind = f
        .opt_str("kind")
        .map_err(|e| KillFsimError::new("parse-error", ctx, e.to_string()))?;
    let located = f
        .opt_str("located")
        .map_err(|e| KillFsimError::new("parse-error", ctx, e.to_string()))?;
    let classified_by = f
        .opt_str("classified_by")
        .map_err(|e| KillFsimError::new("parse-error", ctx, e.to_string()))?;
    let evidence = f
        .opt_str("evidence")
        .map_err(|e| KillFsimError::new("parse-error", ctx, e.to_string()))?;
    let raw_cost = f.take("cost_hours");
    f.finish()
        .map_err(|e| KillFsimError::new("parse-error", ctx, e.to_string()))?;

    let date = date.ok_or_else(|| KillFsimError::new("parse-error", ctx, "missing `date`"))?;
    let pin_from =
        pin_from.ok_or_else(|| KillFsimError::new("parse-error", ctx, "missing `pin_from`"))?;
    let pin_to =
        pin_to.ok_or_else(|| KillFsimError::new("parse-error", ctx, "missing `pin_to`"))?;
    let kind = kind.ok_or_else(|| KillFsimError::new("parse-error", ctx, "missing `kind`"))?;
    let located =
        located.ok_or_else(|| KillFsimError::new("parse-error", ctx, "missing `located`"))?;
    let classified_by = classified_by.unwrap_or_default();
    let evidence =
        evidence.ok_or_else(|| KillFsimError::new("parse-error", ctx, "missing `evidence`"))?;
    let cost_hours = match raw_cost {
        Some(sp) => Dec3::from_toml_value(&sp.value, "cost_hours")
            .map_err(|e| KillFsimError::new("parse-error", ctx, e))?,
        None => Dec3(0),
    };

    Ok(BreakageDayRow {
        date,
        pin_from,
        pin_to,
        kind,
        located,
        classified_by,
        evidence,
        cost_hours,
    })
}

/// Validation or load error returned by [`evaluate`] or [`KillFsimLedger::load`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillFsimError {
    pub kind: &'static str,
    pub entry: String,
    pub message: String,
}

impl KillFsimError {
    #[must_use]
    pub fn new(kind: &'static str, entry: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind,
            entry: entry.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for KillFsimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}: {}", self.kind, self.entry, self.message)
    }
}

impl std::error::Error for KillFsimError {}

/// Evidence records supplied to [`evaluate`]: admission records, foundation index,
/// `check-stack --json` classification reports, optional git repo root for commit evidence,
/// and available toolchains for fallback-(b) detection.
#[derive(Debug, Clone, Default)]
pub struct EvaluationRecords {
    /// Content-addressed `frob.admission/1` records keyed by their 64-lower-hex BLAKE3 hash.
    pub admissions: BTreeMap<String, AdmissionRecord>,
    /// Foundation rows from `franken-stack.lock`: maps `foundation.id` (e.g. `"FD-FSIM"`)
    /// to `foundation.name` (e.g. `"frankensim"`).
    pub foundations: BTreeMap<String, String>,
    /// In-memory `check-stack --json` report bytes keyed by 64-lower-hex filename stem.
    pub check_stack_reports: BTreeMap<String, Vec<u8>>,
    /// Directory searched for `<classified_by>.json` when not present in `check_stack_reports`.
    pub check_stack_dir: Option<PathBuf>,
    /// Additional commit hashes accepted as valid `breakage_day.evidence` in pure tests.
    pub known_commits: BTreeSet<String>,
    /// Optional git repository root used to resolve commit-hash `evidence` when not in `admissions`.
    pub repo_root: Option<PathBuf>,
    /// Available toolchains (used to detect "fail on every available toolchain" for fallback-b).
    pub available_toolchains: Vec<String>,
    /// Current pinned `FD-FSIM` revision (optional; used for fallback-b all-toolchains check).
    pub frankensim_pin: Option<String>,
}

impl EvaluationRecords {
    /// Construct an empty record set pre-seeded with `FD-FSIM -> frankensim`.
    #[must_use]
    pub fn with_frankensim_foundation() -> Self {
        let mut out = Self::default();
        out.foundations
            .insert("FD-FSIM".to_owned(), "frankensim".to_owned());
        out
    }

    /// Insert one admission record, computing its canonical BLAKE3 hash as key.
    pub fn insert_admission(&mut self, record: AdmissionRecord) -> Result<String, KillFsimError> {
        let bytes = record
            .to_canonical_bytes()
            .map_err(|e| KillFsimError::new("canon-error", &record.gate, e.to_string()))?;
        let hash = hash_blob(bytes.as_bytes()).to_hex();
        self.admissions.insert(hash.clone(), record);
        Ok(hash)
    }

    /// Load admission records (`receipts/admissions/**/*.json`), foundation rows and pin
    /// (`franken-stack.lock`), and check-stack reports directory from a repository root.
    pub fn load_from_repo(
        repo_root: &Path,
        check_stack_dir: Option<PathBuf>,
    ) -> Result<Self, KillFsimError> {
        let mut out = Self {
            check_stack_dir: check_stack_dir
                .or_else(|| Some(repo_root.join("docs/delivery/kill-fsim/check-stack"))),
            repo_root: Some(repo_root.to_path_buf()),
            ..Self::default()
        };

        // Load foundations and current FD-FSIM pin from franken-stack.lock if present.
        let lock_path = repo_root.join("franken-stack.lock");
        if lock_path.is_file() {
            let bytes = fs::read(&lock_path).map_err(|e| {
                KillFsimError::new(
                    "io",
                    "franken-stack.lock",
                    format!("failed to read `{}`: {e}", lock_path.display()),
                )
            })?;
            let root = toml::parse(&bytes).map_err(|e| {
                KillFsimError::new(
                    "parse-error",
                    "franken-stack.lock",
                    format!("TOML parse error: {e}"),
                )
            })?;
            if let Some(tc) = root.get("toolchain").and_then(TomlValue::as_str) {
                out.available_toolchains.push(tc.to_owned());
            }
            if let Some(arr) = root.get("foundation").and_then(TomlValue::as_array) {
                for sp in arr {
                    if let Some(tbl) = sp.value.as_table()
                        && let (Some(id), Some(name)) = (
                            tbl.get("id").and_then(TomlValue::as_str),
                            tbl.get("name").and_then(TomlValue::as_str),
                        )
                    {
                        out.foundations.insert(id.to_owned(), name.to_owned());
                        if id == "FD-FSIM"
                            && let Some(rev) = tbl.get("git_rev").and_then(TomlValue::as_str)
                        {
                            out.frankensim_pin = Some(rev.to_owned());
                        }
                    }
                }
            }
        }
        if out.foundations.is_empty() {
            out.foundations
                .insert("FD-FSIM".to_owned(), "frankensim".to_owned());
        }

        // Load all admission records under receipts/admissions/<GATE>/<64-hex>.json.
        let admissions_root = repo_root.join("receipts/admissions");
        if admissions_root.is_dir() {
            let mut gate_dirs: Vec<PathBuf> = fs::read_dir(&admissions_root)
                .map_err(|e| {
                    KillFsimError::new(
                        "io",
                        "receipts/admissions",
                        format!("failed to read `{}`: {e}", admissions_root.display()),
                    )
                })?
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            gate_dirs.sort();
            for gate_dir in gate_dirs {
                let mut files: Vec<PathBuf> = fs::read_dir(&gate_dir)
                    .map_err(|e| {
                        KillFsimError::new(
                            "io",
                            gate_dir.display().to_string(),
                            format!("failed to read `{}`: {e}", gate_dir.display()),
                        )
                    })?
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("json")
                    })
                    .collect();
                files.sort();
                for file in files {
                    let stem = file
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_owned();
                    let bytes = fs::read(&file).map_err(|e| {
                        KillFsimError::new(
                            "io",
                            file.display().to_string(),
                            format!("failed to read admission `{}`: {e}", file.display()),
                        )
                    })?;
                    let actual_hash = hash_blob(&bytes).to_hex();
                    if stem != actual_hash {
                        return Err(KillFsimError::new(
                            "admission-hash-mismatch",
                            file.display().to_string(),
                            format!(
                                "admission file `{}` hashes to `{actual_hash}`, not `{stem}`",
                                file.display()
                            ),
                        ));
                    }
                    let rec = AdmissionRecord::from_json_bytes(&bytes).map_err(|e| {
                        KillFsimError::new(
                            "admission-parse",
                            file.display().to_string(),
                            e.to_string(),
                        )
                    })?;
                    out.admissions.insert(actual_hash, rec);
                }
            }
        }

        Ok(out)
    }

    fn resolve_foundation(&self, located: &str) -> Option<(String, String)> {
        if let Some(name) = self.foundations.get(located) {
            return Some((located.to_owned(), name.clone()));
        }
        self.foundations
            .iter()
            .find(|(_, name)| name.as_str() == located)
            .map(|(id, name)| (id.clone(), name.clone()))
    }

    fn resolve_evidence(&self, evidence: &str) -> bool {
        if self.admissions.contains_key(evidence) || self.known_commits.contains(evidence) {
            return true;
        }
        if let Some(root) = &self.repo_root
            && is_hex_range(evidence, 7, 40)
            && let Ok(out) = Command::new("git")
                .args(["--no-optional-locks", "-C"])
                .arg(root)
                .args(["cat-file", "-e", &format!("{evidence}^{{commit}}")])
                .output()
            && out.status.success()
        {
            return true;
        }
        false
    }

    fn load_check_stack_report(&self, hash: &str) -> Result<Vec<u8>, String> {
        if let Some(bytes) = self.check_stack_reports.get(hash) {
            return Ok(bytes.clone());
        }
        if let Some(dir) = &self.check_stack_dir {
            let p = dir.join(format!("{hash}.json"));
            if p.is_file() {
                return fs::read(&p).map_err(|e| format!("failed to read `{}`: {e}", p.display()));
            }
        }
        Err(format!(
            "check-stack report `{hash}.json` not found beside ledger"
        ))
    }
}

/// Overall evaluation state (`not-run` when all three triggers have `no-data`, `evaluated` otherwise).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvaluationState {
    NotRun,
    Evaluated,
}

impl EvaluationState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotRun => "not-run",
            Self::Evaluated => "evaluated",
        }
    }
}

/// Per-trigger evaluation state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerState {
    NoData,
    NotMet,
    Met,
}

impl TriggerState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoData => "no-data",
            Self::NotMet => "not-met",
            Self::Met => "met",
        }
    }
}

/// Fallback recommendation returned by [`evaluate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recommendation {
    None,
    FallbackA,
    FallbackB,
}

impl Recommendation {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::FallbackA => "fallback-a",
            Self::FallbackB => "fallback-b",
        }
    }
}

/// Cold-check envelope reading (measured or limit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvelopeReading {
    pub wall_s: Dec3,
    pub peak_rss_bytes: i64,
    pub cores: i64,
}

impl Canonical for EnvelopeReading {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.int53("cores", self.cores)?;
            o.int53("peak_rss_bytes", self.peak_rss_bytes)?;
            o.member_term("wall_s", &self.wall_s)?;
            Ok(())
        })
    }
}

/// Typed measured/limit payload inside a [`TriggerEval`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerValue {
    Dec(Dec3),
    Int(i64),
    Envelope(EnvelopeReading),
}

impl Canonical for TriggerValue {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        match self {
            Self::Dec(d) => d.write(w),
            Self::Int(n) => w.int53(*n),
            Self::Envelope(e) => e.write(w),
        }
    }
}

/// One trigger's evaluation row inside [`KillStatus::triggers`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerEval {
    pub id: &'static str,
    pub state: TriggerState,
    pub measured: Option<TriggerValue>,
    pub limit: TriggerValue,
    pub unit: &'static str,
}

impl Canonical for TriggerEval {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("id", self.id)?;
            o.member_term("limit", &self.limit)?;
            match &self.measured {
                Some(m) => o.member_term("measured", m)?,
                None => o.null("measured")?,
            }
            o.str("state", self.state.as_str())?;
            o.str("unit", self.unit)?;
            Ok(())
        })
    }
}

/// Flat summary of the three measured values and their comparison limits (`KillStatus::measured`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillMeasured {
    pub effort_hours: Option<Dec3>,
    pub effort_limit_hours: i64,
    pub effort_passed_on: String,
    pub cold_check_wall_s: Option<Dec3>,
    pub cold_check_wall_limit_s: i64,
    pub cold_check_peak_rss_bytes: Option<i64>,
    pub cold_check_peak_rss_limit_bytes: i64,
    pub cold_check_cores: Option<i64>,
    pub cold_check_cores_limit: i64,
    pub breakage_max_28d: Option<i64>,
    pub breakage_max_allowed_28d: i64,
}

impl Canonical for KillMeasured {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            match self.breakage_max_28d {
                Some(v) => o.int53("breakage_max_28d", v)?,
                None => o.null("breakage_max_28d")?,
            }
            o.int53("breakage_max_allowed_28d", self.breakage_max_allowed_28d)?;
            match self.cold_check_cores {
                Some(v) => o.int53("cold_check_cores", v)?,
                None => o.null("cold_check_cores")?,
            }
            o.int53("cold_check_cores_limit", self.cold_check_cores_limit)?;
            match self.cold_check_peak_rss_bytes {
                Some(v) => o.int53("cold_check_peak_rss_bytes", v)?,
                None => o.null("cold_check_peak_rss_bytes")?,
            }
            o.int53(
                "cold_check_peak_rss_limit_bytes",
                self.cold_check_peak_rss_limit_bytes,
            )?;
            o.int53("cold_check_wall_limit_s", self.cold_check_wall_limit_s)?;
            match self.cold_check_wall_s {
                Some(v) => o.member_term("cold_check_wall_s", &v)?,
                None => o.null("cold_check_wall_s")?,
            }
            match self.effort_hours {
                Some(v) => o.member_term("effort_hours", &v)?,
                None => o.null("effort_hours")?,
            }
            o.int53("effort_limit_hours", self.effort_limit_hours)?;
            o.str("effort_passed_on", &self.effort_passed_on)?;
            Ok(())
        })
    }
}

/// Complete `frob.kill-fsim-evaluation/1` status returned by [`evaluate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillStatus {
    pub schema: &'static str,
    pub ledger_hash: String,
    pub state: EvaluationState,
    pub fired: bool,
    pub triggers: [TriggerEval; 3],
    pub measured: KillMeasured,
    pub recommended: Recommendation,
}

impl KillStatus {
    /// Serialize to canonical `frob.kill-fsim-evaluation/1` JSON bytes (D0).
    pub fn to_canonical_bytes(&self) -> Result<CanonicalBytes, KillFsimError> {
        canon::to_canonical(self)
            .map_err(|e| KillFsimError::new("canon-error", "evaluation", e.to_string()))
    }

    /// Compute the BLAKE3 hex digest of the canonical evaluation bytes.
    pub fn evaluation_hash(&self) -> Result<String, KillFsimError> {
        Ok(hash_blob(self.to_canonical_bytes()?.as_bytes()).to_hex())
    }
}

impl Canonical for KillStatus {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("fired", self.fired)?;
            o.str("ledger_hash", &self.ledger_hash)?;
            o.member_term("measured", &self.measured)?;
            o.str("recommended", self.recommended.as_str())?;
            o.str("schema", self.schema)?;
            o.str("state", self.state.as_str())?;
            o.array("triggers", |a| {
                for t in &self.triggers {
                    a.push_term(t)?;
                }
                Ok(())
            })?;
            Ok(())
        })
    }
}

/// True when the `N33a-10` planted defect that counts breakage incidents rather than
/// distinct calendar days is active (`FROB_PLANTED=frob-conformance/n33a-10-count-incidents`).
#[must_use]
pub fn plant_count_incidents() -> bool {
    frob_core::planted!(crate::planted::CATALOG, "n33a-10-count-incidents")
}

/// True when the `N33a-10` planted defect that evaluates the worst cold check across all
/// rows rather than the newest record is active (`FROB_PLANTED=frob-conformance/n33a-10-worst-cold-check`).
#[must_use]
pub fn plant_worst_cold_check() -> bool {
    frob_core::planted!(crate::planted::CATALOG, "n33a-10-worst-cold-check")
}

/// Validate `ledger` against `records` and evaluate all three `KILL-FSIM` triggers (pure, D0).
pub fn evaluate(
    ledger: &KillFsimLedger,
    records: &EvaluationRecords,
) -> Result<KillStatus, KillFsimError> {
    validate(ledger, records)?;

    // --- Trigger 1: M0 effort on INT-FSIM-01 ---
    let (t1_state, effort_hours, passed_on) = match &ledger.effort_clock {
        Some(clock) if !clock.entries.is_empty() || !clock.passed_on.is_empty() => {
            let mut sum = Dec3(0);
            for e in &clock.entries {
                sum = sum.saturating_add(e.hours);
            }
            let met = clock.passed_on.is_empty() && sum >= Dec3::from_int(EFFORT_LIMIT_HOURS);
            (
                if met {
                    TriggerState::Met
                } else {
                    TriggerState::NotMet
                },
                Some(sum),
                clock.passed_on.clone(),
            )
        }
        _ => (TriggerState::NoData, None, String::new()),
    };

    // --- Trigger 2: Cold check over the machine envelope ---
    let (t2_state, cold_envelope) = if ledger.cold_checks.is_empty() {
        (TriggerState::NoData, None)
    } else {
        let reading = if plant_worst_cold_check() {
            // Planted defect: takes worst figure across all rows instead of the newest record.
            let mut worst_wall = Dec3(0);
            let mut worst_rss = 0i64;
            let mut worst_cores = 0i64;
            for row in &ledger.cold_checks {
                if row.wall_s > worst_wall {
                    worst_wall = row.wall_s;
                }
                if row.peak_rss_bytes > worst_rss {
                    worst_rss = row.peak_rss_bytes;
                }
                if row.cores > worst_cores {
                    worst_cores = row.cores;
                }
            }
            EnvelopeReading {
                wall_s: worst_wall,
                peak_rss_bytes: worst_rss,
                cores: worst_cores,
            }
        } else {
            // Normal rule: newest INT-FSIM-01 admission record that has a cold_check row,
            // ordered by recorded.date (tie-broken by later ledger row index).
            let newest = ledger
                .cold_checks
                .iter()
                .enumerate()
                .max_by(|(idx_a, a), (idx_b, b)| {
                    let date_a = records
                        .admissions
                        .get(&a.record)
                        .map_or("", |r| r.recorded.date.as_str());
                    let date_b = records
                        .admissions
                        .get(&b.record)
                        .map_or("", |r| r.recorded.date.as_str());
                    date_a.cmp(date_b).then_with(|| idx_a.cmp(idx_b))
                })
                .map(|(_, row)| row)
                .expect("non-empty cold_checks");
            EnvelopeReading {
                wall_s: newest.wall_s,
                peak_rss_bytes: newest.peak_rss_bytes,
                cores: newest.cores,
            }
        };
        let met = reading.wall_s > Dec3::from_int(COLD_WALL_LIMIT_S)
            || reading.peak_rss_bytes > COLD_RSS_LIMIT_BYTES
            || reading.cores > COLD_CORES_LIMIT;
        (
            if met {
                TriggerState::Met
            } else {
                TriggerState::NotMet
            },
            Some(reading),
        )
    };

    // --- Trigger 3: Upstream breakage share in any 28-calendar-day window ---
    let (t3_state, breakage_max) = if ledger.breakage_days.is_empty() {
        (TriggerState::NoData, None)
    } else {
        let mut day_nums: Vec<i32> = Vec::with_capacity(ledger.breakage_days.len());
        for row in &ledger.breakage_days {
            let d = parse_iso_date(&row.date).expect("validated ISO date");
            day_nums.push(d);
        }
        let max_count = if plant_count_incidents() {
            // Planted defect: counts raw incidents instead of distinct calendar days.
            day_nums.sort_unstable();
            max_days_in_28d_window(&day_nums)
        } else {
            let distinct: BTreeSet<i32> = day_nums.into_iter().collect();
            let sorted_distinct: Vec<i32> = distinct.into_iter().collect();
            max_days_in_28d_window(&sorted_distinct)
        };
        let met = max_count > BREAKAGE_MAX_ALLOWED_DAYS;
        (
            if met {
                TriggerState::Met
            } else {
                TriggerState::NotMet
            },
            Some(max_count),
        )
    };

    let state = if t1_state == TriggerState::NoData
        && t2_state == TriggerState::NoData
        && t3_state == TriggerState::NoData
    {
        EvaluationState::NotRun
    } else {
        EvaluationState::Evaluated
    };

    let fired = t1_state == TriggerState::Met
        || t2_state == TriggerState::Met
        || t3_state == TriggerState::Met;

    let recommended = if !fired {
        Recommendation::None
    } else if should_recommend_fallback_b(records) {
        Recommendation::FallbackB
    } else {
        Recommendation::FallbackA
    };

    let cold_limit = EnvelopeReading {
        wall_s: Dec3::from_int(COLD_WALL_LIMIT_S),
        peak_rss_bytes: COLD_RSS_LIMIT_BYTES,
        cores: COLD_CORES_LIMIT,
    };

    let triggers = [
        TriggerEval {
            id: "effort_clock",
            state: t1_state,
            measured: effort_hours.map(TriggerValue::Dec),
            limit: TriggerValue::Int(EFFORT_LIMIT_HOURS),
            unit: "hours",
        },
        TriggerEval {
            id: "cold_check",
            state: t2_state,
            measured: cold_envelope.map(TriggerValue::Envelope),
            limit: TriggerValue::Envelope(cold_limit),
            unit: "envelope",
        },
        TriggerEval {
            id: "breakage_share",
            state: t3_state,
            measured: breakage_max.map(TriggerValue::Int),
            limit: TriggerValue::Int(BREAKAGE_MAX_ALLOWED_DAYS),
            unit: "days_in_28d",
        },
    ];

    let measured = KillMeasured {
        effort_hours,
        effort_limit_hours: EFFORT_LIMIT_HOURS,
        effort_passed_on: passed_on,
        cold_check_wall_s: cold_envelope.map(|e| e.wall_s),
        cold_check_wall_limit_s: COLD_WALL_LIMIT_S,
        cold_check_peak_rss_bytes: cold_envelope.map(|e| e.peak_rss_bytes),
        cold_check_peak_rss_limit_bytes: COLD_RSS_LIMIT_BYTES,
        cold_check_cores: cold_envelope.map(|e| e.cores),
        cold_check_cores_limit: COLD_CORES_LIMIT,
        breakage_max_28d: breakage_max,
        breakage_max_allowed_28d: BREAKAGE_MAX_ALLOWED_DAYS,
    };

    Ok(KillStatus {
        schema: EVALUATION_SCHEMA,
        ledger_hash: ledger.ledger_hash.clone(),
        state,
        fired,
        triggers,
        measured,
        recommended,
    })
}

/// Pure sliding-window maximum count over sorted day numbers in any 28-calendar-day window
/// `[d, d + 27]` (inclusive). Translation-invariant for any uniform day shift `k`.
#[must_use]
pub fn max_days_in_28d_window(sorted_days: &[i32]) -> i64 {
    if sorted_days.is_empty() {
        return 0;
    }
    let span = BREAKAGE_WINDOW_CALENDAR_DAYS - 1;
    let mut left = 0usize;
    let mut best = 0usize;
    for right in 0..sorted_days.len() {
        while sorted_days[right] - sorted_days[left] > span {
            left += 1;
        }
        let count = right - left + 1;
        if count > best {
            best = count;
        }
    }
    best as i64
}

fn should_recommend_fallback_b(records: &EvaluationRecords) -> bool {
    // Condition 1: fallback (a)'s gate INT-FSIM-18 has a failing latest record.
    let latest_18 = records
        .admissions
        .values()
        .filter(|r| r.gate == "INT-FSIM-18")
        .max_by(|a, b| a.recorded.date.cmp(&b.recorded.date));
    if latest_18.is_some_and(|r| r.status == AdmissionStatus::Fail) {
        return true;
    }

    // Condition 2: the pinned revision has a failing INT-FSIM-01 admission record on every
    // available toolchain (and no passing record at that pin).
    if !records.available_toolchains.is_empty() {
        let mut failed_tcs = BTreeSet::new();
        let mut any_pass_at_pin = false;
        for rec in records.admissions.values() {
            if rec.gate != "INT-FSIM-01" {
                continue;
            }
            if let Some(pin) = records.frankensim_pin.as_deref()
                && rec.sibling_rev.as_deref() != Some(pin)
            {
                continue;
            }
            if rec.status == AdmissionStatus::Pass {
                any_pass_at_pin = true;
            } else if rec.status == AdmissionStatus::Fail {
                failed_tcs.insert(rec.toolchain.as_str());
            }
        }
        if !any_pass_at_pin
            && records
                .available_toolchains
                .iter()
                .all(|tc| failed_tcs.contains(tc.as_str()))
        {
            return true;
        }
    }

    false
}

/// Strictly validate `ledger` against `records` (all N33a-10 rules).
pub fn validate(ledger: &KillFsimLedger, records: &EvaluationRecords) -> Result<(), KillFsimError> {
    if ledger.schema != LEDGER_SCHEMA {
        return Err(KillFsimError::new(
            "schema",
            "schema",
            format!("expected `{LEDGER_SCHEMA}`, got `{}`", ledger.schema),
        ));
    }

    // 1. Effort clock dates, monotonicity, and `passed_on` two-halves rule.
    let earliest_both_halves_date = earliest_both_halves_pass_date(records);
    if let Some(clock) = &ledger.effort_clock {
        if !clock.started.is_empty() {
            let started_day = parse_iso_date(&clock.started).ok_or_else(|| {
                KillFsimError::new(
                    "invalid-date",
                    "effort_clock.started",
                    format!("invalid ISO date `{}`", clock.started),
                )
            })?;
            let mut prev = started_day;
            for (idx, entry) in clock.entries.iter().enumerate() {
                let ctx = format!("effort_clock.entries[{idx}]");
                let day = parse_iso_date(&entry.date).ok_or_else(|| {
                    KillFsimError::new(
                        "invalid-date",
                        &ctx,
                        format!("invalid ISO date `{}`", entry.date),
                    )
                })?;
                if day < prev {
                    return Err(KillFsimError::new(
                        "non-monotone-date",
                        &ctx,
                        format!("date `{}` precedes previous entry date", entry.date),
                    ));
                }
                prev = day;
                if entry.session.trim().is_empty() {
                    return Err(KillFsimError::new("empty-field", &ctx, "empty `session`"));
                }
                if entry.note.trim().is_empty() {
                    return Err(KillFsimError::new("empty-field", &ctx, "empty `note`"));
                }
                if entry.hours.0 < 0 {
                    return Err(KillFsimError::new(
                        "invalid-hours",
                        &ctx,
                        format!("negative hours `{}`", entry.hours),
                    ));
                }
            }
        } else if !clock.entries.is_empty() || !clock.passed_on.is_empty() {
            return Err(KillFsimError::new(
                "missing-started",
                "effort_clock.started",
                "effort_clock has entries or passed_on without `started` date",
            ));
        }

        if !clock.passed_on.is_empty() {
            let Some(passed_day) = parse_iso_date(&clock.passed_on) else {
                return Err(KillFsimError::new(
                    "invalid-date",
                    "effort_clock.passed_on",
                    format!("invalid ISO date `{}`", clock.passed_on),
                ));
            };
            if let Some(started_day) = parse_iso_date(&clock.started)
                && passed_day < started_day
            {
                return Err(KillFsimError::new(
                    "non-monotone-date",
                    "effort_clock.passed_on",
                    format!(
                        "`passed_on` (`{}`) precedes `started` (`{}`)",
                        clock.passed_on, clock.started
                    ),
                ));
            }
        }

        match (&earliest_both_halves_date, clock.passed_on.is_empty()) {
            (None, false) => {
                return Err(KillFsimError::new(
                    "passed-on-without-both-halves",
                    "effort_clock.passed_on",
                    format!(
                        "`passed_on = \"{}\"` set, but no passing INT-FSIM-01 admission record holds both `cold_check_s` and `g1_fd_digest`",
                        clock.passed_on
                    ),
                ));
            }
            (Some(want_date), true) => {
                return Err(KillFsimError::new(
                    "passed-on-missing",
                    "effort_clock.passed_on",
                    format!(
                        "a valid passing INT-FSIM-01 record holding both `cold_check_s` and `g1_fd_digest` exists on `{want_date}`, so `passed_on` must equal `{want_date}`"
                    ),
                ));
            }
            (Some(want_date), false) if clock.passed_on != *want_date => {
                return Err(KillFsimError::new(
                    "passed-on-mismatch",
                    "effort_clock.passed_on",
                    format!(
                        "`passed_on` is `{}`, expected `{want_date}` from the first passing INT-FSIM-01 record holding both halves",
                        clock.passed_on
                    ),
                ));
            }
            _ => {}
        }
    }

    // 2. Cold-check rows: exact 1-to-1 correspondence with INT-FSIM-01 cold-check records.
    let expected_cold_records: BTreeMap<&str, &AdmissionRecord> = records
        .admissions
        .iter()
        .filter(|(_, rec)| is_cold_check_record(rec))
        .map(|(h, rec)| (h.as_str(), rec))
        .collect();

    let mut seen_cold = BTreeSet::new();
    for (idx, row) in ledger.cold_checks.iter().enumerate() {
        let ctx = format!("cold_check[{idx}] ({})", row.record);
        if !is_lower_hex(&row.record, 64) {
            return Err(KillFsimError::new(
                "invalid-record-hash",
                &ctx,
                format!(
                    "`record` must be 64 lowercase hex chars, got `{}`",
                    row.record
                ),
            ));
        }
        if !seen_cold.insert(row.record.as_str()) {
            return Err(KillFsimError::new(
                "duplicate-cold-check",
                &ctx,
                "duplicate cold_check row for the same admission record",
            ));
        }
        let Some(rec) = records.admissions.get(&row.record) else {
            return Err(KillFsimError::new(
                "unresolved-record",
                &ctx,
                format!(
                    "cold_check record `{}` does not resolve in admissions",
                    row.record
                ),
            ));
        };
        if !is_cold_check_record(rec) {
            return Err(KillFsimError::new(
                "non-cold-check-record",
                &ctx,
                format!(
                    "record `{}` (gate `{}`) did not measure `cold_check_s` (bedrock/first-use records must not have cold_check rows)",
                    row.record, rec.gate
                ),
            ));
        }
        if row.cores <= 0
            || row.peak_rss_bytes < 0
            || row.wall_s.0 < 0
            || row.host.trim().is_empty()
        {
            return Err(KillFsimError::new(
                "invalid-cold-check-values",
                &ctx,
                "cold_check row has invalid wall_s, peak_rss_bytes, cores, or empty host",
            ));
        }
        if !rec.host.class.is_empty() && row.host != rec.host.class {
            return Err(KillFsimError::new(
                "cold-check-value-mismatch",
                &ctx,
                format!(
                    "host `{}` differs from admission record `host.class` `{}`",
                    row.host, rec.host.class
                ),
            ));
        }
        // Verify ledger numbers agree with the admission record's measured entries.
        if let Some(m_wall) = find_measured_num(rec, "cold_check_s") {
            let rec_wall = Dec3::from_measure_num(m_wall)
                .map_err(|e| KillFsimError::new("invalid-admission-measure", &ctx, e))?;
            if row.wall_s != rec_wall {
                return Err(KillFsimError::new(
                    "cold-check-value-mismatch",
                    &ctx,
                    format!(
                        "wall_s `{}` differs from admission record `cold_check_s` `{rec_wall}`",
                        row.wall_s
                    ),
                ));
            }
        }
        if let Some(m_rss) = find_measured_num(rec, "peak_rss_bytes") {
            let rec_rss = m_rss.as_f64().round() as i64;
            if row.peak_rss_bytes != rec_rss {
                return Err(KillFsimError::new(
                    "cold-check-value-mismatch",
                    &ctx,
                    format!(
                        "peak_rss_bytes `{}` differs from admission record `{rec_rss}`",
                        row.peak_rss_bytes
                    ),
                ));
            }
        }
        if let Some(m_jobs) = find_measured_num(rec, "jobs") {
            let rec_jobs = m_jobs.as_f64().round() as i64;
            if row.cores != rec_jobs {
                return Err(KillFsimError::new(
                    "cold-check-value-mismatch",
                    &ctx,
                    format!(
                        "cores `{}` differs from admission record `jobs` `{rec_jobs}`",
                        row.cores
                    ),
                ));
            }
        }
    }
    for &expected_hash in expected_cold_records.keys() {
        if !seen_cold.contains(expected_hash) {
            return Err(KillFsimError::new(
                "missing-cold-check-row",
                expected_hash,
                format!(
                    "INT-FSIM-01 cold-check admission record `{expected_hash}` lacks a `[[cold_check]]` row in the ledger"
                ),
            ));
        }
    }

    // 3. Breakage days: weekday, valid foundation, resolvable evidence, valid check-stack classification.
    for (idx, row) in ledger.breakage_days.iter().enumerate() {
        let ctx = format!("breakage_day[{idx}] ({})", row.date);
        let day = parse_iso_date(&row.date).ok_or_else(|| {
            KillFsimError::new(
                "invalid-date",
                &ctx,
                format!("invalid ISO date `{}`", row.date),
            )
        })?;
        if !is_weekday(day) {
            return Err(KillFsimError::new(
                "weekend-breakage-day",
                &ctx,
                format!(
                    "breakage day `{}` falls on a weekend ({}); only weekdays (Mon–Fri) count as breakage days",
                    row.date,
                    weekday_name(day)
                ),
            ));
        }
        if !is_lower_hex(&row.pin_from, 40) {
            return Err(KillFsimError::new(
                "invalid-pin",
                &ctx,
                format!(
                    "`pin_from` must be 40 lowercase hex chars, got `{}`",
                    row.pin_from
                ),
            ));
        }
        if row.pin_to.trim().is_empty() {
            return Err(KillFsimError::new("invalid-pin", &ctx, "empty `pin_to`"));
        }
        if !ALLOWED_BREAKAGE_KINDS.contains(&row.kind.as_str()) {
            return Err(KillFsimError::new(
                "invalid-kind",
                &ctx,
                format!(
                    "invalid breakage kind `{}` (expected one of {:?})",
                    row.kind, ALLOWED_BREAKAGE_KINDS
                ),
            ));
        }
        let Some((fd_id, fd_name)) = records.resolve_foundation(&row.located) else {
            return Err(KillFsimError::new(
                "unknown-foundation",
                &ctx,
                format!(
                    "`located = \"{}\"` is not a foundation in franken-stack.lock",
                    row.located
                ),
            ));
        };
        if row.evidence.trim().is_empty() || !records.resolve_evidence(&row.evidence) {
            return Err(KillFsimError::new(
                "unresolved-evidence",
                &ctx,
                format!(
                    "`evidence = \"{}\"` does not resolve to an admission record or commit",
                    row.evidence
                ),
            ));
        }
        if row.cost_hours.0 < 0 {
            return Err(KillFsimError::new(
                "invalid-hours",
                &ctx,
                format!("negative `cost_hours` `{}`", row.cost_hours),
            ));
        }
        validate_check_stack_classification(&ctx, &row.classified_by, &fd_id, &fd_name, records)?;
    }

    Ok(())
}

fn is_cold_check_record(rec: &AdmissionRecord) -> bool {
    rec.gate == "INT-FSIM-01" && find_measured_num(rec, "cold_check_s").is_some()
}

fn has_both_halves(rec: &AdmissionRecord) -> bool {
    rec.gate == "INT-FSIM-01"
        && rec.status == AdmissionStatus::Pass
        && find_measured_num(rec, "cold_check_s").is_some()
        && rec
            .measured
            .iter()
            .any(|m| m.name == "g1_fd_digest" && m.value.is_some())
}

fn earliest_both_halves_pass_date(records: &EvaluationRecords) -> Option<String> {
    records
        .admissions
        .values()
        .filter(|r| has_both_halves(r))
        .min_by(|a, b| a.recorded.date.cmp(&b.recorded.date))
        .and_then(|r| extract_date_prefix(&r.recorded.date))
}

fn extract_date_prefix(ts: &str) -> Option<String> {
    let prefix = ts.get(..10)?;
    parse_iso_date(prefix).map(|_| prefix.to_owned())
}

fn find_measured_num(rec: &AdmissionRecord, name: &str) -> Option<MeasureNum> {
    rec.measured
        .iter()
        .find(|m| m.name == name)
        .and_then(|m| m.value)
}

fn validate_check_stack_classification(
    ctx: &str,
    classified_by: &str,
    fd_id: &str,
    fd_name: &str,
    records: &EvaluationRecords,
) -> Result<(), KillFsimError> {
    if !is_lower_hex(classified_by, 64) {
        return Err(KillFsimError::new(
            "missing-classification",
            ctx,
            format!(
                "`classified_by` must name a 64-hex BLAKE3 `check-stack --json` report, got `{classified_by}`"
            ),
        ));
    }
    let bytes = records
        .load_check_stack_report(classified_by)
        .map_err(|e| KillFsimError::new("missing-classification-report", ctx, e))?;
    let actual_hash = hash_blob(&bytes).to_hex();
    if actual_hash != classified_by {
        return Err(KillFsimError::new(
            "classification-hash-mismatch",
            ctx,
            format!(
                "check-stack report `{classified_by}.json` hashes to `{actual_hash}`, not `{classified_by}`"
            ),
        ));
    }
    let admitted = json::admit(&bytes, &Limits::default()).map_err(|e| {
        KillFsimError::new(
            "invalid-classification-report",
            ctx,
            format!("check-stack report is not valid JSON: {e}"),
        )
    })?;
    let root = admitted.value();
    if root.get("schema").and_then(|v| v.as_str()) != Some("frob.xtask.report/1") {
        return Err(KillFsimError::new(
            "invalid-classification-report",
            ctx,
            "check-stack report must have `schema = \"frob.xtask.report/1\"`",
        ));
    }
    if root.get("check").and_then(|v| v.as_str()) != Some("check-stack") {
        return Err(KillFsimError::new(
            "invalid-classification-report",
            ctx,
            "check-stack report must have `check = \"check-stack\"`",
        ));
    }
    let facts = root.get("facts").ok_or_else(|| {
        KillFsimError::new(
            "invalid-classification-report",
            ctx,
            "check-stack report missing `facts` block",
        )
    })?;
    if facts.get("schema").and_then(|v| v.as_str()) != Some("frob.check-stack/1") {
        return Err(KillFsimError::new(
            "invalid-classification-report",
            ctx,
            "check-stack report `facts.schema` must be `frob.check-stack/1`",
        ));
    }

    let matches_located = |s: &str| s == fd_id || s == fd_name;

    // 1. Check `facts.siblings` for an entry matching `located` with drift class != `on-pin`.
    let classified_in_siblings = facts
        .get("siblings")
        .and_then(|v| v.as_array())
        .is_some_and(|arr| {
            arr.iter().any(|item| {
                let id_match = item
                    .get("fd")
                    .and_then(|v| v.as_str())
                    .is_some_and(matches_located)
                    || item
                        .get("name")
                        .and_then(|v| v.as_str())
                        .is_some_and(matches_located);
                let drifted = item
                    .get("class")
                    .and_then(|v| v.as_str())
                    .is_some_and(|c| !c.is_empty() && c != "on-pin");
                id_match && drifted
            })
        });

    // 2. Or `findings` holds a `stack.sibling` finding whose `subject` matches `located`.
    let classified_in_findings =
        root.get("findings")
            .and_then(|v| v.as_array())
            .is_some_and(|arr| {
                arr.iter().any(|item| {
                    item.get("rule").and_then(|v| v.as_str()) == Some("stack.sibling")
                        && item
                            .get("subject")
                            .and_then(|v| v.as_str())
                            .is_some_and(matches_located)
                })
            });

    if !classified_in_siblings && !classified_in_findings {
        return Err(KillFsimError::new(
            "unclassified-attribution",
            ctx,
            format!(
                "check-stack report `{classified_by}` does not classify `{fd_name}` (`{fd_id}`) as drifted (`class != \"on-pin\"` or `stack.sibling` finding); attribution was assumed, not classified"
            ),
        ));
    }

    Ok(())
}

/// Convert a strict ISO date `YYYY-MM-DD` to days since 1970-01-01 (proleptic Gregorian).
#[must_use]
pub fn parse_iso_date(s: &str) -> Option<i32> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let y: i32 = s[0..4].parse().ok()?;
    let m: u32 = s[5..7].parse().ok()?;
    let d: u32 = s[8..10].parse().ok()?;
    if !(1..=12).contains(&m) {
        return None;
    }
    let max_d = days_in_month(y, m);
    if d < 1 || d > max_d {
        return None;
    }
    Some(days_from_civil(y, m, d))
}

/// Format a civil day count since 1970-01-01 back to `YYYY-MM-DD`.
#[must_use]
pub fn format_iso_date(days: i32) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Return true if `days` (since 1970-01-01, which was Thursday) is Monday..Friday.
#[must_use]
pub fn is_weekday(days: i32) -> bool {
    // 1970-01-01 is Thursday: (days + 3).rem_euclid(7) gives 0=Mon..4=Fri, 5=Sat, 6=Sun.
    (days + 3).rem_euclid(7) < 5
}

fn weekday_name(days: i32) -> &'static str {
    match (days + 3).rem_euclid(7) {
        0 => "Monday",
        1 => "Tuesday",
        2 => "Wednesday",
        3 => "Thursday",
        4 => "Friday",
        5 => "Saturday",
        _ => "Sunday",
    }
}

fn is_leap_year(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i32, m: u32) -> u32 {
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

/// Howard Hinnant's exact civil-to-days algorithm (days since 1970-01-01).
fn days_from_civil(y: i32, m: u32, d: u32) -> i32 {
    let y = y - i32::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u32;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i32) - 719_468
}

/// Inverse of [`days_from_civil`].
fn civil_from_days(z: i32) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i32) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i32::from(m <= 2), m, d)
}

fn is_lower_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn is_hex_range(s: &str, min_len: usize, max_len: usize) -> bool {
    (min_len..=max_len).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// CLI entrypoint for `cargo run -p frob-conformance --example kill_fsim -- evaluate [--ledger <path>] [--root <dir>]`.
///
/// Prints the canonical `frob.kill-fsim-evaluation/1` JSON object followed by
/// `evaluation: <BLAKE3>` and exits 0 for `not-run` and `evaluated` alike; exits non-zero
/// naming the offending entry if validation refuses the ledger.
pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> Result<(), u8> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        let _ = writeln!(
            stderr,
            "Usage: kill_fsim evaluate [--ledger <path>] [--root <dir>]"
        );
        return if args.is_empty() { Err(2) } else { Ok(()) };
    }
    if args[0] != "evaluate" {
        let _ = writeln!(
            stderr,
            "kill_fsim: unknown subcommand `{}` (expected `evaluate`)",
            args[0]
        );
        return Err(2);
    }

    let mut ledger_arg: Option<PathBuf> = None;
    let mut root_arg: Option<PathBuf> = None;
    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--ledger" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(stderr, "kill_fsim: --ledger requires a path");
                    return Err(2);
                };
                ledger_arg = Some(PathBuf::from(v));
            }
            "--root" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    let _ = writeln!(stderr, "kill_fsim: --root requires a path");
                    return Err(2);
                };
                root_arg = Some(PathBuf::from(v));
            }
            other => {
                let _ = writeln!(stderr, "kill_fsim: unknown argument `{other}`");
                return Err(2);
            }
        }
        i += 1;
    }

    let inferred_root = root_arg.unwrap_or_else(|| {
        if let Some(lp) = &ledger_arg {
            if let Some(found) = find_repo_ancestor(lp) {
                return found;
            }
            if let Some(parent) = lp.parent() {
                return parent.to_path_buf();
            }
        }
        frob_core::testkit::registry::root().unwrap_or_else(|_| PathBuf::from("."))
    });

    let ledger_path = ledger_arg.unwrap_or_else(|| inferred_root.join(DEFAULT_LEDGER_REL));
    let check_stack_dir = ledger_path
        .parent()
        .map(|p| p.join("check-stack"))
        .unwrap_or_else(|| inferred_root.join("docs/delivery/kill-fsim/check-stack"));

    let ledger = match KillFsimLedger::load(&ledger_path) {
        Ok(l) => l,
        Err(e) => {
            let _ = writeln!(stderr, "kill_fsim: {e}");
            return Err(3);
        }
    };
    let records = match EvaluationRecords::load_from_repo(&inferred_root, Some(check_stack_dir)) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(stderr, "kill_fsim: {e}");
            return Err(3);
        }
    };
    let status = match evaluate(&ledger, &records) {
        Ok(s) => s,
        Err(e) => {
            let _ = writeln!(stderr, "kill_fsim: {e}");
            return Err(3);
        }
    };
    let canon = match status.to_canonical_bytes() {
        Ok(b) => b,
        Err(e) => {
            let _ = writeln!(stderr, "kill_fsim: {e}");
            return Err(3);
        }
    };
    let eval_hash = hash_blob(canon.as_bytes()).to_hex();
    let _ = writeln!(stdout, "{}", canon.as_str());
    let _ = writeln!(stdout, "evaluation: {eval_hash}");
    Ok(())
}

fn find_repo_ancestor(path: &Path) -> Option<PathBuf> {
    let mut cur = path.parent();
    while let Some(dir) = cur {
        if dir.join("franken-stack.lock").is_file() || dir.join("receipts/admissions").is_dir() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

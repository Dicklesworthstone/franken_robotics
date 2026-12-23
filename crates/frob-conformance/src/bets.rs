#![deny(unsafe_code)]

//! The FrankenRobotics bet register (`N00-28`, §4, §40.5, §43.12, schema `frob.bets/1`).
//!
//! Shared as pure source between `frob-conformance` and `xtask` (`#[path]`) without
//! introducing a Cargo dependency from `xtask` on `frob-conformance` (rule L-1).
//!
//! Owns:
//! - the single authoritative register file `crates/frob-conformance/registry/bets.toml`
//!   containing the thirty-seven program bets (`BET-01`..`BET-37`) and optional later
//!   dated registrations (such as `UWM-11`'s `BET-WM-01` and `BET-WSP-01`);
//! - exact D0 rational parsing and comparison (`ExactNum`, `Comparator`);
//! - the pre-registration check `preregistered(bet, ctx)` enforcing numeric falsifier
//!   thresholds, competing arm or potency control, fallback / written consequence,
//!   method-experiment six-part completeness on `design-comparison` gates, and the
//!   dated-amendment rule (`amendment.date < measurement_date`);
//! - the pure exact verdict function `verdict(bet, gates)` and `verdict_at(bet, gates, ms)`
//!   returning `Untested`, `Held`, `Falsified`, `GateFailedShort`, or `HeldInPart`, with
//!   per-bet readings for `BET-02`, `BET-04`, `BET-12`, `BET-13`, `BET-14`, `BET-17`, and `BET-34`;
//! - decision record rendering, writing (`docs/adr/bet-<nn>-<milestone>.md`), and
//!   no-self-certification validation;
//! - the owner report (`status_report`, `run_cli`) and the single README bets table
//!   generator (`render_readme_bets_table`, `split_readme_bets_block`) shared with
//!   `cargo xtask check-generated`.
//!
//! Determinism class D0; zero `unsafe`; prints nothing outside `run_cli` (rule L-7);
//! parses TOML strictly through `frob_core::registry::toml` (`N34p2-01`).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use frob_core::canon::{self, CanonError, Canonical, Value as CanonValue};
use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Fields, Spanned, Table, Value};

use crate::tenfold::stratum::StratumId;

/// Schema identifier of `crates/frob-conformance/registry/bets.toml`.
pub const BETS_SCHEMA: &str = "frob.bets/1";

/// Repository-relative path to the authoritative bet register file.
pub const BETS_REGISTRY_PATH: &str = "crates/frob-conformance/registry/bets.toml";

/// Repository-relative path to the gate register read by the bet verdict engine.
pub const GATES_REGISTRY_PATH: &str = "registries/gates.toml";

/// Opening marker for the generated bets table block in `README.md`.
pub const README_BETS_BEGIN: &str = "<!-- bets:begin -->";

/// Closing marker for the generated bets table block in `README.md`.
pub const README_BETS_END: &str = "<!-- bets:end -->";

/// Canonical ADR directory for bet decision records (`docs/adr/bet-<nn>-<milestone>.md`).
pub const BET_DECISION_ADR_DIR: &str = "docs/adr";

/// Exact count of the base plan bets (`BET-01`..`BET-37`).
pub const BASE_BET_COUNT: usize = 37;

/// Exact three bets on which the ten-fold thesis turns.
pub const THESIS_BET_IDS: &[&str] = &["BET-13", "BET-14", "BET-17"];

/// Exact four bets with no kill gate (each carrying a written `no_kill_consequence`).
pub const NO_KILL_BET_IDS: &[&str] = &["BET-08", "BET-10", "BET-12", "BET-21"];

/// Exact seven bets decided per class, stratum, or device family (`HeldInPart`).
pub const PER_CLASS_BET_IDS: &[&str] = &[
    "BET-02", "BET-06", "BET-13", "BET-14", "BET-17", "BET-34", "BET-36",
];

/// Valid ordered milestone labels.
pub const VALID_MILESTONES: &[&str] = &["M0", "M1", "M2", "M3", "M4", "M5", "M6", "M7", "M8"];

/// Expected per-milestone due counts across `BET-01`..`BET-37` (`N40-31`, `N40-KA` R-27).
pub const EXPECTED_DUE_COUNTS: &[(&str, usize)] = &[
    ("M0", 2),
    ("M1", 3),
    ("M2", 7),
    ("M3", 20),
    ("M4", 14),
    ("M5", 3),
    ("M6", 1),
    ("M7", 2),
    ("M8", 1),
];

/// Schedule-gate threshold for `BET-12` (`1.5 * (2 + 5) = 21/2 = 10.5` weeks).
const BET12_THRESHOLD_NUM: i128 = 21;
const BET12_THRESHOLD_DEN: i128 = 2;

// ============================================================================
// Exact D0 rational numbers and comparators
// ============================================================================

/// Exact reduced rational number (`num / den`, `den > 0`, `gcd(|num|, den) == 1`)
/// for D0 threshold parsing and comparison without floating-point rounding drift.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExactNum {
    num: i128,
    den: i128,
}

impl ExactNum {
    /// Construct a reduced rational `num / den`. Returns `None` if `den == 0` or on overflow.
    #[must_use]
    pub fn new(num: i128, den: i128) -> Option<Self> {
        if den == 0 {
            return None;
        }
        let (mut n, mut d) = if den < 0 {
            (num.checked_neg()?, den.checked_neg()?)
        } else {
            (num, den)
        };
        if n == 0 {
            return Some(Self { num: 0, den: 1 });
        }
        let g = gcd_u128(n.unsigned_abs(), d.unsigned_abs());
        let g_i = i128::try_from(g).ok()?;
        n /= g_i;
        d /= g_i;
        Some(Self { num: n, den: d })
    }

    /// Exact integer constructor.
    #[must_use]
    pub const fn from_int(v: i64) -> Self {
        Self {
            num: v as i128,
            den: 1,
        }
    }

    /// Numerator in reduced form.
    #[must_use]
    pub const fn num(self) -> i128 {
        self.num
    }

    /// Strictly positive denominator in reduced form.
    #[must_use]
    pub const fn den(self) -> i128 {
        self.den
    }

    /// Parse a strict finite integer, decimal, scientific-notation, or rational string.
    ///
    /// Accepts forms like `"0"`, `"-0.02"`, `"0.25"`, `"10.5"`, `"1e-4"`, `"3e-5"`, `"19/21"`,
    /// `"1/3"`. Rejects empty strings, prose (`"about 0.25"`), `NaN`, `inf`, and zero denominators.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let s = raw.trim();
        if s.is_empty() {
            return Err("empty numeric literal".to_owned());
        }
        if let Some((lhs, rhs)) = s.split_once('/') {
            if rhs.contains('/') {
                return Err(format!("invalid rational `{raw}`: multiple `/`"));
            }
            let a = Self::parse_decimal(lhs.trim())?;
            let b = Self::parse_decimal(rhs.trim())?;
            if b.num == 0 {
                return Err(format!("invalid rational `{raw}`: zero denominator"));
            }
            let num = a
                .num
                .checked_mul(b.den)
                .ok_or_else(|| format!("numeric overflow in `{raw}`"))?;
            let den = a
                .den
                .checked_mul(b.num)
                .ok_or_else(|| format!("numeric overflow in `{raw}`"))?;
            return Self::new(num, den).ok_or_else(|| format!("numeric overflow in `{raw}`"));
        }
        Self::parse_decimal(s)
    }

    fn parse_decimal(raw: &str) -> Result<Self, String> {
        if raw.is_empty() {
            return Err("empty numeric token".to_owned());
        }
        let lower = raw.to_ascii_lowercase();
        if lower == "nan"
            || lower == "inf"
            || lower == "+inf"
            || lower == "-inf"
            || lower == "infinity"
        {
            return Err(format!("non-finite numeric token `{raw}`"));
        }
        let (mantissa_str, exp_val): (&str, i32) = if let Some(pos) = raw.find(['e', 'E']) {
            let m = &raw[..pos];
            let e_raw = &raw[pos + 1..];
            if e_raw.is_empty() {
                return Err(format!("missing exponent in `{raw}`"));
            }
            let e_bytes = e_raw.as_bytes();
            let start = usize::from(matches!(e_bytes[0], b'+' | b'-'));
            if start == e_bytes.len() || !e_bytes[start..].iter().all(u8::is_ascii_digit) {
                return Err(format!("invalid exponent in `{raw}`"));
            }
            let e: i32 = e_raw
                .parse()
                .map_err(|_| format!("exponent out of range in `{raw}`"))?;
            if !(-18..=18).contains(&e) {
                return Err(format!("exponent `{e}` exceeds D0 exact range in `{raw}`"));
            }
            (m, e)
        } else {
            (raw, 0)
        };

        let bytes = mantissa_str.as_bytes();
        if bytes.is_empty() {
            return Err(format!("missing mantissa in `{raw}`"));
        }
        let (neg, body) = match bytes[0] {
            b'-' => (true, &mantissa_str[1..]),
            b'+' => (false, &mantissa_str[1..]),
            _ => (false, mantissa_str),
        };
        if body.is_empty() {
            return Err(format!("invalid numeric token `{raw}`"));
        }

        let (int_part, frac_part) = match body.split_once('.') {
            Some((a, b)) => {
                if b.contains('.') {
                    return Err(format!("multiple decimal points in `{raw}`"));
                }
                (a, b)
            }
            None => (body, ""),
        };
        if (int_part.is_empty() && frac_part.is_empty())
            || !int_part.bytes().all(|b| b.is_ascii_digit())
            || !frac_part.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(format!("non-numeric token `{raw}`"));
        }

        let mut digits = String::with_capacity(int_part.len() + frac_part.len());
        digits.push_str(int_part);
        digits.push_str(frac_part);
        let trimmed = digits.trim_start_matches('0');
        if trimmed.is_empty() {
            return Ok(Self { num: 0, den: 1 });
        }
        let abs_val: i128 = trimmed
            .parse()
            .map_err(|_| format!("integer overflow in `{raw}`"))?;
        let signed = if neg {
            abs_val
                .checked_neg()
                .ok_or_else(|| format!("sign overflow in `{raw}`"))?
        } else {
            abs_val
        };

        let frac_len = i32::try_from(frac_part.len())
            .map_err(|_| format!("fractional part too long in `{raw}`"))?;
        let total_exp = exp_val - frac_len;
        if total_exp >= 0 {
            let pow =
                pow10_i128(u32::try_from(total_exp).map_err(|_| format!("overflow `{raw}`"))?)
                    .ok_or_else(|| format!("power-of-10 overflow in `{raw}`"))?;
            let num = signed
                .checked_mul(pow)
                .ok_or_else(|| format!("numeric overflow in `{raw}`"))?;
            Self::new(num, 1).ok_or_else(|| format!("numeric overflow in `{raw}`"))
        } else {
            let pow =
                pow10_i128(u32::try_from(-total_exp).map_err(|_| format!("overflow `{raw}`"))?)
                    .ok_or_else(|| format!("power-of-10 overflow in `{raw}`"))?;
            Self::new(signed, pow).ok_or_else(|| format!("numeric overflow in `{raw}`"))
        }
    }

    /// Exact rational subtraction `self - rhs`.
    #[must_use]
    pub fn checked_sub(self, rhs: Self) -> Option<Self> {
        let a = self.num.checked_mul(rhs.den)?;
        let b = rhs.num.checked_mul(self.den)?;
        let num = a.checked_sub(b)?;
        let den = self.den.checked_mul(rhs.den)?;
        Self::new(num, den)
    }
}

impl Ord for ExactNum {
    fn cmp(&self, other: &Self) -> Ordering {
        if let (Some(lhs), Some(rhs)) = (
            self.num.checked_mul(other.den),
            other.num.checked_mul(self.den),
        ) {
            lhs.cmp(&rhs)
        } else {
            let lf = (self.num as f64) / (self.den as f64);
            let rf = (other.num as f64) / (other.den as f64);
            lf.total_cmp(&rf)
        }
    }
}

impl PartialOrd for ExactNum {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for ExactNum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == 1 {
            write!(f, "{}", self.num)
        } else {
            write!(f, "{}/{}", self.num, self.den)
        }
    }
}

const fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

fn pow10_i128(exp: u32) -> Option<i128> {
    if exp > 38 {
        return None;
    }
    10_i128.checked_pow(exp)
}

/// Closed comparison operators for falsifier clauses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Comparator {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

impl Comparator {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Eq => "==",
            Self::Ne => "!=",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim() {
            "<" => Ok(Self::Lt),
            "<=" => Ok(Self::Le),
            ">" => Ok(Self::Gt),
            ">=" => Ok(Self::Ge),
            "==" => Ok(Self::Eq),
            "!=" => Ok(Self::Ne),
            other => Err(format!(
                "unknown comparator `{other}` (expected one of: <, <=, >, >=, ==, !=)"
            )),
        }
    }

    /// Evaluate `measured <op> threshold` exactly.
    #[must_use]
    pub fn eval(self, measured: ExactNum, threshold: ExactNum) -> bool {
        match self {
            Self::Lt => measured < threshold,
            Self::Le => measured <= threshold,
            Self::Gt => measured > threshold,
            Self::Ge => measured >= threshold,
            Self::Eq => measured == threshold,
            Self::Ne => measured != threshold,
        }
    }
}

impl fmt::Display for Comparator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// ============================================================================
// Helpers: milestones, base bet IDs, ISO dates, no-self-certification
// ============================================================================

/// Convert milestone token `"M0"`..`"M8"` to ordinal `0..=8`.
#[must_use]
pub fn milestone_ord(ms: &str) -> Option<u8> {
    match ms.trim() {
        "M0" => Some(0),
        "M1" => Some(1),
        "M2" => Some(2),
        "M3" => Some(3),
        "M4" => Some(4),
        "M5" => Some(5),
        "M6" => Some(6),
        "M7" => Some(7),
        "M8" => Some(8),
        _ => None,
    }
}

/// True iff `id` is one of the thirty-seven base plan bet identifiers `BET-01`..`BET-37`.
#[must_use]
pub fn is_base_bet_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("BET-") else {
        return false;
    };
    if rest.len() != 2 || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    matches!(rest.parse::<u32>(), Ok(1..=37))
}

/// Validate strict ISO date `YYYY-MM-DD` (exact lexicographical ordering).
#[must_use]
pub fn is_valid_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let y_ok = b[0..4].iter().all(u8::is_ascii_digit);
    let m_ok = b[5..7].iter().all(u8::is_ascii_digit);
    let d_ok = b[8..10].iter().all(u8::is_ascii_digit);
    if !(y_ok && m_ok && d_ok) {
        return false;
    }
    let m: u32 = s[5..7].parse().unwrap_or(0);
    let d: u32 = s[8..10].parse().unwrap_or(0);
    (1..=12).contains(&m) && (1..=31).contains(&d)
}

/// True iff `session` is a member of the comma-separated `implemented_by` session set
/// (mirrors `register::validate::is_session_implementer` for no-self-certification).
#[must_use]
pub fn is_session_implementer(session: &str, implemented_by: &str) -> bool {
    let session = session.trim();
    if session.is_empty() {
        return false;
    }
    let id = session.strip_prefix("session:").unwrap_or(session);
    implemented_by
        .split(',')
        .map(str::trim)
        .any(|member| !member.is_empty() && member.strip_prefix("session:").unwrap_or(member) == id)
}

/// Canonical decision-record path `docs/adr/bet-<nn>-<milestone_lower>.md`.
#[must_use]
pub fn canonical_bet_adr_path(bet_id: &str, milestone: &str) -> String {
    let slug = bet_id.to_ascii_lowercase();
    let ms = milestone.to_ascii_lowercase();
    format!("{BET_DECISION_ADR_DIR}/{slug}-{ms}.md")
}

// ============================================================================
// Bet register data model (`frob.bets/1`)
// ============================================================================

/// Errors loading or structurally validating `crates/frob-conformance/registry/bets.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BetLoadError {
    Io(String),
    Toml(String),
    Schema { context: String, message: String },
    EmptyFallback { bet_id: String },
}

impl fmt::Display for BetLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "bets I/O error: {msg}"),
            Self::Toml(msg) => write!(f, "bets TOML error: {msg}"),
            Self::Schema { context, message } => {
                write!(f, "bets schema error ({context}): {message}")
            }
            Self::EmptyFallback { bet_id } => {
                write!(
                    f,
                    "bet `{bet_id}` has empty fallback text (every bet must name a fallback)"
                )
            }
        }
    }
}

impl std::error::Error for BetLoadError {}

/// One falsifier clause of a bet (`[[bet.falsifier]]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FalsifierClause {
    pub id: String,
    pub quantity: String,
    pub comparator: Comparator,
    /// Raw threshold string (validated numeric by `preregistered`).
    pub threshold: String,
    /// Optional stricter gate threshold (e.g. `0.70` on `GATE-PHYLUM-03` vs `0.50` falsifier).
    pub gate_threshold: Option<String>,
    pub unit: String,
    pub source: String,
    pub description: String,
    /// A whole-bet clause is evaluated once after all classes, starting at this milestone.
    pub whole_bet_due: Option<String>,
    /// Independent check of the measuring procedure, never a source of measurements.
    pub validity_gate: Option<String>,
}

/// Fallback declaration on a `[[bet]]` row (`fallback = { text = "...", kill_gate = "..." }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BetFallback {
    pub text: String,
    pub kill_gate: String,
}

/// Dated amendment to a bet's falsifier threshold (`[[bet.amendment]]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThresholdAmendment {
    pub date: String,
    pub clause_id: String,
    /// Absent only on an explicitly added clause.
    pub old_threshold: Option<String>,
    pub new_threshold: String,
    pub reason: String,
    /// Optional explicit measurement date governed by this amendment.
    pub measurement_date: Option<String>,
}

/// One `[[bet]]` row of `crates/frob-conformance/registry/bets.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BetRow {
    pub id: String,
    pub name: String,
    pub statement: String,
    pub tier: String,
    pub thesis: bool,
    pub per_class: bool,
    pub classes: Vec<String>,
    pub arms: Vec<String>,
    pub potency_controls: Vec<String>,
    pub fallback: BetFallback,
    pub no_kill_consequence: String,
    pub deciding_gates: Vec<String>,
    pub kill_gates: Vec<String>,
    pub milestones: Vec<String>,
    pub rolling: bool,
    pub hypotheses: Vec<String>,
    pub status: String,
    pub decision_record: String,
    pub preregistered_date: String,
    pub dated_registration: Option<String>,
    pub registration_bead: Option<String>,
    pub falsifier: Vec<FalsifierClause>,
    pub amendments: Vec<ThresholdAmendment>,
}

impl BetRow {
    /// True iff this row belongs to the thirty-seven base plan bets `BET-01`..`BET-37`.
    #[must_use]
    pub fn is_base_plan_bet(&self) -> bool {
        self.dated_registration.is_none() && is_base_bet_id(&self.id)
    }

    /// Next milestone at which this bet is read at or after `current_milestone`.
    #[must_use]
    pub fn next_milestone_from(&self, current_milestone: &str) -> String {
        let cur_ord = milestone_ord(current_milestone).unwrap_or(0);
        if self.rolling {
            if cur_ord == 0 {
                return "M0 (then rolling)".to_owned();
            }
            return format!("{current_milestone} (rolling)");
        }
        let mut sorted: Vec<(u8, &str)> = self
            .milestones
            .iter()
            .filter_map(|m| milestone_ord(m).map(|o| (o, m.as_str())))
            .collect();
        sorted.sort_by_key(|&(o, _)| o);
        for (o, m) in &sorted {
            if *o >= cur_ord {
                return (*m).to_owned();
            }
        }
        sorted
            .last()
            .map(|(_, m)| (*m).to_owned())
            .unwrap_or_else(|| "—".to_owned())
    }

    /// Fallback or written consequence text for display.
    #[must_use]
    pub fn fallback_summary(&self) -> &str {
        if !self.fallback.text.trim().is_empty() {
            self.fallback.text.trim()
        } else {
            self.no_kill_consequence.trim()
        }
    }
}

/// Loaded bet register (`frob.bets/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BetRegister {
    pub schema: String,
    pub bets: Vec<BetRow>,
}

impl BetRegister {
    /// Load and validate `crates/frob-conformance/registry/bets.toml` from disk.
    pub fn from_path(path: &Path) -> Result<Self, BetLoadError> {
        let bytes = fs::read(path)
            .map_err(|e| BetLoadError::Io(format!("cannot read `{}`: {e}", path.display())))?;
        Self::from_bytes(&bytes)
    }

    /// Parse and structurally validate `bets.toml` bytes using `frob_core::registry::toml`.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, BetLoadError> {
        let root = toml::parse(bytes).map_err(|e| BetLoadError::Toml(e.to_string()))?;
        let mut top = Fields::new(root, "bets.toml");
        let schema = match top.require_str("schema") {
            Ok(s) => s,
            Err(e) => return Err(BetLoadError::Toml(e.to_string())),
        };
        let bet_items = match top.opt_array("bet") {
            Ok(items) => items.unwrap_or_default(),
            Err(e) => return Err(BetLoadError::Toml(e.to_string())),
        };
        if let Err(e) = top.finish() {
            return Err(BetLoadError::Toml(e.to_string()));
        }

        if schema != BETS_SCHEMA {
            return Err(BetLoadError::Schema {
                context: "bets.toml".to_owned(),
                message: format!("expected schema `{BETS_SCHEMA}`, found `{schema}`"),
            });
        }

        let mut bets = Vec::with_capacity(bet_items.len());
        let mut seen_ids = BTreeSet::new();
        for (idx, item) in bet_items.into_iter().enumerate() {
            let ctx = format!("bet[{idx}]");
            let Value::Table(tbl) = item.value else {
                return Err(BetLoadError::Schema {
                    context: ctx,
                    message: "expected table for [[bet]] entry".to_owned(),
                });
            };
            let row = parse_bet_row(tbl, &ctx)?;
            if !seen_ids.insert(row.id.clone()) {
                return Err(BetLoadError::Schema {
                    context: row.id.clone(),
                    message: format!("duplicate bet id `{}`", row.id),
                });
            }
            bets.push(row);
        }

        Ok(Self { schema, bets })
    }

    /// Return all bets in file order (including any post-plan dated registrations).
    #[must_use]
    pub fn all_bets(&self) -> &[BetRow] {
        &self.bets
    }

    /// Return strictly the thirty-seven base plan bets (`BET-01`..`BET-37`), excluding later
    /// dated registrations such as `UWM-11`'s `BET-WM-01` and `BET-WSP-01`.
    #[must_use]
    pub fn base_37_bets(&self) -> Vec<&BetRow> {
        self.bets.iter().filter(|b| b.is_base_plan_bet()).collect()
    }

    /// Look up a bet by identifier.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&BetRow> {
        self.bets.iter().find(|b| b.id == id)
    }

    /// Return base bets whose `milestones` list contains `milestone`.
    #[must_use]
    pub fn due_at(&self, milestone: &str) -> Vec<&BetRow> {
        self.base_37_bets()
            .into_iter()
            .filter(|b| b.milestones.iter().any(|m| m == milestone))
            .collect()
    }

    /// Return due bets at `milestone`, additionally including rolling bets (e.g. `BET-04`)
    /// at later milestones while `rolling_open` is true.
    #[must_use]
    pub fn due_at_with_rolling(&self, milestone: &str, rolling_open: bool) -> Vec<&BetRow> {
        let cur = milestone_ord(milestone).unwrap_or(0);
        self.base_37_bets()
            .into_iter()
            .filter(|b| {
                b.milestones.iter().any(|m| m == milestone)
                    || (rolling_open
                        && b.rolling
                        && b.milestones
                            .iter()
                            .filter_map(|m| milestone_ord(m))
                            .min()
                            .is_some_and(|first| cur >= first))
            })
            .collect()
    }

    /// Generated reverse index mapping every deciding gate and kill gate ID to the sorted list
    /// of bet IDs whose rows name it (consumed by `N40-31`).
    #[must_use]
    pub fn reverse_index(&self) -> BTreeMap<String, Vec<String>> {
        let mut map: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for b in &self.bets {
            for g in &b.deciding_gates {
                map.entry(g.clone()).or_default().insert(b.id.clone());
            }
            for k in &b.kill_gates {
                map.entry(k.clone()).or_default().insert(b.id.clone());
            }
        }
        map.into_iter()
            .map(|(k, v)| (k, v.into_iter().collect()))
            .collect()
    }

    /// Deterministic BLAKE3 content digest (`b3:<64-hex>`) of canonical register JSON.
    pub fn canonical_digest(&self) -> Result<String, CanonError> {
        let bytes = canon::to_canonical(self)?;
        Ok(format!("b3:{}", hash_blob(bytes.as_bytes()).to_hex()))
    }
}

fn parse_str_array(
    items: Vec<Spanned<Value>>,
    field: &str,
    ctx: &str,
) -> Result<Vec<String>, BetLoadError> {
    let mut out = Vec::with_capacity(items.len());
    for (i, sp) in items.into_iter().enumerate() {
        match sp.value {
            Value::Str(s) => out.push(s),
            other => {
                return Err(BetLoadError::Schema {
                    context: format!("{ctx}.{field}[{i}]"),
                    message: format!("expected string, found {}", other.type_name()),
                });
            }
        }
    }
    Ok(out)
}

fn parse_bet_row(tbl: Table, fallback_ctx: &str) -> Result<BetRow, BetLoadError> {
    let mut f = Fields::new(tbl, fallback_ctx);

    let id = f
        .require_str("id")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let name = f
        .require_str("name")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let statement = f
        .require_str("statement")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let tier = f
        .require_str("tier")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let thesis = f
        .opt_bool("thesis")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or(false);
    let per_class = f
        .opt_bool("per_class")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or(false);
    let classes_raw = f
        .opt_array("classes")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or_default();
    let arms_raw = f
        .opt_array("arms")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or_default();
    let controls_raw = f
        .opt_array("potency_controls")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or_default();
    let fallback_tbl = f
        .require_table("fallback")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let no_kill_consequence = f
        .opt_str("no_kill_consequence")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or_default();
    let deciding_raw = f
        .require_array("deciding_gates")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let kill_raw = f
        .opt_array("kill_gates")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or_default();
    let milestones_raw = f
        .require_array("milestones")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let rolling = f
        .opt_bool("rolling")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or(false);
    let hyp_raw = f
        .opt_array("hypotheses")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or_default();
    let status = f
        .opt_str("status")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or_else(|| "untested".to_owned());
    let decision_record = f
        .opt_str("decision_record")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or_default();
    let preregistered_date = f
        .opt_str("preregistered_date")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or_default();
    let dated_registration = f
        .opt_str("dated_registration")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let registration_bead = f
        .opt_str("registration_bead")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let falsifier_raw = f
        .opt_array("falsifier")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or_default();
    let amendments_raw = f
        .opt_array("amendment")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or_default();

    f.finish().map_err(|e| BetLoadError::Toml(e.to_string()))?;

    if id.trim().is_empty() {
        return Err(BetLoadError::Schema {
            context: fallback_ctx.to_owned(),
            message: "empty bet `id`".to_owned(),
        });
    }
    let ctx = id.as_str();
    if name.trim().is_empty() {
        return Err(BetLoadError::Schema {
            context: ctx.to_owned(),
            message: "empty bet `name`".to_owned(),
        });
    }
    if statement.trim().is_empty() {
        return Err(BetLoadError::Schema {
            context: ctx.to_owned(),
            message: "empty bet `statement`".to_owned(),
        });
    }
    if !matches!(
        tier.as_str(),
        "Solid" | "Frontier" | "Solid+Frontier" | "Moonshot"
    ) {
        return Err(BetLoadError::Schema {
            context: ctx.to_owned(),
            message: format!(
                "invalid tier `{tier}` (expected Solid, Frontier, Solid+Frontier, or Moonshot)"
            ),
        });
    }
    if !matches!(
        status.as_str(),
        "untested" | "held" | "held-in-part" | "falsified" | "gate-failed-short"
    ) {
        return Err(BetLoadError::Schema {
            context: ctx.to_owned(),
            message: format!("invalid status `{status}`"),
        });
    }

    // Parse fallback inline table cleanly (always finishing Fields).
    let fallback = parse_fallback(fallback_tbl, ctx)?;
    if fallback.text.trim().is_empty() {
        return Err(BetLoadError::EmptyFallback { bet_id: id.clone() });
    }

    let classes = parse_str_array(classes_raw, "classes", ctx)?;
    let arms = parse_str_array(arms_raw, "arms", ctx)?;
    let potency_controls = parse_str_array(controls_raw, "potency_controls", ctx)?;
    let deciding_gates = parse_str_array(deciding_raw, "deciding_gates", ctx)?;
    let kill_gates = parse_str_array(kill_raw, "kill_gates", ctx)?;
    let milestones = parse_str_array(milestones_raw, "milestones", ctx)?;
    let hypotheses = parse_str_array(hyp_raw, "hypotheses", ctx)?;

    if deciding_gates.is_empty() {
        return Err(BetLoadError::Schema {
            context: ctx.to_owned(),
            message: "bet must name at least one deciding gate".to_owned(),
        });
    }
    let tournament = matches!(ctx, "BET-13" | "BET-14");
    if tournament
        || deciding_gates
            .iter()
            .all(|g| g.starts_with("GATE-TENFOLD-"))
    {
        let mut strata = BTreeSet::new();
        for class in &classes {
            let Some(stratum) = StratumId::from_name(class) else {
                return Err(BetLoadError::Schema {
                    context: ctx.to_owned(),
                    message: format!(
                        "unknown ten-fold class `{class}` (known strata: {})",
                        StratumId::ALL.map(StratumId::as_str).join(", ")
                    ),
                });
            };
            if !strata.insert(stratum) {
                return Err(BetLoadError::Schema {
                    context: ctx.to_owned(),
                    message: format!("duplicate ten-fold stratum `{class}`"),
                });
            }
        }
        if tournament && (!per_class || strata.len() != StratumId::ALL.len()) {
            return Err(BetLoadError::Schema {
                context: ctx.to_owned(),
                message: format!(
                    "expected one class per registered stratum ({})",
                    StratumId::ALL.map(StratumId::as_str).join(", ")
                ),
            });
        }
    }
    if milestones.is_empty() {
        return Err(BetLoadError::Schema {
            context: ctx.to_owned(),
            message: "bet must name at least one milestone".to_owned(),
        });
    }
    for m in &milestones {
        if milestone_ord(m).is_none() {
            return Err(BetLoadError::Schema {
                context: ctx.to_owned(),
                message: format!("invalid milestone `{m}`"),
            });
        }
    }

    let mut falsifier = Vec::with_capacity(falsifier_raw.len());
    for (i, sp) in falsifier_raw.into_iter().enumerate() {
        let cctx = format!("{ctx}.falsifier[{i}]");
        let Value::Table(ctbl) = sp.value else {
            return Err(BetLoadError::Schema {
                context: cctx,
                message: "expected table for [[bet.falsifier]]".to_owned(),
            });
        };
        let clause = parse_falsifier_clause(ctbl, &cctx)?;
        if !deciding_gates.contains(&clause.source) {
            return Err(BetLoadError::Schema {
                context: cctx,
                message: format!(
                    "clause `{}` reads `{}`, which is not a deciding gate of {ctx}",
                    clause.id, clause.source
                ),
            });
        }
        if let Some(due) = &clause.whole_bet_due
            && (ctx != "BET-13"
                || clause.quantity != "tenfold_confirmed_strata_count"
                || !milestones.contains(due)
                || clause.validity_gate.is_some())
        {
            return Err(BetLoadError::Schema {
                context: cctx,
                message: format!(
                    "unsupported whole-bet clause `{}` at {due}",
                    clause.quantity
                ),
            });
        }
        falsifier.push(clause);
    }

    let mut amendments = Vec::with_capacity(amendments_raw.len());
    for (i, sp) in amendments_raw.into_iter().enumerate() {
        let actx = format!("{ctx}.amendment[{i}]");
        let Value::Table(atbl) = sp.value else {
            return Err(BetLoadError::Schema {
                context: actx,
                message: "expected table for [[bet.amendment]]".to_owned(),
            });
        };
        amendments.push(parse_amendment(atbl, &actx)?);
    }

    Ok(BetRow {
        id,
        name,
        statement,
        tier,
        thesis,
        per_class,
        classes,
        arms,
        potency_controls,
        fallback,
        no_kill_consequence,
        deciding_gates,
        kill_gates,
        milestones,
        rolling,
        hypotheses,
        status,
        decision_record,
        preregistered_date,
        dated_registration,
        registration_bead,
        falsifier,
        amendments,
    })
}

fn parse_fallback(tbl: Table, ctx: &str) -> Result<BetFallback, BetLoadError> {
    let fctx = format!("{ctx}.fallback");
    let mut f = Fields::new(tbl, &fctx);
    let text = f
        .require_str("text")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let kill_gate = f
        .opt_str("kill_gate")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or_default();
    f.finish().map_err(|e| BetLoadError::Toml(e.to_string()))?;
    Ok(BetFallback { text, kill_gate })
}

fn parse_falsifier_clause(tbl: Table, ctx: &str) -> Result<FalsifierClause, BetLoadError> {
    let mut f = Fields::new(tbl, ctx);
    let id = f
        .require_str("id")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let quantity = f
        .require_str("quantity")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let cmp_raw = f
        .require_str("comparator")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let threshold = match f.take("threshold") {
        Some(sp) => match sp.value {
            Value::Str(s) => s,
            Value::Int(n) => n.to_string(),
            other => {
                return Err(f.fail(BetLoadError::Toml(format!(
                    "{ctx}: expected string or integer for `threshold`, found {}",
                    other.type_name()
                ))));
            }
        },
        None => {
            return Err(f.fail(BetLoadError::Toml(format!(
                "{ctx}: missing required key `threshold`"
            ))));
        }
    };
    let gate_threshold = match f.take("gate_threshold") {
        Some(sp) => match sp.value {
            Value::Str(s) => Some(s),
            Value::Int(n) => Some(n.to_string()),
            other => {
                return Err(f.fail(BetLoadError::Toml(format!(
                    "{ctx}: expected string or integer for `gate_threshold`, found {}",
                    other.type_name()
                ))));
            }
        },
        None => None,
    };
    let unit = f
        .require_str("unit")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let source = f
        .require_str("source")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let description = f
        .opt_str("description")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or_default();
    let scope = f
        .opt_str("scope")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let due = f
        .opt_str("due")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let validity_gate = f
        .opt_str("validity_gate")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    f.finish().map_err(|e| BetLoadError::Toml(e.to_string()))?;

    let whole_bet_due = match (scope.as_deref(), due) {
        (None, None) => None,
        (Some("bet"), Some(m)) if milestone_ord(&m).is_some() => Some(m),
        (scope, due) => {
            return Err(BetLoadError::Schema {
                context: ctx.to_owned(),
                message: format!("invalid clause scope {scope:?} or due milestone {due:?}"),
            });
        }
    };
    let comparator = Comparator::parse(&cmp_raw).map_err(|message| BetLoadError::Schema {
        context: ctx.to_owned(),
        message,
    })?;

    Ok(FalsifierClause {
        id,
        quantity,
        comparator,
        threshold,
        gate_threshold,
        unit,
        source,
        description,
        whole_bet_due,
        validity_gate,
    })
}

fn parse_amendment(tbl: Table, ctx: &str) -> Result<ThresholdAmendment, BetLoadError> {
    let mut f = Fields::new(tbl, ctx);
    let date = f
        .require_str("date")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let clause_id = f
        .require_str("clause_id")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let added = f
        .opt_bool("added")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?
        .unwrap_or(false);
    let old_threshold = if added {
        None
    } else {
        Some(
            f.require_str("old_threshold")
                .map_err(|e| BetLoadError::Toml(e.to_string()))?,
        )
    };
    let new_threshold = f
        .require_str("new_threshold")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let reason = f
        .require_str("reason")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    let measurement_date = f
        .opt_str("measurement_date")
        .map_err(|e| BetLoadError::Toml(e.to_string()))?;
    f.finish().map_err(|e| BetLoadError::Toml(e.to_string()))?;

    Ok(ThresholdAmendment {
        date,
        clause_id,
        old_threshold,
        new_threshold,
        reason,
        measurement_date,
    })
}

// ============================================================================
// Pre-registration check (`preregistered`)
// ============================================================================

/// The six required parts of a method experiment for `design-comparison` deciding gates (`N38a-07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MethodExperimentParts {
    pub hypothesis_and_metrics: bool,
    pub competing_arms: bool,
    pub potency_controls: bool,
    pub stopping_and_analysis: bool,
    pub compute_budget: bool,
    pub frozen_fixtures: bool,
}

impl MethodExperimentParts {
    /// All six parts registered.
    #[must_use]
    pub const fn complete() -> Self {
        Self {
            hypothesis_and_metrics: true,
            competing_arms: true,
            potency_controls: true,
            stopping_and_analysis: true,
            compute_budget: true,
            frozen_fixtures: true,
        }
    }

    /// Names of any missing parts (empty iff all six are present).
    #[must_use]
    pub fn missing_parts(self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if !self.hypothesis_and_metrics {
            out.push("hypothesis_and_metrics");
        }
        if !self.competing_arms {
            out.push("competing_arms");
        }
        if !self.potency_controls {
            out.push("potency_controls");
        }
        if !self.stopping_and_analysis {
            out.push("stopping_and_analysis");
        }
        if !self.compute_budget {
            out.push("compute_budget");
        }
        if !self.frozen_fixtures {
            out.push("frozen_fixtures");
        }
        out
    }
}

/// Optional external registry context supplied to `preregistered`.
#[derive(Debug, Clone, Default)]
pub struct PreregContext {
    /// When `Some`, verifies every kill gate named by the bet exists in the kill-gate ledger.
    pub kill_ledger_ids: Option<BTreeSet<String>>,
    /// Gate claim kinds (`gate_id -> "design-comparison" | ...`) for method-experiment checks.
    pub gate_claims: BTreeMap<String, String>,
    /// Registered six-part method experiments keyed by deciding gate ID.
    pub method_experiments: BTreeMap<String, MethodExperimentParts>,
    /// When true, every deciding gate with claim `"design-comparison"` must have all 6 parts registered.
    pub require_method_experiments: bool,
    /// Earliest recorded measurement ISO date per gate ID (`gate_id -> "YYYY-MM-DD"`).
    pub measurement_dates: BTreeMap<String, String>,
}

/// Kind of pre-registration violation returned by `preregistered`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissingKind {
    EmptyFalsifierList,
    NonNumericThreshold,
    MissingClauseSource,
    MissingClauseUnit,
    NoArmOrControl,
    MissingFallback,
    MissingNoKillConsequence,
    UnexpectedNoKillConsequence,
    UnknownKillGate,
    IncompleteMethodExperiment,
    InvalidAmendmentDate,
    AmendmentAfterMeasurement,
    NonNumericAmendmentThreshold,
}

/// One pre-registration failure item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreregMissing {
    pub kind: MissingKind,
    pub field: String,
    pub detail: String,
}

impl fmt::Display for PreregMissing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} ({}): {}", self.kind, self.field, self.detail)
    }
}

/// Receipt emitted when a bet passes `preregistered`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreregReceipt {
    pub bet_id: String,
    pub digest: String,
    pub date: String,
}

/// Run the pre-registration check on `bet` before its first deciding gate is measured (`N00-28` §2).
///
/// Checks:
/// 1. Every falsifier clause has a valid exact numeric threshold, unit, and non-empty source.
/// 2. At least one competing arm or one potency control is registered.
/// 3. Fallback text is non-empty; kill gates resolve in the kill-gate ledger (when provided);
///    bets with no kill gate carry a non-empty `no_kill_consequence` (and kill-gated bets carry none).
/// 4. When `ctx.require_method_experiments` is set, every deciding gate with claim kind
///    `design-comparison` has all six parts of its method experiment registered.
/// 5. Every threshold amendment has a valid ISO date strictly earlier (`<`) than the
///    measurement date it governs.
pub fn preregistered(
    bet: &BetRow,
    ctx: &PreregContext,
) -> Result<PreregReceipt, Vec<PreregMissing>> {
    let mut missing = Vec::new();

    if bet.falsifier.is_empty() {
        missing.push(PreregMissing {
            kind: MissingKind::EmptyFalsifierList,
            field: "falsifier".to_owned(),
            detail: format!("bet `{}` has no falsifier clauses", bet.id),
        });
    }

    let mut clause_sources: BTreeMap<&str, &str> = BTreeMap::new();
    for cl in &bet.falsifier {
        clause_sources.insert(cl.id.as_str(), cl.source.as_str());
        if let Err(err) = ExactNum::parse(&cl.threshold) {
            missing.push(PreregMissing {
                kind: MissingKind::NonNumericThreshold,
                field: format!("falsifier.{}.threshold", cl.id),
                detail: format!(
                    "clause `{}` threshold `{}` is not numeric: {err}",
                    cl.id, cl.threshold
                ),
            });
        }
        if let Some(gt) = &cl.gate_threshold
            && let Err(err) = ExactNum::parse(gt)
        {
            missing.push(PreregMissing {
                kind: MissingKind::NonNumericThreshold,
                field: format!("falsifier.{}.gate_threshold", cl.id),
                detail: format!(
                    "clause `{}` gate_threshold `{gt}` is not numeric: {err}",
                    cl.id
                ),
            });
        }
        if cl.source.trim().is_empty() {
            missing.push(PreregMissing {
                kind: MissingKind::MissingClauseSource,
                field: format!("falsifier.{}.source", cl.id),
                detail: format!("clause `{}` has empty source gate/record", cl.id),
            });
        }
        if cl.unit.trim().is_empty() {
            missing.push(PreregMissing {
                kind: MissingKind::MissingClauseUnit,
                field: format!("falsifier.{}.unit", cl.id),
                detail: format!("clause `{}` has empty unit", cl.id),
            });
        }
    }

    let has_arm = bet.arms.iter().any(|a| !a.trim().is_empty());
    let has_ctrl = bet.potency_controls.iter().any(|c| !c.trim().is_empty());
    if !has_arm && !has_ctrl {
        missing.push(PreregMissing {
            kind: MissingKind::NoArmOrControl,
            field: "arms/potency_controls".to_owned(),
            detail: format!(
                "bet `{}` registers neither a competing arm nor a potency control",
                bet.id
            ),
        });
    }

    if bet.fallback.text.trim().is_empty() {
        missing.push(PreregMissing {
            kind: MissingKind::MissingFallback,
            field: "fallback.text".to_owned(),
            detail: format!("bet `{}` has empty fallback text", bet.id),
        });
    }

    if bet.kill_gates.is_empty() {
        if bet.no_kill_consequence.trim().is_empty() {
            missing.push(PreregMissing {
                kind: MissingKind::MissingNoKillConsequence,
                field: "no_kill_consequence".to_owned(),
                detail: format!(
                    "bet `{}` has no kill gate and must carry a non-empty `no_kill_consequence`",
                    bet.id
                ),
            });
        }
    } else {
        if !bet.no_kill_consequence.trim().is_empty() {
            missing.push(PreregMissing {
                kind: MissingKind::UnexpectedNoKillConsequence,
                field: "no_kill_consequence".to_owned(),
                detail: format!(
                    "bet `{}` has kill gate(s) {:?} and must keep `no_kill_consequence` empty",
                    bet.id, bet.kill_gates
                ),
            });
        }
        if let Some(ledger) = &ctx.kill_ledger_ids {
            for kg in &bet.kill_gates {
                if !ledger.contains(kg) {
                    missing.push(PreregMissing {
                        kind: MissingKind::UnknownKillGate,
                        field: format!("kill_gates.{kg}"),
                        detail: format!("kill gate `{kg}` is absent from the kill-gate ledger"),
                    });
                }
            }
            if !bet.fallback.kill_gate.is_empty() && !ledger.contains(&bet.fallback.kill_gate) {
                missing.push(PreregMissing {
                    kind: MissingKind::UnknownKillGate,
                    field: "fallback.kill_gate".to_owned(),
                    detail: format!(
                        "fallback kill gate `{}` is absent from the kill-gate ledger",
                        bet.fallback.kill_gate
                    ),
                });
            }
        }
    }

    if ctx.require_method_experiments {
        for gate_id in &bet.deciding_gates {
            if ctx.gate_claims.get(gate_id).map(String::as_str) == Some("design-comparison") {
                match ctx.method_experiments.get(gate_id) {
                    None => missing.push(PreregMissing {
                        kind: MissingKind::IncompleteMethodExperiment,
                        field: format!("method_experiment.{gate_id}"),
                        detail: format!(
                            "design-comparison deciding gate `{gate_id}` has no registered 6-part method experiment"
                        ),
                    }),
                    Some(parts) => {
                        let absent = parts.missing_parts();
                        if !absent.is_empty() {
                            missing.push(PreregMissing {
                                kind: MissingKind::IncompleteMethodExperiment,
                                field: format!("method_experiment.{gate_id}"),
                                detail: format!(
                                    "design-comparison gate `{gate_id}` missing method-experiment part(s): {}",
                                    absent.join(", ")
                                ),
                            });
                        }
                    }
                }
            }
        }
    }

    for (idx, am) in bet.amendments.iter().enumerate() {
        if !is_valid_iso_date(&am.date) {
            missing.push(PreregMissing {
                kind: MissingKind::InvalidAmendmentDate,
                field: format!("amendment[{idx}].date"),
                detail: format!("invalid ISO amendment date `{}`", am.date),
            });
        }
        if let Some(old) = &am.old_threshold
            && let Err(err) = ExactNum::parse(old)
        {
            missing.push(PreregMissing {
                kind: MissingKind::NonNumericAmendmentThreshold,
                field: format!("amendment[{idx}].old_threshold"),
                detail: format!("non-numeric old_threshold `{old}`: {err}"),
            });
        }
        if let Err(err) = ExactNum::parse(&am.new_threshold) {
            missing.push(PreregMissing {
                kind: MissingKind::NonNumericAmendmentThreshold,
                field: format!("amendment[{idx}].new_threshold"),
                detail: format!("non-numeric new_threshold `{}`: {err}", am.new_threshold),
            });
        }
        let mdate = am.measurement_date.as_deref().or_else(|| {
            clause_sources
                .get(am.clause_id.as_str())
                .and_then(|src| ctx.measurement_dates.get(*src).map(String::as_str))
        });
        if let Some(md) = mdate {
            if !is_valid_iso_date(md) {
                missing.push(PreregMissing {
                    kind: MissingKind::InvalidAmendmentDate,
                    field: format!("amendment[{idx}].measurement_date"),
                    detail: format!("invalid ISO measurement date `{md}`"),
                });
            } else if is_valid_iso_date(&am.date) && am.date.as_str() >= md {
                missing.push(PreregMissing {
                    kind: MissingKind::AmendmentAfterMeasurement,
                    field: format!("amendment[{idx}].date"),
                    detail: format!(
                        "threshold amendment on `{}` for clause `{}` is on or after measurement date `{md}`",
                        am.date, am.clause_id
                    ),
                });
            }
        }
    }

    if !missing.is_empty() {
        return Err(missing);
    }

    let canon_bytes = canon::to_canonical(bet).map_err(|e| {
        vec![PreregMissing {
            kind: MissingKind::EmptyFalsifierList,
            field: "canonical".to_owned(),
            detail: e.to_string(),
        }]
    })?;
    let digest = format!("b3:{}", hash_blob(canon_bytes.as_bytes()).to_hex());
    let date = if bet.preregistered_date.is_empty() {
        "unrecorded".to_owned()
    } else {
        bet.preregistered_date.clone()
    };

    Ok(PreregReceipt {
        bet_id: bet.id.clone(),
        digest,
        date,
    })
}

// ============================================================================
// Gate register snapshot & observations (for `verdict`)
// ============================================================================

/// Closed seven-variant status of a deciding gate or part (`frob.gates/1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GateStatus {
    NotRun,
    Pass,
    Fail,
    Killed,
    Blocked,
    NoClaim,
    Superseded,
}

impl GateStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotRun => "not-run",
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Killed => "killed",
            Self::Blocked => "blocked",
            Self::NoClaim => "no-claim",
            Self::Superseded => "superseded",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim() {
            "not-run" | "not run" | "open" => Ok(Self::NotRun),
            "pass" => Ok(Self::Pass),
            "fail" => Ok(Self::Fail),
            "killed" | "killed: fallback adopted" => Ok(Self::Killed),
            "blocked" => Ok(Self::Blocked),
            "no-claim" => Ok(Self::NoClaim),
            "superseded" => Ok(Self::Superseded),
            other => Err(format!("unknown gate status `{other}`")),
        }
    }
}

impl fmt::Display for GateStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Ten-fold stratum verdict token for `BET-13` readings (`GATE-TENFOLD-06`, `-07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TenfoldStratumVerdict {
    TenFold,
    Measured,
    Withdrawn,
}

impl TenfoldStratumVerdict {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TenFold => "ten-fold",
            Self::Measured => "measured",
            Self::Withdrawn => "withdrawn",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "ten-fold" => Some(Self::TenFold),
            "measured" => Some(Self::Measured),
            "withdrawn" => Some(Self::Withdrawn),
            _ => None,
        }
    }
}

/// Three-branch schedule gate reading for `BET-12` (`GATE-PROG-SCHEDULE`, `N40-11`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleReading {
    /// Total elapsed weeks `T` from M0 start to M1 candidate exit.
    pub elapsed_weeks: String,
    /// Qualifying blocked weeks `B_q` caused by missing sibling primitives with no interim posture.
    pub qualifying_blocked_weeks: String,
    /// Non-qualifying blocked weeks `B_n`.
    pub non_qualifying_blocked_weeks: String,
    /// Summary of recorded slip causes (used on branch 3).
    pub slip_causes: String,
}

/// Per-class / per-stratum / per-device-family observation on a deciding gate.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClassObservation {
    pub status: Option<GateStatus>,
    pub controls_caught: Option<bool>,
    pub measured_values: BTreeMap<String, String>,
    pub tenfold_verdict: Option<TenfoldStratumVerdict>,
    /// True for `BET-14` strata where engine advantage over the ablation arm is not established.
    pub advantage_not_established: bool,
    /// Per-class kill gates fired specifically for this class (e.g. `KILL-D1` for `metal`).
    pub fired_kill_gates: Vec<String>,
}

/// One measured part on a deciding gate row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatePartRecord {
    pub milestone: String,
    pub status: GateStatus,
    pub measured: String,
    pub recorded_date: String,
    pub recorded_session: String,
    pub implemented_by: String,
    /// Explicit same-run control catch flag (`Some(false)` invalidates a `pass`).
    pub controls_caught: Option<bool>,
    /// Structured numeric measurements keyed by falsifier `quantity` name.
    pub measured_values: BTreeMap<String, String>,
    pub tenfold_verdict: Option<TenfoldStratumVerdict>,
    pub advantage_not_established: bool,
    pub schedule: Option<ScheduleReading>,
    pub class_observations: BTreeMap<String, ClassObservation>,
    /// A receipt reference without its class table is different from a
    /// published table in which every stratum was skipped (N40-16, step 6).
    pub class_report_pending: bool,
}

impl Default for GatePartRecord {
    fn default() -> Self {
        Self {
            milestone: "M0".to_owned(),
            status: GateStatus::NotRun,
            measured: String::new(),
            recorded_date: String::new(),
            recorded_session: String::new(),
            implemented_by: String::new(),
            controls_caught: None,
            measured_values: BTreeMap::new(),
            tenfold_verdict: None,
            advantage_not_established: false,
            schedule: None,
            class_observations: BTreeMap::new(),
            class_report_pending: false,
        }
    }
}

/// Non-kill gate row viewed by the bet verdict engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateRecord {
    pub id: String,
    pub claim: String,
    pub threshold: String,
    pub milestone: String,
    pub needs: String,
    pub controls: Vec<String>,
    pub parts: Vec<GatePartRecord>,
}

impl GateRecord {
    /// Latest due part at `current_milestone` (or latest part overall if `None`).
    #[must_use]
    pub fn latest_part(&self, current_milestone: Option<&str>) -> Option<&GatePartRecord> {
        let cap = current_milestone.and_then(milestone_ord);
        let mut best: Option<(u8, &GatePartRecord)> = None;
        for p in &self.parts {
            let ord = milestone_ord(&p.milestone).unwrap_or(0);
            if let Some(c) = cap
                && ord > c
            {
                continue;
            }
            if best.is_none_or(|(bo, _)| ord >= bo) {
                best = Some((ord, p));
            }
        }
        best.map(|(_, p)| p)
    }

    /// Derived status at `current_milestone` (`NotRun` when no part exists).
    #[must_use]
    pub fn status_at(&self, current_milestone: Option<&str>) -> GateStatus {
        self.latest_part(current_milestone)
            .map_or(GateStatus::NotRun, |p| p.status)
    }

    /// True iff `part` satisfies the caught-control rule (a gate marked `pass` with `controls = []`
    /// or `controls_caught == Some(false)` NEVER counts as `pass`, except the pure accounting
    /// schedule gate `GATE-PROG-SCHEDULE`).
    #[must_use]
    pub fn part_has_caught_control(&self, part: &GatePartRecord) -> bool {
        if self.id == "GATE-PROG-SCHEDULE" {
            return part.controls_caught != Some(false);
        }
        if self.controls.is_empty() {
            return false;
        }
        part.controls_caught != Some(false)
    }
}

/// Kill-gate row viewed by the bet verdict engine (`kind = "kill"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillRecord {
    pub id: String,
    pub trigger: String,
    pub fallback: String,
    pub milestone: String,
    /// True iff a kill decision has status `killed` / outcome `fired` globally.
    pub fired: bool,
    /// Per-scope fired outcomes (e.g. `"metal"` for `KILL-D1`, `"wheeled"` for `KILL-TENFOLD-SPEED`).
    pub fired_scopes: BTreeSet<String>,
}

/// Errors loading `registries/gates.toml` for bet verdict evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateSnapshotError {
    Io(String),
    Toml(String),
    InvalidStatus { gate_id: String, detail: String },
}

impl fmt::Display for GateSnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "gates I/O error: {msg}"),
            Self::Toml(msg) => write!(f, "gates TOML error: {msg}"),
            Self::InvalidStatus { gate_id, detail } => {
                write!(f, "invalid gate row `{gate_id}`: {detail}")
            }
        }
    }
}

impl std::error::Error for GateSnapshotError {}

/// Complete snapshot of deciding gates and kill gates from `registries/gates.toml` (or synthetic tests).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GateSnapshot {
    pub gates: BTreeMap<String, GateRecord>,
    pub kills: BTreeMap<String, KillRecord>,
}

impl GateSnapshot {
    /// Load `registries/gates.toml` from disk.
    pub fn from_path(path: &Path) -> Result<Self, GateSnapshotError> {
        let bytes = fs::read(path)
            .map_err(|e| GateSnapshotError::Io(format!("cannot read `{}`: {e}", path.display())))?;
        Self::from_bytes(&bytes)
    }

    /// Parse `registries/gates.toml` (`frob.gates/1`) strictly via `frob_core::registry::toml`.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, GateSnapshotError> {
        let root = toml::parse(bytes).map_err(|e| GateSnapshotError::Toml(e.to_string()))?;
        let schema = root.get("schema").and_then(Value::as_str).unwrap_or("");
        if schema != "frob.gates/1" {
            return Err(GateSnapshotError::Toml(format!(
                "expected schema `frob.gates/1`, found `{schema}`"
            )));
        }

        let mut snap = Self::default();
        let Some(items) = root.get("gate").and_then(Value::as_array) else {
            return Ok(snap);
        };

        for (idx, sp) in items.iter().enumerate() {
            let Some(row) = sp.value.as_table() else {
                return Err(GateSnapshotError::Toml(format!(
                    "gate[{idx}]: expected table"
                )));
            };
            let id = row
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    GateSnapshotError::Toml(format!("gate[{idx}]: missing non-empty `id`"))
                })?
                .to_owned();
            let kind = row.get("kind").and_then(Value::as_str).unwrap_or("");
            let is_kill = kind == "kill" || id.starts_with("KILL-");

            if is_kill {
                let trigger = row
                    .get("trigger")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let fallback = row
                    .get("fallback")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let milestone = row
                    .get("milestone")
                    .or_else(|| row.get("decided"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let (mut fired, mut fired_scopes) = (false, BTreeSet::new());
                if let Some(st) = row.get("status").and_then(Value::as_str)
                    && matches!(st, "killed" | "fired" | "killed: fallback adopted")
                {
                    fired = true;
                }
                if let Some(dec_val) = row.get("decision") {
                    extract_kill_decision_state(dec_val, &mut fired, &mut fired_scopes);
                }
                snap.kills.insert(
                    id.clone(),
                    KillRecord {
                        id,
                        trigger,
                        fallback,
                        milestone,
                        fired,
                        fired_scopes,
                    },
                );
                continue;
            }

            let claim = row
                .get("claim")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let threshold = row
                .get("threshold")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let milestone = row
                .get("milestone")
                .and_then(Value::as_str)
                .unwrap_or("M0")
                .to_owned();
            let needs = row
                .get("needs")
                .and_then(Value::as_str)
                .unwrap_or("simulator")
                .to_owned();
            let controls = row
                .get("controls")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.value.as_str().map(ToOwned::to_owned))
                        .collect()
                })
                .unwrap_or_default();

            let mut parts = Vec::new();
            if let Some(part_arr) = row.get("part").and_then(Value::as_array) {
                for psp in part_arr {
                    let Some(ptbl) = psp.value.as_table() else {
                        continue;
                    };
                    let p = parse_gate_part(ptbl, &id, &milestone)?;
                    parts.push(p);
                }
            }
            snap.gates.insert(
                id.clone(),
                GateRecord {
                    id,
                    claim,
                    threshold,
                    milestone,
                    needs,
                    controls,
                    parts,
                },
            );
        }

        Ok(snap)
    }

    /// Return all kill-gate identifiers present in this snapshot.
    #[must_use]
    pub fn kill_ids(&self) -> BTreeSet<String> {
        self.kills.keys().cloned().collect()
    }

    /// Build a `PreregContext` populated from this gate snapshot.
    #[must_use]
    pub fn to_prereg_context(&self) -> PreregContext {
        let mut gate_claims = BTreeMap::new();
        let mut measurement_dates = BTreeMap::new();
        for (id, g) in &self.gates {
            if !g.claim.is_empty() {
                gate_claims.insert(id.clone(), g.claim.clone());
            }
            for p in &g.parts {
                if !p.recorded_date.is_empty() {
                    measurement_dates
                        .entry(id.clone())
                        .and_modify(|cur: &mut String| {
                            if p.recorded_date < *cur {
                                *cur = p.recorded_date.clone();
                            }
                        })
                        .or_insert_with(|| p.recorded_date.clone());
                }
            }
        }
        PreregContext {
            kill_ledger_ids: Some(self.kill_ids()),
            gate_claims,
            method_experiments: BTreeMap::new(),
            require_method_experiments: false,
            measurement_dates,
        }
    }
}

fn extract_kill_decision_state(val: &Value, fired: &mut bool, scopes: &mut BTreeSet<String>) {
    let apply_table = |t: &Table, fired: &mut bool, scopes: &mut BTreeSet<String>| {
        let outcome = t
            .get("outcome")
            .or_else(|| t.get("status"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if matches!(outcome, "fired" | "killed" | "killed: fallback adopted") {
            if let Some(scope) = t
                .get("scope")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                let norm = scope
                    .split_once(':')
                    .map_or(scope, |(_, tail)| tail)
                    .to_owned();
                scopes.insert(norm);
                scopes.insert(scope.to_owned());
            } else {
                *fired = true;
            }
        }
    };
    match val {
        Value::Table(t) => apply_table(t, fired, scopes),
        Value::Array(arr) => {
            for item in arr {
                if let Value::Table(t) = &item.value {
                    apply_table(t, fired, scopes);
                }
            }
        }
        _ => {}
    }
}

fn parse_gate_part(
    ptbl: &Table,
    gate_id: &str,
    default_milestone: &str,
) -> Result<GatePartRecord, GateSnapshotError> {
    let milestone = ptbl
        .get("milestone")
        .and_then(Value::as_str)
        .unwrap_or(default_milestone)
        .to_owned();
    let status_raw = ptbl
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("not-run");
    let status =
        GateStatus::parse(status_raw).map_err(|detail| GateSnapshotError::InvalidStatus {
            gate_id: gate_id.to_owned(),
            detail,
        })?;
    let measured = ptbl
        .get("measured")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if status == GateStatus::Pass && measured.trim().is_empty() {
        return Err(GateSnapshotError::InvalidStatus {
            gate_id: gate_id.to_owned(),
            detail: "status `pass` requires a non-empty `measured` value".to_owned(),
        });
    }
    let (mut recorded_date, mut recorded_session, mut implemented_by) =
        (String::new(), String::new(), String::new());
    if let Some(rec) = ptbl.get("recorded").and_then(Value::as_table) {
        recorded_date = rec
            .get("date")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        recorded_session = rec
            .get("session")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        implemented_by = rec
            .get("implemented_by")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
    }
    let controls_caught = ptbl.get("controls_caught").and_then(Value::as_bool);
    let mut measured_values = BTreeMap::new();
    if let Some(mvt) = ptbl.get("measured_values").and_then(Value::as_table) {
        for (k, sp) in mvt.iter() {
            match &sp.value {
                Value::Str(s) => {
                    measured_values.insert(k.clone(), s.clone());
                }
                Value::Int(n) => {
                    measured_values.insert(k.clone(), n.to_string());
                }
                _ => {}
            }
        }
    }
    // Also parse key=value tokens embedded in `measured` (e.g. "metal_throughput_ratio_vs_4090=0.22").
    for tok in measured.split([',', ';', ' ']) {
        if let Some((k, v)) = tok.split_once('=') {
            let k = k.trim();
            let v = v.trim();
            if !k.is_empty() && !v.is_empty() && ExactNum::parse(v).is_ok() {
                measured_values
                    .entry(k.to_owned())
                    .or_insert_with(|| v.to_owned());
            }
        }
    }

    let tenfold_verdict = ptbl
        .get("tenfold_verdict")
        .and_then(Value::as_str)
        .and_then(TenfoldStratumVerdict::parse);
    let advantage_not_established = ptbl
        .get("advantage_not_established")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let schedule = ptbl
        .get("schedule")
        .and_then(Value::as_table)
        .and_then(|st| {
            let t = st.get("elapsed_weeks").and_then(Value::as_str)?;
            let bq = st.get("qualifying_blocked_weeks").and_then(Value::as_str)?;
            let bn = st
                .get("non_qualifying_blocked_weeks")
                .and_then(Value::as_str)
                .unwrap_or("0");
            let causes = st.get("slip_causes").and_then(Value::as_str).unwrap_or("");
            Some(ScheduleReading {
                elapsed_weeks: t.to_owned(),
                qualifying_blocked_weeks: bq.to_owned(),
                non_qualifying_blocked_weeks: bn.to_owned(),
                slip_causes: causes.to_owned(),
            })
        });

    let mut class_observations = BTreeMap::new();
    if let Some(ct) = ptbl.get("classes").and_then(Value::as_table) {
        for (cname, csp) in ct.iter() {
            if let Value::Table(obs_tbl) = &csp.value {
                let mut obs = ClassObservation::default();
                if let Some(st) = obs_tbl.get("status").and_then(Value::as_str) {
                    obs.status = Some(GateStatus::parse(st).map_err(|detail| {
                        GateSnapshotError::InvalidStatus {
                            gate_id: gate_id.to_owned(),
                            detail: format!("class `{cname}`: {detail}"),
                        }
                    })?);
                }
                obs.controls_caught = obs_tbl.get("controls_caught").and_then(Value::as_bool);
                obs.tenfold_verdict = obs_tbl
                    .get("tenfold_verdict")
                    .and_then(Value::as_str)
                    .and_then(TenfoldStratumVerdict::parse);
                obs.advantage_not_established = obs_tbl
                    .get("advantage_not_established")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if let Some(fk) = obs_tbl.get("fired_kill_gates").and_then(Value::as_array) {
                    for x in fk {
                        if let Some(s) = x.value.as_str() {
                            obs.fired_kill_gates.push(s.to_owned());
                        }
                    }
                }
                if let Some(mv) = obs_tbl.get("measured_values").and_then(Value::as_table) {
                    for (k, vsp) in mv.iter() {
                        match &vsp.value {
                            Value::Str(s) => {
                                obs.measured_values.insert(k.clone(), s.clone());
                            }
                            Value::Int(n) => {
                                obs.measured_values.insert(k.clone(), n.to_string());
                            }
                            _ => {}
                        }
                    }
                }
                class_observations.insert(cname.clone(), obs);
            }
        }
    }

    Ok(GatePartRecord {
        milestone,
        status,
        measured,
        recorded_date,
        recorded_session,
        implemented_by,
        controls_caught,
        measured_values,
        tenfold_verdict,
        advantage_not_established,
        schedule,
        class_observations,
        class_report_pending: ptbl.get("classes").is_none()
            && ptbl
                .get("receipt")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty()),
    })
}

// ============================================================================
// Pure exact verdict function (`verdict`, `verdict_at`)
// ============================================================================

/// One falsifier clause that evaluated true on measured gate data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiredClause {
    pub clause_id: String,
    pub quantity: String,
    pub comparator: Comparator,
    pub measured: String,
    pub threshold: String,
    pub unit: String,
    pub source: String,
    /// Kept separate so the measured count remains an exact numeric string.
    pub unrun_classes: Vec<String>,
}

impl FalsifierClause {
    fn fired(&self, measured: String) -> FiredClause {
        FiredClause {
            clause_id: self.id.clone(),
            quantity: self.quantity.clone(),
            comparator: self.comparator,
            measured,
            threshold: self.threshold.clone(),
            unit: self.unit.clone(),
            source: self.source.clone(),
            unrun_classes: Vec::new(),
        }
    }
}

/// One deciding gate that failed short of the bet's falsifier (`GateFailedShort`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedShortGate {
    pub gate_id: String,
    pub measured: String,
    pub gate_threshold: String,
    pub falsifier_threshold: String,
    pub unit: String,
}

/// Pure exact verdict of a bet from recorded gate evidence (`N00-28` §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Untested {
        reason: String,
    },
    Held {
        through: String,
    },
    Falsified {
        clauses: Vec<FiredClause>,
        kill_gates: Vec<String>,
        fallback_in_force: String,
    },
    GateFailedShort {
        gates: Vec<FailedShortGate>,
    },
    HeldInPart {
        classes: BTreeMap<String, Verdict>,
    },
}

impl Verdict {
    /// Machine-readable kind tag for JSON reports and summary tallies.
    #[must_use]
    pub const fn kind_str(&self) -> &'static str {
        match self {
            Self::Untested { .. } => "untested",
            Self::Held { .. } => "held",
            Self::Falsified { .. } => "falsified",
            Self::GateFailedShort { .. } => "gate-failed-short",
            Self::HeldInPart { .. } => "held-in-part",
        }
    }

    /// True iff this verdict is `Held` (or `HeldInPart` with at least one `Held` class and none falsified/failed-short).
    #[must_use]
    pub fn is_held(&self) -> bool {
        match self {
            Self::Held { .. } => true,
            Self::HeldInPart { classes } => {
                !classes.is_empty()
                    && classes.values().any(Self::is_held)
                    && !classes.values().any(Self::is_falsified)
            }
            _ => false,
        }
    }

    /// True iff this verdict is `Falsified` (or `HeldInPart` with any falsified class).
    #[must_use]
    pub fn is_falsified(&self) -> bool {
        match self {
            Self::Falsified { .. } => true,
            Self::HeldInPart { classes } => classes.values().any(Self::is_falsified),
            _ => false,
        }
    }

    /// Canonical human-readable printed form required by `N00-28`.
    #[must_use]
    pub fn display_string(&self) -> String {
        match self {
            Self::Untested { reason } => {
                let r = reason.trim();
                if r.is_empty() {
                    "Untested".to_owned()
                } else {
                    format!("Untested: {r}")
                }
            }
            Self::Held { through } => {
                if through.trim().is_empty() {
                    "Held".to_owned()
                } else {
                    format!("Held (through {through})")
                }
            }
            Self::Falsified {
                clauses,
                kill_gates,
                fallback_in_force,
            } => {
                let mut triggers = Vec::new();
                for c in clauses {
                    triggers.push(format!(
                        "clause {} ({}={} {} {} {})",
                        c.clause_id, c.quantity, c.measured, c.comparator, c.threshold, c.unit
                    ));
                    if !c.unrun_classes.is_empty() {
                        triggers.push(format!("not run: {}", c.unrun_classes.join(", ")));
                    }
                }
                for kg in kill_gates {
                    triggers.push(format!("{kg} fired"));
                }
                if triggers.is_empty() {
                    format!("Falsified (fallback: {fallback_in_force})")
                } else {
                    format!(
                        "Falsified [{}] (fallback: {fallback_in_force})",
                        triggers.join("; ")
                    )
                }
            }
            Self::GateFailedShort { gates } => {
                if gates.is_empty() {
                    "open: gate failed short of the falsifier".to_owned()
                } else {
                    let details: Vec<String> = gates
                        .iter()
                        .map(|g| {
                            format!(
                                "{} measured {} (gate threshold {}, falsifier {})",
                                g.gate_id, g.measured, g.gate_threshold, g.falsifier_threshold
                            )
                        })
                        .collect();
                    format!(
                        "open: gate failed short of the falsifier ({})",
                        details.join("; ")
                    )
                }
            }
            Self::HeldInPart { classes } => {
                let parts: Vec<String> = classes
                    .iter()
                    .map(|(k, v)| format!("{k}: {}", v.display_string()))
                    .collect();
                format!("HeldInPart ({})", parts.join("; "))
            }
        }
    }
}

/// Capability display name: once a bet is `Falsified`, the capability is printed under its
/// fallback's own name (`N00-28` AC5).
#[must_use]
pub fn capability_display_name(bet: &BetRow, verdict: &Verdict) -> String {
    match verdict {
        Verdict::Falsified {
            fallback_in_force, ..
        } => {
            let fb = if fallback_in_force.trim().is_empty() {
                bet.fallback_summary()
            } else {
                fallback_in_force.trim()
            };
            format!("{fb} [fallback for {}]", bet.id)
        }
        _ => bet.name.clone(),
    }
}

/// Pure exact verdict of `bet` against all deciding gates recorded in `gates`.
#[must_use]
pub fn verdict(bet: &BetRow, gates: &GateSnapshot) -> Verdict {
    verdict_at(bet, gates, None)
}

/// Pure exact verdict of `bet` against deciding gates due at or before `current_milestone`
/// (or all deciding gates of `bet` when `current_milestone` is `None`).
#[must_use]
pub fn verdict_at(bet: &BetRow, gates: &GateSnapshot, current_milestone: Option<&str>) -> Verdict {
    // 1. Collect per-class keys if this is a per-class / per-stratum / per-device-family bet
    //    and class-level observations or per-scope kill firings are present.
    if bet.per_class {
        let mut class_names = BTreeSet::new();
        for gid in &bet.deciding_gates {
            if let Some(g) = gates.gates.get(gid)
                && let Some(p) = g.latest_part(current_milestone)
            {
                for cname in p.class_observations.keys() {
                    class_names.insert(cname.clone());
                }
            }
        }
        for kid in &bet.kill_gates {
            if let Some(k) = gates.kills.get(kid) {
                for sc in &k.fired_scopes {
                    // Only treat bare class tokens (not prefixed `backend:metal`) as display keys
                    // if the bare token is also present or no `:` exists.
                    if !sc.contains(':') {
                        class_names.insert(sc.clone());
                    }
                }
            }
        }
        if matches!(bet.id.as_str(), "BET-13" | "BET-14") {
            class_names.retain(|name| bet.classes.contains(name));
        }
        let mut classes = BTreeMap::new();
        for name in class_names {
            let reading = evaluate_single(bet, gates, current_milestone, Some(&name));
            classes.insert(name, reading);
        }
        if let Some(v) = tournament_verdict(bet, gates, current_milestone, &mut classes) {
            return v;
        }
        if !classes.is_empty() {
            return Verdict::HeldInPart { classes };
        }
    }

    evaluate_single(bet, gates, current_milestone, None)
}

/// Read the whole-bet clause once, from the final tournament. Neither a pilot
/// result nor a reporter-supplied aggregate can confirm a sealed stratum.
fn tournament_verdict(
    bet: &BetRow,
    gates: &GateSnapshot,
    current_milestone: Option<&str>,
    classes: &mut BTreeMap<String, Verdict>,
) -> Option<Verdict> {
    let clause = bet.falsifier.iter().find(|cl| cl.whole_bet_due.is_some())?;
    let due = clause.whole_bet_due.as_deref()?;
    if current_milestone.is_some_and(|m| milestone_ord(m) < milestone_ord(due)) {
        return None;
    }
    let result = gates.gates.get(&clause.source).and_then(|gate| {
        let part = gate.latest_part(Some(due))?;
        (part.milestone == due
            && !part.class_report_pending
            && matches!(part.status, GateStatus::Pass | GateStatus::Fail))
        .then_some((gate, part))
    });
    let Some((gate, part)) = result else {
        // An unrun tournament cannot overturn an independent withdrawal or kill.
        return (current_milestone.is_some()
            && !classes.values().any(Verdict::is_falsified)
            && !bet
                .kill_gates
                .iter()
                .any(|k| gates.kills.get(k).is_some_and(|k| k.fired)))
        .then(|| Verdict::Untested {
            reason: format!("{} has no class report at {due}", clause.source),
        });
    };
    let mut confirmed = 0_i64;
    let mut unrun = Vec::new();
    for name in &bet.classes {
        let observation = part.class_observations.get(name).filter(|obs| {
            matches!(
                obs.status.unwrap_or(part.status),
                GateStatus::Pass | GateStatus::Fail
            )
        });
        let Some(obs) = observation else {
            unrun.push(name.clone());
            if !classes.get(name).is_some_and(Verdict::is_falsified) {
                classes.insert(
                    name.clone(),
                    Verdict::Untested {
                        reason: format!("not run at {}", clause.source),
                    },
                );
            }
            continue;
        };
        if obs.tenfold_verdict == Some(TenfoldStratumVerdict::TenFold)
            && obs.status.unwrap_or(part.status) == GateStatus::Pass
            && obs.controls_caught != Some(false)
            && gate.part_has_caught_control(part)
            && !is_session_implementer(&part.recorded_session, &part.implemented_by)
        {
            confirmed += 1;
        }
    }
    let threshold = ExactNum::parse(&clause.threshold).ok()?;
    if !clause
        .comparator
        .eval(ExactNum::from_int(confirmed), threshold)
    {
        return None;
    }
    let mut fired = clause.fired(confirmed.to_string());
    fired.unrun_classes = unrun;
    Some(Verdict::Falsified {
        clauses: vec![fired],
        kill_gates: bet
            .kill_gates
            .iter()
            .filter(|id| gates.kills.get(*id).is_some_and(|k| k.fired))
            .cloned()
            .collect(),
        fallback_in_force: bet.fallback_summary().to_owned(),
    })
}

fn passed_with_control(gates: &GateSnapshot, id: &str, at: Option<&str>) -> bool {
    gates.gates.get(id).is_some_and(|gate| {
        gate.latest_part(at).is_some_and(|p| {
            p.status == GateStatus::Pass
                && gate.part_has_caught_control(p)
                && !is_session_implementer(&p.recorded_session, &p.implemented_by)
        })
    })
}

fn evaluate_single(
    bet: &BetRow,
    gates: &GateSnapshot,
    current_milestone: Option<&str>,
    class_filter: Option<&str>,
) -> Verdict {
    // A. Check BET-12 schedule gate three-branch reading (`GATE-PROG-SCHEDULE`).
    if bet.id == "BET-12"
        && let Some(g) = gates.gates.get("GATE-PROG-SCHEDULE")
        && let Some(p) = g.latest_part(current_milestone)
        && let Some(sched) = &p.schedule
    {
        return evaluate_bet12_schedule(bet, g, p, sched);
    }

    // B. Check kill gates fired (globally or for this specific class).
    let mut fired_kills = Vec::new();
    let mut kill_fallback: Option<String> = None;
    for kid in &bet.kill_gates {
        if let Some(k) = gates.kills.get(kid) {
            let class_fired = class_filter.is_some_and(|c| k.fired_scopes.contains(c));
            if k.fired || class_fired {
                fired_kills.push(kid.clone());
                if kill_fallback.is_none() && !k.fallback.trim().is_empty() {
                    kill_fallback = Some(k.fallback.clone());
                }
            }
        }
    }
    if let Some(cname) = class_filter {
        for gid in &bet.deciding_gates {
            if let Some(g) = gates.gates.get(gid)
                && let Some(p) = g.latest_part(current_milestone)
                && let Some(obs) = p.class_observations.get(cname)
            {
                for fk in &obs.fired_kill_gates {
                    if !fired_kills.contains(fk) {
                        fired_kills.push(fk.clone());
                    }
                    if kill_fallback.is_none()
                        && let Some(k) = gates.kills.get(fk)
                        && !k.fallback.trim().is_empty()
                    {
                        kill_fallback = Some(k.fallback.clone());
                    }
                }
            }
        }
    }

    // C. Collect measured values across due deciding gates (and class observation when scoped).
    let mut measured_by_gate_and_qty: BTreeMap<(&str, &str), String> = BTreeMap::new();
    let mut measured_by_qty: BTreeMap<&str, String> = BTreeMap::new();
    let mut tenfold_verdict: Option<TenfoldStratumVerdict> = None;
    let mut advantage_not_established = false;
    let mut unverified = None;

    for gid in &bet.deciding_gates {
        let Some(g) = gates.gates.get(gid) else {
            continue;
        };
        let Some(p) = g.latest_part(current_milestone) else {
            continue;
        };
        if matches!(bet.id.as_str(), "BET-13" | "BET-14" | "BET-17") {
            if !matches!(p.status, GateStatus::Pass | GateStatus::Fail) {
                continue;
            }
            if p.class_report_pending
                && matches!(
                    gid.as_str(),
                    "GATE-TENFOLD-06" | "GATE-TENFOLD-07" | "GATE-TENFOLD-13" | "GATE-CORTEX-12"
                )
            {
                unverified = Some(format!("{gid} needs its class report"));
                continue;
            }
            if let Some(obs) = class_filter.and_then(|name| p.class_observations.get(name))
                && !matches!(
                    obs.status.unwrap_or(p.status),
                    GateStatus::Pass | GateStatus::Fail
                )
            {
                continue;
            }
        }
        if let Some(cname) = class_filter {
            if let Some(obs) = p.class_observations.get(cname) {
                for (q, v) in &obs.measured_values {
                    measured_by_gate_and_qty.insert((gid.as_str(), q.as_str()), v.clone());
                    measured_by_qty.insert(q.as_str(), v.clone());
                }
                if obs.tenfold_verdict.is_some() {
                    tenfold_verdict = obs.tenfold_verdict;
                }
                if obs.advantage_not_established {
                    advantage_not_established = true;
                }
            }
        } else {
            for (q, v) in &p.measured_values {
                measured_by_gate_and_qty.insert((gid.as_str(), q.as_str()), v.clone());
                measured_by_qty.insert(q.as_str(), v.clone());
            }
            if p.tenfold_verdict.is_some() {
                tenfold_verdict = p.tenfold_verdict;
            }
            if p.advantage_not_established {
                advantage_not_established = true;
            }
        }
    }

    // D. Special BET-13 ten-fold reading (N00-28 §3):
    //    `withdrawn` falsifies this class; `measured` (ratio 3..10) stays `Untested` printing ratio;
    //    `Held` requires `ten-fold` verdict plus passing gated controls.
    if bet.id == "BET-13" {
        if tenfold_verdict == Some(TenfoldStratumVerdict::Withdrawn) {
            let ratio_str = measured_by_qty
                .get("tenfold_ratio")
                .cloned()
                .unwrap_or_else(|| "<3".to_owned());
            let mut clauses = Vec::new();
            if let Some(cl) = bet.falsifier.first() {
                clauses.push(cl.fired(ratio_str));
            }
            let fb = kill_fallback.unwrap_or_else(|| bet.fallback_summary().to_owned());
            return Verdict::Falsified {
                clauses,
                kill_gates: fired_kills,
                fallback_in_force: fb,
            };
        }
        if tenfold_verdict == Some(TenfoldStratumVerdict::Measured) && fired_kills.is_empty() {
            let ratio = measured_by_qty
                .get("tenfold_ratio")
                .cloned()
                .unwrap_or_else(|| "3..10".to_owned());
            // Still falsify if measured ratio is strictly < 3.
            if let Ok(r) = ExactNum::parse(&ratio)
                && r < ExactNum::from_int(3)
            {
                let cl = &bet.falsifier[0];
                return Verdict::Falsified {
                    clauses: vec![cl.fired(ratio)],
                    kill_gates: fired_kills,
                    fallback_in_force: kill_fallback
                        .unwrap_or_else(|| bet.fallback_summary().to_owned()),
                };
            }
            return Verdict::Untested {
                reason: format!("measured ratio {ratio} (between 3 and 10; ten-fold not claimed)"),
            };
        }
    }

    // E. A validity gate authorizes a reading in either direction. The wrong
    // gate cannot supply a value, even if it happens to use the same key.
    let mut fired_clauses = Vec::new();
    let mut missing_rank = None;
    for cl in &bet.falsifier {
        if cl.whole_bet_due.is_some() {
            continue;
        }
        let recorded = measured_by_gate_and_qty.get(&(cl.source.as_str(), cl.quantity.as_str()));
        let raw_val = if let Some(gate) = &cl.validity_gate {
            if recorded.is_some() && !passed_with_control(gates, gate, current_milestone) {
                unverified = Some(format!("{} needs a passed {gate}", cl.source));
                continue;
            }
            if recorded.is_none() && measured_by_qty.contains_key(cl.quantity.as_str()) {
                unverified = Some(format!("{} must be recorded at {}", cl.quantity, cl.source));
                continue;
            }
            recorded
        } else if bet.id == "BET-17"
            || (bet.id == "BET-14" && cl.quantity == "incumbent_recovery_ratio")
        {
            recorded
        } else {
            recorded.or_else(|| measured_by_qty.get(cl.quantity.as_str()))
        };
        let measurement = raw_val.and_then(|v| ExactNum::parse(v).ok());
        if bet.id == "BET-17" {
            // Rank agreement is per class. Aggregate or incomplete reports
            // cannot establish it, but another observed clause can refute it.
            let valid = class_filter.is_some()
                && measurement.is_some_and(|v| match cl.quantity.as_str() {
                    "top10_survivor_count" => v.den() == 1 && (0..=10).contains(&v.num()),
                    "winner_discarded_count" => v.den() == 1 && v.num() >= 0,
                    "kendall_tau_lower_bound" => (-v.den()..=v.den()).contains(&v.num()),
                    _ => true,
                });
            if !valid {
                missing_rank.get_or_insert(cl);
                continue;
            }
        }
        if let (Some(val_str), Some(meas)) = (raw_val, measurement)
            && let Ok(thresh) = ExactNum::parse(&cl.threshold)
            && cl.comparator.eval(meas, thresh)
        {
            fired_clauses.push(cl.fired(val_str.clone()));
        }
    }

    if !fired_clauses.is_empty() || !fired_kills.is_empty() {
        let fallback_in_force = kill_fallback.unwrap_or_else(|| bet.fallback_summary().to_owned());
        return Verdict::Falsified {
            clauses: fired_clauses,
            kill_gates: fired_kills,
            fallback_in_force,
        };
    }

    if let Some(reason) = unverified {
        return Verdict::Untested { reason };
    }

    // F. Special BET-14 reading: neither Held nor Falsified where engine advantage over the
    //    ablation arm is not established.
    if bet.id == "BET-14" && advantage_not_established {
        return Verdict::Untested {
            reason: "engine advantage over ablation arm not established".to_owned(),
        };
    }

    // G. Inspect due deciding gates.
    let cap_ord = current_milestone.and_then(milestone_ord);
    let mut due_gates: Vec<&str> = Vec::new();
    for gid in &bet.deciding_gates {
        if let Some(cap) = cap_ord
            && bet.falsifier.iter().any(|cl| {
                cl.source == *gid && cl.whole_bet_due.as_deref().and_then(milestone_ord) > Some(cap)
            })
        {
            continue;
        }
        if let Some(cap) = cap_ord
            && let Some(g) = gates.gates.get(gid)
            && let Some(g_ord) = milestone_ord(&g.milestone)
            && g_ord > cap
        {
            continue;
        }
        due_gates.push(gid.as_str());
    }
    if due_gates.is_empty() {
        return Verdict::Untested {
            reason: String::new(),
        };
    }

    let mut failed_short = Vec::new();
    let mut blocked_reason: Option<String> = None;
    let mut no_claim_seen = false;
    let mut not_run_seen = false;
    let mut uncaught_control_reason: Option<String> = None;
    let mut latest_pass_ms: Option<(u8, String)> = None;

    for gid in due_gates {
        let Some(g) = gates.gates.get(gid) else {
            not_run_seen = true;
            continue;
        };
        let Some(p) = g.latest_part(current_milestone) else {
            not_run_seen = true;
            continue;
        };
        let (eff_status, eff_caught) = if let Some(cname) = class_filter
            && let Some(obs) = p.class_observations.get(cname)
            && (!bet.thesis || matches!(p.status, GateStatus::Pass | GateStatus::Fail))
        {
            let st = obs.status.unwrap_or(p.status);
            let caught = match obs.controls_caught {
                Some(b) if bet.thesis => b && g.part_has_caught_control(p),
                Some(b) => !g.controls.is_empty() && b,
                None => g.part_has_caught_control(p),
            };
            (st, caught)
        } else {
            (p.status, g.part_has_caught_control(p))
        };

        match eff_status {
            GateStatus::Killed => {
                let fb = bet.fallback_summary().to_owned();
                return Verdict::Falsified {
                    clauses: Vec::new(),
                    kill_gates: vec![gid.to_owned()],
                    fallback_in_force: fb,
                };
            }
            GateStatus::Fail => {
                let matching_clause = bet
                    .falsifier
                    .iter()
                    .find(|c| {
                        c.source == gid
                            && c.gate_threshold.is_some()
                            && (measured_by_gate_and_qty.contains_key(&(gid, c.quantity.as_str()))
                                || measured_by_qty.contains_key(c.quantity.as_str()))
                    })
                    .or_else(|| {
                        bet.falsifier.iter().find(|c| {
                            c.source == gid
                                && (measured_by_gate_and_qty
                                    .contains_key(&(gid, c.quantity.as_str()))
                                    || measured_by_qty.contains_key(c.quantity.as_str()))
                        })
                    })
                    .or_else(|| {
                        bet.falsifier
                            .iter()
                            .find(|c| c.source == gid && c.gate_threshold.is_some())
                    })
                    .or_else(|| bet.falsifier.iter().find(|c| c.source == gid));
                let measured_val = matching_clause
                    .and_then(|c| {
                        measured_by_gate_and_qty
                            .get(&(gid, c.quantity.as_str()))
                            .or_else(|| measured_by_qty.get(c.quantity.as_str()))
                            .cloned()
                    })
                    .unwrap_or_else(|| p.measured.clone());
                let gate_threshold = matching_clause
                    .and_then(|c| c.gate_threshold.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| g.threshold.clone());
                let falsifier_threshold = matching_clause
                    .map(|c| c.threshold.clone())
                    .unwrap_or_else(|| "—".to_owned());
                let unit = matching_clause.map(|c| c.unit.clone()).unwrap_or_default();
                failed_short.push(FailedShortGate {
                    gate_id: gid.to_owned(),
                    measured: measured_val,
                    gate_threshold,
                    falsifier_threshold,
                    unit,
                });
            }
            GateStatus::NoClaim => {
                no_claim_seen = true;
            }
            GateStatus::Blocked => {
                if blocked_reason.is_none() {
                    blocked_reason = Some(format!("blocked ({gid})"));
                }
            }
            GateStatus::NotRun | GateStatus::Superseded => {
                not_run_seen = true;
            }
            GateStatus::Pass => {
                if !eff_caught {
                    if uncaught_control_reason.is_none() {
                        uncaught_control_reason =
                            Some(format!("gate {gid} passed without a caught control"));
                    }
                } else if is_session_implementer(&p.recorded_session, &p.implemented_by) {
                    if uncaught_control_reason.is_none() {
                        uncaught_control_reason =
                            Some(format!("gate {gid} pass is self-certified"));
                    }
                } else {
                    let ord = milestone_ord(&p.milestone).unwrap_or(0);
                    if latest_pass_ms.as_ref().is_none_or(|(bo, _)| ord >= *bo) {
                        latest_pass_ms = Some((ord, p.milestone.clone()));
                    }
                }
            }
        }
    }

    if !failed_short.is_empty() {
        return Verdict::GateFailedShort {
            gates: failed_short,
        };
    }
    if let Some(reason) = uncaught_control_reason {
        return Verdict::Untested { reason };
    }
    if no_claim_seen {
        return Verdict::Untested {
            reason: "no data".to_owned(),
        };
    }
    if let Some(reason) = blocked_reason {
        return Verdict::Untested { reason };
    }
    if not_run_seen {
        return Verdict::Untested {
            reason: String::new(),
        };
    }

    if let Some(cl) = missing_rank {
        return Verdict::Untested {
            reason: format!("{} needs a valid per-class {}", cl.source, cl.quantity),
        };
    }
    // For BET-13 without explicit `ten-fold` token, verify ratio >= 10 before granting `Held`.
    if bet.id == "BET-13" && tenfold_verdict != Some(TenfoldStratumVerdict::TenFold) {
        if let Some(ratio_str) = measured_by_qty.get("tenfold_ratio")
            && let Ok(r) = ExactNum::parse(ratio_str)
            && r < ExactNum::from_int(10)
        {
            return Verdict::Untested {
                reason: format!(
                    "measured ratio {ratio_str} (between 3 and 10; ten-fold not claimed)"
                ),
            };
        }
        return Verdict::Untested {
            reason: "requires ten-fold stratum verdict".to_owned(),
        };
    }

    let through = current_milestone
        .map(ToOwned::to_owned)
        .or_else(|| latest_pass_ms.map(|(_, m)| m))
        .unwrap_or_else(|| {
            bet.milestones
                .first()
                .cloned()
                .unwrap_or_else(|| "M0".to_owned())
        });
    Verdict::Held { through }
}

fn evaluate_bet12_schedule(
    bet: &BetRow,
    _gate: &GateRecord,
    part: &GatePartRecord,
    sched: &ScheduleReading,
) -> Verdict {
    if is_session_implementer(&part.recorded_session, &part.implemented_by) {
        return Verdict::Untested {
            reason: "GATE-PROG-SCHEDULE record is self-certified".to_owned(),
        };
    }
    let (Ok(t), Ok(bq)) = (
        ExactNum::parse(&sched.elapsed_weeks),
        ExactNum::parse(&sched.qualifying_blocked_weeks),
    ) else {
        return Verdict::Untested {
            reason: "invalid schedule quantities on GATE-PROG-SCHEDULE".to_owned(),
        };
    };
    let theta = ExactNum::new(BET12_THRESHOLD_NUM, BET12_THRESHOLD_DEN)
        .unwrap_or_else(|| ExactNum::from_int(10));
    if t <= theta {
        // Branch 1: T <= 10.5 weeks -> gate met, bet holds at M1.
        Verdict::Held {
            through: "M1".to_owned(),
        }
    } else if t.checked_sub(bq).is_some_and(|diff| diff <= theta) {
        // Branch 2: T > 10.5 and T - B_q <= 10.5 -> qualifying sibling cause is but-for cause.
        let cl = &bet.falsifier[0];
        Verdict::Falsified {
            clauses: vec![cl.fired(format!(
                "T={}w, B_q={}w",
                sched.elapsed_weeks, sched.qualifying_blocked_weeks
            ))],
            kill_gates: Vec::new(),
            fallback_in_force: bet.fallback_summary().to_owned(),
        }
    } else {
        // Branch 3: T > 10.5 and T - B_q > 10.5 -> met with a recorded slip (not falsified).
        let cause = if sched.slip_causes.trim().is_empty() {
            "non-qualifying causes"
        } else {
            sched.slip_causes.trim()
        };
        Verdict::Held {
            through: format!("M1 (recorded slip: {cause})"),
        }
    }
}

// ============================================================================
// Decision records (`docs/adr/bet-<nn>-<milestone>.md`) & no-self-certification
// ============================================================================

/// One clause observation printed in a bet decision record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClauseReading {
    pub clause_id: String,
    pub quantity: String,
    pub measured: String,
    pub unit: String,
    pub threshold: String,
    pub gate_record: String,
    pub fired: bool,
}

/// Complete input for validating, rendering, and writing a bet decision record (`N00-28` §4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionRecordInput {
    pub bet_id: String,
    pub milestone: String,
    pub date: String,
    pub reviewer_session: String,
    pub implemented_by: String,
    pub verdict: Verdict,
    pub clause_readings: Vec<ClauseReading>,
    pub arm_results: Vec<String>,
    pub controls_caught: Vec<String>,
    /// Required when `verdict` is `Falsified` (or `HeldInPart` with a falsified class).
    pub fallback_in_force: String,
    /// Required when `verdict` is `GateFailedShort`: states what is in force and why.
    pub response_in_force: String,
    pub changed_wordings_and_goals: Vec<String>,
    pub beads_stopped: Vec<String>,
    pub beads_started: Vec<String>,
}

/// Errors validating or writing a bet decision record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecisionRecordError {
    SelfCertification {
        reviewer: String,
        implemented_by: String,
    },
    UntestedVerdict {
        bet_id: String,
    },
    MissingFallback {
        bet_id: String,
    },
    MissingFailedShortResponse {
        bet_id: String,
    },
    InvalidMilestone(String),
    InvalidDate(String),
    Io(String),
}

impl fmt::Display for DecisionRecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SelfCertification {
                reviewer,
                implemented_by,
            } => write!(
                f,
                "no-self-certification violation: decision record reviewer `{reviewer}` is in implementers `{implemented_by}`"
            ),
            Self::UntestedVerdict { bet_id } => {
                write!(
                    f,
                    "cannot write decision record for `{bet_id}` with pure Untested verdict"
                )
            }
            Self::MissingFallback { bet_id } => {
                write!(
                    f,
                    "falsified decision record for `{bet_id}` must name the fallback in force"
                )
            }
            Self::MissingFailedShortResponse { bet_id } => {
                write!(
                    f,
                    "GateFailedShort decision record for `{bet_id}` must state what is in force and why"
                )
            }
            Self::InvalidMilestone(m) => write!(f, "invalid milestone `{m}`"),
            Self::InvalidDate(d) => write!(f, "invalid ISO date `{d}`"),
            Self::Io(msg) => write!(f, "decision record I/O error: {msg}"),
        }
    }
}

impl std::error::Error for DecisionRecordError {}

/// Validate a bet decision record under the no-self-certification rule and completeness rules.
pub fn validate_decision_record(
    bet: &BetRow,
    input: &DecisionRecordInput,
) -> Result<(), DecisionRecordError> {
    if milestone_ord(&input.milestone).is_none() {
        return Err(DecisionRecordError::InvalidMilestone(
            input.milestone.clone(),
        ));
    }
    if !is_valid_iso_date(&input.date) {
        return Err(DecisionRecordError::InvalidDate(input.date.clone()));
    }
    if input.reviewer_session.trim().is_empty()
        || is_session_implementer(&input.reviewer_session, &input.implemented_by)
    {
        return Err(DecisionRecordError::SelfCertification {
            reviewer: input.reviewer_session.clone(),
            implemented_by: input.implemented_by.clone(),
        });
    }
    if matches!(input.verdict, Verdict::Untested { .. }) {
        return Err(DecisionRecordError::UntestedVerdict {
            bet_id: bet.id.clone(),
        });
    }
    if input.verdict.is_falsified() && input.fallback_in_force.trim().is_empty() {
        return Err(DecisionRecordError::MissingFallback {
            bet_id: bet.id.clone(),
        });
    }
    if matches!(input.verdict, Verdict::GateFailedShort { .. })
        && input.response_in_force.trim().is_empty()
    {
        return Err(DecisionRecordError::MissingFailedShortResponse {
            bet_id: bet.id.clone(),
        });
    }
    Ok(())
}

/// Render a validated bet decision record to deterministic LF-only Markdown.
pub fn render_decision_record(
    bet: &BetRow,
    input: &DecisionRecordInput,
) -> Result<String, DecisionRecordError> {
    validate_decision_record(bet, input)?;

    let mut md = String::new();
    let display_cap = capability_display_name(bet, &input.verdict);
    md.push_str(&format!(
        "# Decision Record: {} — {} ({})\n\n",
        bet.id, bet.name, input.milestone
    ));
    md.push_str(&format!("- **Bet:** `{}`\n", bet.id));
    md.push_str(&format!("- **Milestone:** `{}`\n", input.milestone));
    md.push_str(&format!("- **Date:** `{}`\n", input.date));
    md.push_str(&format!(
        "- **Reviewer session:** `{}` (implementers: `{}`)\n",
        input.reviewer_session, input.implemented_by
    ));
    md.push_str(&format!(
        "- **Verdict:** {}\n",
        input.verdict.display_string()
    ));
    md.push_str(&format!(
        "- **Capability name in force:** {display_cap}\n\n"
    ));

    md.push_str("## Statement\n\n");
    md.push_str(&bet.statement);
    md.push_str("\n\n## Falsifier Clauses\n\n");
    md.push_str("| Clause | Quantity | Measured | Unit | Threshold | Gate record | Fired |\n");
    md.push_str("|---|---|---|---|---|---|---|\n");
    for r in &input.clause_readings {
        md.push_str(&format!(
            "| {} | `{}` | {} | {} | {} | `{}` | {} |\n",
            r.clause_id,
            r.quantity,
            r.measured,
            r.unit,
            r.threshold,
            r.gate_record,
            if r.fired { "yes" } else { "no" }
        ));
    }

    md.push_str("\n## Competing Arms\n\n");
    if input.arm_results.is_empty() {
        md.push_str("- None recorded.\n");
    } else {
        for arm in &input.arm_results {
            md.push_str(&format!("- {arm}\n"));
        }
    }

    md.push_str("\n## Potency Controls Caught\n\n");
    if input.controls_caught.is_empty() {
        md.push_str("- None.\n");
    } else {
        for c in &input.controls_caught {
            md.push_str(&format!("- `{c}`\n"));
        }
    }

    if input.verdict.is_falsified() {
        md.push_str("\n## Fallback in Force\n\n");
        md.push_str(&input.fallback_in_force);
        md.push('\n');
    }

    if matches!(input.verdict, Verdict::GateFailedShort { .. }) {
        md.push_str("\n## Program Response in Force (Gate Failed Short)\n\n");
        md.push_str(&input.response_in_force);
        md.push('\n');
    }

    if !input.changed_wordings_and_goals.is_empty() {
        md.push_str("\n## Changed Wordings and Goals (N00-15, N00-22)\n\n");
        for item in &input.changed_wordings_and_goals {
            md.push_str(&format!("- {item}\n"));
        }
    }

    if !input.beads_stopped.is_empty() || !input.beads_started.is_empty() {
        md.push_str("\n## Beads Stopped and Started\n\n");
        for s in &input.beads_stopped {
            md.push_str(&format!("- Stop: `{s}`\n"));
        }
        for s in &input.beads_started {
            md.push_str(&format!("- Start: `{s}`\n"));
        }
    }

    Ok(md)
}

/// Validate and write `docs/adr/bet-<nn>-<milestone>.md` under `repo_root`.
pub fn write_decision_record(
    repo_root: &Path,
    bet: &BetRow,
    input: &DecisionRecordInput,
) -> Result<PathBuf, DecisionRecordError> {
    let md = render_decision_record(bet, input)?;
    let rel = canonical_bet_adr_path(&bet.id, &input.milestone);
    let abs = repo_root.join(&rel);
    if let Some(parent) = abs.parent() {
        fs::create_dir_all(parent).map_err(|e| DecisionRecordError::Io(e.to_string()))?;
    }
    fs::write(&abs, md.as_bytes()).map_err(|e| DecisionRecordError::Io(e.to_string()))?;
    Ok(abs)
}

// ============================================================================
// Status report & README bets table generator (shared with `xtask check-generated`)
// ============================================================================

/// Gate status pair printed beside each bet in reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateStatusItem {
    pub id: String,
    pub status: String,
    pub measured: String,
    pub threshold: String,
}

/// Kill-gate status pair printed beside each bet in reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillStatusItem {
    pub id: String,
    pub fired: bool,
    pub fallback: String,
}

/// One row of the owner bet status report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BetStatusRow {
    pub id: String,
    pub name: String,
    pub capability_name: String,
    pub tier: String,
    pub thesis: bool,
    pub verdict: Verdict,
    pub verdict_display: String,
    pub deciding_gates: Vec<GateStatusItem>,
    pub kill_gates: Vec<KillStatusItem>,
    pub next_milestone: String,
    pub milestones: Vec<String>,
    pub rolling: bool,
    pub fallback: String,
    pub no_kill_consequence: String,
    pub decision_record: String,
    /// Optional exit-state column supplied by `N40-31` from M1 on.
    pub exit_state: Option<String>,
}

/// Aggregate verdict counts for the bet status report.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BetStatusSummary {
    pub total: usize,
    pub base_37: usize,
    pub thesis: usize,
    pub no_kill: usize,
    pub untested: usize,
    pub held: usize,
    pub held_in_part: usize,
    pub falsified: usize,
    pub gate_failed_short: usize,
}

/// Full status report over the bet register (`--example bets -- status --json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BetStatusReport {
    pub schema: String,
    pub milestone: String,
    pub register_digest: String,
    pub rows: Vec<BetStatusRow>,
    pub summary: BetStatusSummary,
}

/// Compute the deterministic status report over `bets` and `gates` at `milestone`.
#[must_use]
pub fn status_report(
    bets: &BetRegister,
    gates: &GateSnapshot,
    milestone: Option<&str>,
    exit_states: Option<&BTreeMap<String, String>>,
) -> BetStatusReport {
    let cur_ms = milestone.unwrap_or("M0");
    let mut rows = Vec::with_capacity(bets.bets.len());
    let mut summary = BetStatusSummary::default();

    for bet in &bets.bets {
        let v = verdict_at(bet, gates, milestone);
        let verdict_display = v.display_string();
        let capability_name = capability_display_name(bet, &v);

        summary.total += 1;
        if bet.is_base_plan_bet() {
            summary.base_37 += 1;
        }
        if bet.thesis {
            summary.thesis += 1;
        }
        if bet.kill_gates.is_empty() {
            summary.no_kill += 1;
        }
        match &v {
            Verdict::Untested { .. } => summary.untested += 1,
            Verdict::Held { .. } => summary.held += 1,
            Verdict::HeldInPart { .. } => summary.held_in_part += 1,
            Verdict::Falsified { .. } => summary.falsified += 1,
            Verdict::GateFailedShort { .. } => summary.gate_failed_short += 1,
        }

        let deciding_gates = bet
            .deciding_gates
            .iter()
            .map(|gid| match gates.gates.get(gid) {
                Some(g) => {
                    let st = g.status_at(milestone).as_str().to_owned();
                    let measured = g
                        .latest_part(milestone)
                        .map(|p| p.measured.clone())
                        .unwrap_or_default();
                    GateStatusItem {
                        id: gid.clone(),
                        status: st,
                        measured,
                        threshold: g.threshold.clone(),
                    }
                }
                None => GateStatusItem {
                    id: gid.clone(),
                    status: "missing".to_owned(),
                    measured: String::new(),
                    threshold: String::new(),
                },
            })
            .collect();

        let kill_gates = bet
            .kill_gates
            .iter()
            .map(|kid| match gates.kills.get(kid) {
                Some(k) => KillStatusItem {
                    id: kid.clone(),
                    fired: k.fired || !k.fired_scopes.is_empty(),
                    fallback: k.fallback.clone(),
                },
                None => KillStatusItem {
                    id: kid.clone(),
                    fired: false,
                    fallback: String::new(),
                },
            })
            .collect();

        let fallback = if !bet.no_kill_consequence.trim().is_empty() {
            format!("{} ({})", bet.no_kill_consequence, bet.fallback.text)
        } else {
            bet.fallback.text.clone()
        };

        let exit_state = exit_states.and_then(|m| m.get(&bet.id).cloned());
        rows.push(BetStatusRow {
            id: bet.id.clone(),
            name: bet.name.clone(),
            capability_name,
            tier: bet.tier.clone(),
            thesis: bet.thesis,
            verdict: v,
            verdict_display,
            deciding_gates,
            kill_gates,
            next_milestone: bet.next_milestone_from(cur_ms),
            milestones: bet.milestones.clone(),
            rolling: bet.rolling,
            fallback,
            no_kill_consequence: bet.no_kill_consequence.clone(),
            decision_record: bet.decision_record.clone(),
            exit_state,
        });
    }

    let register_digest = bets.canonical_digest().unwrap_or_else(|_| {
        "b3:0000000000000000000000000000000000000000000000000000000000000000".to_owned()
    });

    BetStatusReport {
        schema: "frob.bets.status/1".to_owned(),
        milestone: cur_ms.to_owned(),
        register_digest,
        rows,
        summary,
    }
}

/// Escape pipe characters for deterministic Markdown table cells.
fn escape_md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

/// Render the single authoritative README bets table (D0, LF-only).
///
/// When `exit_states` is `None` (M0), renders 6 columns (`Bet`, `Capability`, `Verdict`,
/// `Deciding gates`, `Next milestone`, `Fallback / Consequence`). When `exit_states` is
/// `Some` (M1 onward via `N40-31`), adds the `Exit state` column.
#[must_use]
pub fn render_readme_bets_table(report: &BetStatusReport, include_exit_state: bool) -> String {
    let mut out = String::new();
    if include_exit_state {
        out.push_str(
            "| Bet | Capability | Verdict | Exit state | Deciding gates | Next milestone | Fallback / Consequence |\n",
        );
        out.push_str("|---|---|---|---|---|---|---|\n");
    } else {
        out.push_str(
            "| Bet | Capability | Verdict | Deciding gates | Next milestone | Fallback / Consequence |\n",
        );
        out.push_str("|---|---|---|---|---|---|\n");
    }

    for row in &report.rows {
        let gates_str = row
            .deciding_gates
            .iter()
            .map(|g| format!("`{}` ({})", g.id, g.status))
            .collect::<Vec<_>>()
            .join(", ");
        let cap = escape_md_cell(&row.capability_name);
        let verdict = escape_md_cell(&row.verdict_display);
        let next_ms = escape_md_cell(&row.next_milestone);
        let fb = escape_md_cell(&row.fallback);
        if include_exit_state {
            let ex = escape_md_cell(row.exit_state.as_deref().unwrap_or("not-due"));
            out.push_str(&format!(
                "| `{}` | {} | {} | {} | {} | {} | {} |\n",
                row.id, cap, verdict, ex, gates_str, next_ms, fb
            ));
        } else {
            out.push_str(&format!(
                "| `{}` | {} | {} | {} | {} | {} |\n",
                row.id, cap, verdict, gates_str, next_ms, fb
            ));
        }
    }

    out.push('\n');
    out.push_str(&format!(
        "Bets summary: {} bets (untested: {}, held: {}, held-in-part: {}, falsified: {}, gate-failed-short: {})\n",
        report.summary.total,
        report.summary.untested,
        report.summary.held,
        report.summary.held_in_part,
        report.summary.falsified,
        report.summary.gate_failed_short
    ));
    out
}

/// Generate the README bets table directly from raw `bets.toml` and `gates.toml` bytes
/// (called by `cargo xtask check-generated`).
pub fn generate_readme_bets_from_bytes(
    bets_bytes: &[u8],
    gates_bytes: &[u8],
    milestone: Option<&str>,
    exit_states: Option<&BTreeMap<String, String>>,
) -> Result<String, String> {
    let bets = BetRegister::from_bytes(bets_bytes).map_err(|e| e.to_string())?;
    let gates = GateSnapshot::from_bytes(gates_bytes).map_err(|e| e.to_string())?;
    let report = status_report(&bets, &gates, milestone, exit_states);
    Ok(render_readme_bets_table(&report, exit_states.is_some()))
}

/// Locate the `<!-- bets:begin -->` and `<!-- bets:end -->` markers in `readme`.
/// Each marker must occupy its own line.
///
/// Returns `(before_including_begin_newline, inner_block, end_marker_and_after, first_inner_line_1based)`.
pub fn split_readme_bets_block(readme: &str) -> Result<(&str, &str, &str, usize), String> {
    let begin_matches: Vec<usize> = readme
        .match_indices(README_BETS_BEGIN)
        .map(|(i, _)| i)
        .collect();
    if begin_matches.len() != 1 {
        return Err(format!(
            "expected exactly one `{README_BETS_BEGIN}` marker, found {}",
            begin_matches.len()
        ));
    }
    let end_matches: Vec<usize> = readme
        .match_indices(README_BETS_END)
        .map(|(i, _)| i)
        .collect();
    if end_matches.len() != 1 {
        return Err(format!(
            "expected exactly one `{README_BETS_END}` marker, found {}",
            end_matches.len()
        ));
    }

    let b_pos = begin_matches[0];
    let e_pos = end_matches[0];
    if e_pos <= b_pos {
        return Err(format!(
            "`{README_BETS_END}` appears before `{README_BETS_BEGIN}`"
        ));
    }

    let after_begin = b_pos + README_BETS_BEGIN.len();
    let inner_start = if readme[after_begin..].starts_with('\n') {
        after_begin + 1
    } else if readme[after_begin..].starts_with("\r\n") {
        after_begin + 2
    } else {
        return Err(format!(
            "`{README_BETS_BEGIN}` must be followed by a newline"
        ));
    };

    if e_pos < inner_start {
        return Err(format!(
            "`{README_BETS_END}` must be on a line after `{README_BETS_BEGIN}`"
        ));
    }

    let after_end = &readme[e_pos + README_BETS_END.len()..];
    if (b_pos != 0 && !readme[..b_pos].ends_with('\n'))
        || !readme[..e_pos].ends_with('\n')
        || !(after_end.is_empty() || after_end.starts_with('\n') || after_end.starts_with("\r\n"))
    {
        return Err("each bets marker must be on its own line".to_owned());
    }

    let first_inner_line = readme[..inner_start]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1;

    Ok((
        &readme[..inner_start],
        &readme[inner_start..e_pos],
        &readme[e_pos..],
        first_inner_line,
    ))
}

// ============================================================================
// Cross-registry validation (`validate_against_gates`)
// ============================================================================

/// Cross-registry finding between `bets.toml` and `registries/gates.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BetValidationFinding {
    pub bet_id: String,
    pub rule: &'static str,
    pub detail: String,
}

impl fmt::Display for BetValidationFinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} [{}]: {}", self.rule, self.bet_id, self.detail)
    }
}

/// Validate all rows of `bets` against `gates`:
/// - every deciding gate resolves to a non-kill gate in `gates`;
/// - every kill gate resolves to a kill row in `gates`;
/// - every bet passes `preregistered`;
/// - exact 37 base bets (`BET-01..BET-37`), 3 thesis bets, 4 no-kill bets, and exact due counts.
#[must_use]
pub fn validate_against_gates(
    bets: &BetRegister,
    gates: &GateSnapshot,
) -> Vec<BetValidationFinding> {
    let mut findings = Vec::new();
    let prereg_ctx = gates.to_prereg_context();

    let base = bets.base_37_bets();
    if base.len() != BASE_BET_COUNT {
        findings.push(BetValidationFinding {
            bet_id: "register".to_owned(),
            rule: "bets.base-count",
            detail: format!(
                "expected {BASE_BET_COUNT} base plan bets (BET-01..BET-37), found {}",
                base.len()
            ),
        });
    }

    let thesis_ids: Vec<&str> = base
        .iter()
        .filter(|b| b.thesis)
        .map(|b| b.id.as_str())
        .collect();
    if thesis_ids != THESIS_BET_IDS {
        findings.push(BetValidationFinding {
            bet_id: "register".to_owned(),
            rule: "bets.thesis-set",
            detail: format!("expected thesis bets {THESIS_BET_IDS:?}, found {thesis_ids:?}"),
        });
    }

    let no_kill_ids: Vec<&str> = base
        .iter()
        .filter(|b| b.kill_gates.is_empty())
        .map(|b| b.id.as_str())
        .collect();
    if no_kill_ids != NO_KILL_BET_IDS {
        findings.push(BetValidationFinding {
            bet_id: "register".to_owned(),
            rule: "bets.no-kill-set",
            detail: format!("expected no-kill bets {NO_KILL_BET_IDS:?}, found {no_kill_ids:?}"),
        });
    }

    for &(ms, expected) in EXPECTED_DUE_COUNTS {
        let actual = bets.due_at(ms).len();
        if actual != expected {
            findings.push(BetValidationFinding {
                bet_id: ms.to_owned(),
                rule: "bets.milestone-due-count",
                detail: format!("expected {expected} bets due at {ms}, found {actual}"),
            });
        }
    }

    for bet in &bets.bets {
        for gid in &bet.deciding_gates {
            if !gates.gates.contains_key(gid) {
                findings.push(BetValidationFinding {
                    bet_id: bet.id.clone(),
                    rule: "bets.unknown-deciding-gate",
                    detail: format!(
                        "deciding gate `{gid}` does not exist in registries/gates.toml"
                    ),
                });
            }
        }
        for clause in &bet.falsifier {
            if let Some(gate) = &clause.validity_gate
                && !gates.gates.contains_key(gate)
            {
                findings.push(BetValidationFinding {
                    bet_id: bet.id.clone(),
                    rule: "bets.unknown-validity-gate",
                    detail: format!(
                        "clause `{}` requires unknown validity gate `{gate}`",
                        clause.id
                    ),
                });
            }
        }
        for kid in &bet.kill_gates {
            if !gates.kills.contains_key(kid) {
                findings.push(BetValidationFinding {
                    bet_id: bet.id.clone(),
                    rule: "bets.unknown-kill-gate",
                    detail: format!("kill gate `{kid}` does not exist in registries/gates.toml"),
                });
            }
        }
        if let Err(missing) = preregistered(bet, &prereg_ctx) {
            for m in missing {
                findings.push(BetValidationFinding {
                    bet_id: bet.id.clone(),
                    rule: "bets.preregistered",
                    detail: m.to_string(),
                });
            }
        }
    }

    findings
}

// ============================================================================
// Canonical JSON serialization (`frob_core::canon::Canonical` — keys strictly sorted!)
// ============================================================================

impl Canonical for BetFallback {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("kill_gate", &self.kill_gate)?;
            o.str("text", &self.text)?;
            Ok(())
        })
    }
}

impl Canonical for FalsifierClause {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("comparator", self.comparator.as_str())?;
            o.str("description", &self.description)?;
            if let Some(due) = &self.whole_bet_due {
                o.str("due", due)?;
            }
            if let Some(gt) = &self.gate_threshold {
                o.str("gate_threshold", gt)?;
            }
            o.str("id", &self.id)?;
            o.str("quantity", &self.quantity)?;
            if self.whole_bet_due.is_some() {
                o.str("scope", "bet")?;
            }
            o.str("source", &self.source)?;
            o.str("threshold", &self.threshold)?;
            o.str("unit", &self.unit)?;
            if let Some(gate) = &self.validity_gate {
                o.str("validity_gate", gate)?;
            }
            Ok(())
        })
    }
}

impl Canonical for ThresholdAmendment {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            if self.old_threshold.is_none() {
                o.bool("added", true)?;
            }
            o.str("clause_id", &self.clause_id)?;
            o.str("date", &self.date)?;
            if let Some(md) = &self.measurement_date {
                o.str("measurement_date", md)?;
            }
            o.str("new_threshold", &self.new_threshold)?;
            if let Some(old) = &self.old_threshold {
                o.str("old_threshold", old)?;
            }
            o.str("reason", &self.reason)?;
            Ok(())
        })
    }
}

impl Canonical for BetRow {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("amendments", |a| {
                for am in &self.amendments {
                    a.push_term(am)?;
                }
                Ok(())
            })?;
            o.array("arms", |a| {
                for s in &self.arms {
                    a.push_str(s);
                }
                Ok(())
            })?;
            o.array("classes", |a| {
                for s in &self.classes {
                    a.push_str(s);
                }
                Ok(())
            })?;
            if let Some(dr) = &self.dated_registration {
                o.str("dated_registration", dr)?;
            }
            o.array("deciding_gates", |a| {
                for s in &self.deciding_gates {
                    a.push_str(s);
                }
                Ok(())
            })?;
            o.str("decision_record", &self.decision_record)?;
            o.member_term("fallback", &self.fallback)?;
            o.array("falsifier", |a| {
                for cl in &self.falsifier {
                    a.push_term(cl)?;
                }
                Ok(())
            })?;
            o.array("hypotheses", |a| {
                for s in &self.hypotheses {
                    a.push_str(s);
                }
                Ok(())
            })?;
            o.str("id", &self.id)?;
            o.array("kill_gates", |a| {
                for s in &self.kill_gates {
                    a.push_str(s);
                }
                Ok(())
            })?;
            o.array("milestones", |a| {
                for s in &self.milestones {
                    a.push_str(s);
                }
                Ok(())
            })?;
            o.str("name", &self.name)?;
            o.str("no_kill_consequence", &self.no_kill_consequence)?;
            o.bool("per_class", self.per_class)?;
            o.array("potency_controls", |a| {
                for s in &self.potency_controls {
                    a.push_str(s);
                }
                Ok(())
            })?;
            o.str("preregistered_date", &self.preregistered_date)?;
            if let Some(rb) = &self.registration_bead {
                o.str("registration_bead", rb)?;
            }
            o.bool("rolling", self.rolling)?;
            o.str("statement", &self.statement)?;
            o.str("status", &self.status)?;
            o.bool("thesis", self.thesis)?;
            o.str("tier", &self.tier)?;
            Ok(())
        })
    }
}

impl Canonical for BetRegister {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("bets", |a| {
                for b in &self.bets {
                    a.push_term(b)?;
                }
                Ok(())
            })?;
            o.str("schema", &self.schema)?;
            Ok(())
        })
    }
}

impl Canonical for FiredClause {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("clause_id", &self.clause_id)?;
            o.str("comparator", self.comparator.as_str())?;
            o.str("measured", &self.measured)?;
            o.str("quantity", &self.quantity)?;
            o.str("source", &self.source)?;
            o.str("threshold", &self.threshold)?;
            o.str("unit", &self.unit)?;
            if !self.unrun_classes.is_empty() {
                o.array("unrun_classes", |a| {
                    for name in &self.unrun_classes {
                        a.push_str(name);
                    }
                    Ok(())
                })?;
            }
            Ok(())
        })
    }
}

impl Canonical for FailedShortGate {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("falsifier_threshold", &self.falsifier_threshold)?;
            o.str("gate_id", &self.gate_id)?;
            o.str("gate_threshold", &self.gate_threshold)?;
            o.str("measured", &self.measured)?;
            o.str("unit", &self.unit)?;
            Ok(())
        })
    }
}

impl Canonical for Verdict {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| match self {
            Self::Untested { reason } => {
                o.str("display", &self.display_string())?;
                o.str("kind", self.kind_str())?;
                o.str("reason", reason)?;
                Ok(())
            }
            Self::Held { through } => {
                o.str("display", &self.display_string())?;
                o.str("kind", self.kind_str())?;
                o.str("through", through)?;
                Ok(())
            }
            Self::Falsified {
                clauses,
                kill_gates,
                fallback_in_force,
            } => {
                o.array("clauses", |a| {
                    for c in clauses {
                        a.push_term(c)?;
                    }
                    Ok(())
                })?;
                o.str("display", &self.display_string())?;
                o.str("fallback_in_force", fallback_in_force)?;
                o.array("kill_gates", |a| {
                    for k in kill_gates {
                        a.push_str(k);
                    }
                    Ok(())
                })?;
                o.str("kind", self.kind_str())?;
                Ok(())
            }
            Self::GateFailedShort { gates } => {
                o.str("display", &self.display_string())?;
                o.array("gates", |a| {
                    for g in gates {
                        a.push_term(g)?;
                    }
                    Ok(())
                })?;
                o.str("kind", self.kind_str())?;
                Ok(())
            }
            Self::HeldInPart { classes } => {
                o.object("classes", |co| {
                    for (k, v) in classes {
                        co.member_term(k, v)?;
                    }
                    Ok(())
                })?;
                o.str("display", &self.display_string())?;
                o.str("kind", self.kind_str())?;
                Ok(())
            }
        })
    }
}

impl Canonical for GateStatusItem {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("id", &self.id)?;
            o.str("measured", &self.measured)?;
            o.str("status", &self.status)?;
            o.str("threshold", &self.threshold)?;
            Ok(())
        })
    }
}

impl Canonical for KillStatusItem {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("fallback", &self.fallback)?;
            o.bool("fired", self.fired)?;
            o.str("id", &self.id)?;
            Ok(())
        })
    }
}

impl Canonical for BetStatusRow {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("capability_name", &self.capability_name)?;
            o.array("deciding_gates", |a| {
                for g in &self.deciding_gates {
                    a.push_term(g)?;
                }
                Ok(())
            })?;
            o.str("decision_record", &self.decision_record)?;
            if let Some(ex) = &self.exit_state {
                o.str("exit_state", ex)?;
            }
            o.str("fallback", &self.fallback)?;
            o.str("id", &self.id)?;
            o.array("kill_gates", |a| {
                for k in &self.kill_gates {
                    a.push_term(k)?;
                }
                Ok(())
            })?;
            o.array("milestones", |a| {
                for m in &self.milestones {
                    a.push_str(m);
                }
                Ok(())
            })?;
            o.str("name", &self.name)?;
            o.str("next_milestone", &self.next_milestone)?;
            o.str("no_kill_consequence", &self.no_kill_consequence)?;
            o.bool("rolling", self.rolling)?;
            o.bool("thesis", self.thesis)?;
            o.str("tier", &self.tier)?;
            o.member_term("verdict", &self.verdict)?;
            o.str("verdict_display", &self.verdict_display)?;
            o.str("verdict_kind", self.verdict.kind_str())?;
            Ok(())
        })
    }
}

impl Canonical for BetStatusSummary {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.int53("base_37", self.base_37 as i64)?;
            o.int53("falsified", self.falsified as i64)?;
            o.int53("gate_failed_short", self.gate_failed_short as i64)?;
            o.int53("held", self.held as i64)?;
            o.int53("held_in_part", self.held_in_part as i64)?;
            o.int53("no_kill", self.no_kill as i64)?;
            o.int53("thesis", self.thesis as i64)?;
            o.int53("total", self.total as i64)?;
            o.int53("untested", self.untested as i64)?;
            Ok(())
        })
    }
}

impl Canonical for BetStatusReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("bets", |a| {
                for r in &self.rows {
                    a.push_term(r)?;
                }
                Ok(())
            })?;
            o.str("milestone", &self.milestone)?;
            o.bool("ok", true)?;
            o.str("register_digest", &self.register_digest)?;
            o.str("schema", &self.schema)?;
            o.member_term("summary", &self.summary)?;
            Ok(())
        })
    }
}

struct CheckJsonReport<'a> {
    ok: bool,
    base_37: usize,
    total: usize,
    findings: &'a [BetValidationFinding],
}

impl Canonical for CheckJsonReport<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.int53("base_37", self.base_37 as i64)?;
            o.int53("finding_count", self.findings.len() as i64)?;
            o.array("findings", |a| {
                for f in self.findings {
                    a.push_object(|fo| {
                        fo.str("bet_id", &f.bet_id)?;
                        fo.str("detail", &f.detail)?;
                        fo.str("rule", f.rule)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.bool("ok", self.ok)?;
            o.str("schema", "frob.bets.check/1")?;
            o.int53("total", self.total as i64)?;
            Ok(())
        })
    }
}

// ============================================================================
// Thin CLI engine for `examples/bets.rs` (`--example bets -- status --json`)
// ============================================================================

/// Execute the `bets` CLI over explicit `stdout`/`stderr` streams.
///
/// Subcommands:
/// - `status [--root <dir>] [--bets <path>] [--gates <path>] [--milestone <Mn>] [--json]`
/// - `check [--root <dir>] [--bets <path>] [--gates <path>] [--json]`
/// - `readme [--root <dir>] [--bets <path>] [--gates <path>] [--milestone <Mn>]`
pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> Result<(), u8> {
    let Some(sub) = args.first().map(String::as_str) else {
        let _ = writeln!(
            stderr,
            "usage: bets <status|check|readme> [--root <dir>] [--bets <path>] [--gates <path>] [--milestone <Mn>] [--json]"
        );
        return Err(2);
    };

    let mut root: Option<PathBuf> = None;
    let mut bets_path: Option<PathBuf> = None;
    let mut gates_path: Option<PathBuf> = None;
    let mut milestone: Option<String> = None;
    let mut as_json = false;

    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    let _ = writeln!(stderr, "bets: --root requires a directory");
                    return Err(2);
                };
                root = Some(PathBuf::from(val));
            }
            "--bets" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    let _ = writeln!(stderr, "bets: --bets requires a file path");
                    return Err(2);
                };
                bets_path = Some(PathBuf::from(val));
            }
            "--gates" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    let _ = writeln!(stderr, "bets: --gates requires a file path");
                    return Err(2);
                };
                gates_path = Some(PathBuf::from(val));
            }
            "--milestone" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    let _ = writeln!(stderr, "bets: --milestone requires M0..M8");
                    return Err(2);
                };
                if milestone_ord(val).is_none() {
                    let _ = writeln!(stderr, "bets: invalid milestone `{val}` (expected M0..M8)");
                    return Err(2);
                }
                milestone = Some(val.clone());
            }
            "--json" => as_json = true,
            other => {
                let _ = writeln!(stderr, "bets: unknown argument `{other}`");
                return Err(2);
            }
        }
        i += 1;
    }

    let base_root = root.unwrap_or_else(|| PathBuf::from("."));
    let resolved_bets = bets_path.unwrap_or_else(|| base_root.join(BETS_REGISTRY_PATH));
    let resolved_gates = gates_path.unwrap_or_else(|| base_root.join(GATES_REGISTRY_PATH));

    let bets = match BetRegister::from_path(&resolved_bets) {
        Ok(b) => b,
        Err(e) => {
            let _ = writeln!(stderr, "bets: {e}");
            return Err(3);
        }
    };
    let gates = match GateSnapshot::from_path(&resolved_gates) {
        Ok(g) => g,
        Err(e) => {
            let _ = writeln!(stderr, "bets: {e}");
            return Err(3);
        }
    };

    match sub {
        "status" => {
            let report = status_report(&bets, &gates, milestone.as_deref(), None);
            if as_json {
                let json = canon::to_canonical(&report).map_err(|e| {
                    let _ = writeln!(stderr, "bets: canonical JSON error: {e}");
                    3u8
                })?;
                let _ = writeln!(stdout, "{}", json.as_str());
            } else {
                let md = render_readme_bets_table(&report, false);
                let _ = write!(stdout, "{md}");
            }
            Ok(())
        }
        "readme" => {
            let report = status_report(&bets, &gates, milestone.as_deref(), None);
            let md = render_readme_bets_table(&report, false);
            let _ = write!(stdout, "{md}");
            Ok(())
        }
        "check" => {
            let findings = validate_against_gates(&bets, &gates);
            let ok = findings.is_empty();
            if as_json {
                let rep = CheckJsonReport {
                    ok,
                    base_37: bets.base_37_bets().len(),
                    total: bets.bets.len(),
                    findings: &findings,
                };
                let json = canon::to_canonical(&rep).map_err(|e| {
                    let _ = writeln!(stderr, "bets: canonical JSON error: {e}");
                    3u8
                })?;
                let _ = writeln!(stdout, "{}", json.as_str());
            } else if ok {
                let _ = writeln!(
                    stdout,
                    "bets check ok: {} base bets ({} total), 0 findings",
                    bets.base_37_bets().len(),
                    bets.bets.len()
                );
            } else {
                for f in &findings {
                    let _ = writeln!(stderr, "{f}");
                }
            }
            if ok { Ok(()) } else { Err(1) }
        }
        other => {
            let _ = writeln!(
                stderr,
                "bets: unknown subcommand `{other}` (expected status, check, or readme)"
            );
            Err(2)
        }
    }
}

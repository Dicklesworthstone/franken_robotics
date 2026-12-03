#![deny(unsafe_code)]

//! Worked-card golden loader, exact rational validator, two-lane status reporter, and
//! coverage lint for FrankenRobotics (`NEG-01`, Appendix E, `frob.card/1`).
//!
//! Pure function of input bytes (determinism class D0), zero `unsafe`, prints nothing to
//! stdout/stderr (rule L-7).
//!
//! - Worked-card index: `registries/cards/INDEX.toml` (`frob.cards.index/1`, `GB-01`..`GB-41`).
//! - Card files: `registries/cards/GB-nn.toml` (`frob.card/1`).
//! - Tests: `crates/frob-conformance/tests/cards/mod.rs` + `gb_nn.rs` (one `[[test]]` target `cards`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use frob_cert::bigint::BigInt;
use frob_cert::rational::Rational;
use frob_core::canon::{self, Canonical, Value as CanonValue};
use frob_core::registry::toml::{self, Fields, Table, TomlErrorKind, Value};

/// Schema identifier for a worked-card golden file (`NEG-01`).
pub const CARD_SCHEMA: &str = "frob.card/1";
/// Schema identifier for `registries/cards/INDEX.toml`.
pub const CARD_INDEX_SCHEMA: &str = "frob.cards.index/1";
/// Schema identifier for the canonical JSON status report emitted for `NEG-02`.
pub const CARD_STATUS_SCHEMA: &str = "frob.cards.status/1";

/// Default repo-relative directory holding worked-card golden files and `INDEX.toml`.
pub const CARDS_DIR_REL: &str = "registries/cards";
/// Default repo-relative path to the worked-card index.
pub const CARDS_INDEX_REL: &str = "registries/cards/INDEX.toml";
/// Default repo-relative directory holding per-card test modules.
pub const CARDS_TESTS_DIR_REL: &str = "crates/frob-conformance/tests/cards";

/// Program milestones `M0` through `M8` in strict chronological order.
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
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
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
}

impl fmt::Display for Milestone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Active build milestone for Lane B / mechanism / surface gating (M0 in the current tree).
pub const CURRENT_BUILD_MILESTONE: Milestone = Milestone::M0;

/// Identifier of a worked card (e.g. `GB-01`..`GB-41`, or `synthetic` in unit tests).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CardId(pub String);

impl CardId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CardId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Arithmetic character of a card (`"illustrative" | "exact" | "mixed"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArithmeticKind {
    Illustrative,
    Exact,
    Mixed,
}

impl ArithmeticKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "illustrative" => Some(Self::Illustrative),
            "exact" => Some(Self::Exact),
            "mixed" => Some(Self::Mixed),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Illustrative => "illustrative",
            Self::Exact => "exact",
            Self::Mixed => "mixed",
        }
    }
}

/// Provenance tag on a card `[[input]]` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputTag {
    Illustrative,
    Fact,
}

impl InputTag {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "illustrative" => Some(Self::Illustrative),
            "FACT" => Some(Self::Fact),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Illustrative => "illustrative",
            Self::Fact => "FACT",
        }
    }
}

/// Comparison tolerance kind for a card `[[output]]` (`NEG-01` rule 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TolKind {
    Exact,
    Count,
    Bits,
    Rel,
    Abs,
}

impl TolKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "exact" => Some(Self::Exact),
            "count" => Some(Self::Count),
            "bits" => Some(Self::Bits),
            "rel" => Some(Self::Rel),
            "abs" => Some(Self::Abs),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Count => "count",
            Self::Bits => "bits",
            Self::Rel => "rel",
            Self::Abs => "abs",
        }
    }
}

/// Exact value representation for card inputs, golden outputs, and measured results (`NEG-01` rules 1 & 7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exact {
    /// Exact rational scalar (parsed from `"5/16"`, `"0.3125"`, `"3125e-4"`, etc.).
    Rational(Rational),
    /// Exact integer count.
    Count(i64),
    /// Exact token verdict/label (e.g. `"rejected"`, `"but-for"`).
    Token(String),
    /// Exact IEEE-754 bit pattern with stated bit width (`32` or `64`).
    Bits { width: u8, bits: u64 },
    /// 1D vector of exact rationals.
    Vector(Vec<Rational>),
    /// 2D matrix of exact rationals (non-empty rectangular rows).
    Matrix(Vec<Vec<Rational>>),
}

impl Exact {
    /// Construct from an exact rational string (`"5/16"`, `"0.3125"`, `"3125e-4"`).
    pub fn parse_rational(raw: &str) -> Result<Self, String> {
        parse_exact_rational(raw).map(Self::Rational)
    }

    /// Construct from a finite `f64` by exact IEEE-754 dyadic rational conversion.
    pub fn from_f64(v: f64) -> Result<Self, String> {
        f64_to_exact_rational(v).map(Self::Rational)
    }

    /// Construct a 32-bit IEEE-754 bit-pattern value (preserving `+0.0` vs `-0.0`).
    pub fn f32_bits(v: f32) -> Self {
        Self::Bits {
            width: 32,
            bits: u64::from(v.to_bits()),
        }
    }

    /// Construct a 64-bit IEEE-754 bit-pattern value (preserving `+0.0` vs `-0.0`).
    pub fn f64_bits(v: f64) -> Self {
        Self::Bits {
            width: 64,
            bits: v.to_bits(),
        }
    }

    /// Construct a vector from finite `f64` values via exact dyadic conversion.
    pub fn from_f64_vec(vs: &[f64]) -> Result<Self, String> {
        let mut out = Vec::with_capacity(vs.len());
        for &v in vs {
            out.push(f64_to_exact_rational(v)?);
        }
        Ok(Self::Vector(out))
    }

    /// Construct a matrix from finite `f64` rows via exact dyadic conversion.
    pub fn from_f64_matrix(rows: &[&[f64]]) -> Result<Self, String> {
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let mut r = Vec::with_capacity(row.len());
            for &v in *row {
                r.push(f64_to_exact_rational(v)?);
            }
            out.push(r);
        }
        Ok(Self::Matrix(out))
    }

    pub fn display_compact(&self) -> String {
        match self {
            Self::Rational(r) => r.to_slash_string(),
            Self::Count(n) => n.to_string(),
            Self::Token(s) => format!("{s:?}"),
            Self::Bits { width: 32, bits } => format!("0x{bits:08X}"),
            Self::Bits { width: _, bits } => format!("0x{bits:016X}"),
            Self::Vector(vs) => {
                let parts: Vec<String> = vs.iter().map(Rational::to_slash_string).collect();
                format!("[{}]", parts.join(", "))
            }
            Self::Matrix(rows) => {
                let row_strs: Vec<String> = rows
                    .iter()
                    .map(|r| {
                        let parts: Vec<String> = r.iter().map(Rational::to_slash_string).collect();
                        format!("[{}]", parts.join(", "))
                    })
                    .collect();
                format!("[{}]", row_strs.join(", "))
            }
        }
    }
}

/// One `[[input]]` entry of a worked card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quantity {
    pub name: String,
    pub raw_value: String,
    pub value: Exact,
    pub unit: String,
    pub tag: InputTag,
    pub source: Option<String>,
    pub reread: Option<String>,
}

/// One `[[output]]` golden entry of a worked card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Golden {
    pub name: String,
    pub value: Exact,
    pub unit: String,
    pub printed: Option<String>,
    pub printed_sig: Option<usize>,
    pub unprinted: bool,
    pub tol_kind: TolKind,
    pub tol: Option<Rational>,
    pub width: Option<u8>,
}

/// One `[[control]]` planted-defect entry of a worked card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Control {
    pub name: String,
    pub defect: String,
    pub expect: String,
}

/// One optional `[[mechanism]]` milestone-gated Lane B check entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MechanismCheckSpec {
    pub name: String,
    pub first_milestone: Milestone,
}

/// Expected refusal outcome on a `[[surface]]` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceExpect {
    pub exit: i64,
    pub refusal: Option<String>,
}

/// One optional `[[surface]]` verb check entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceSpec {
    pub verb: String,
    pub first_milestone: Milestone,
    pub args: Vec<String>,
    pub map: BTreeMap<String, String>,
    pub expect: Option<SurfaceExpect>,
}

/// A validated worked-card golden (`frob.card/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub schema: String,
    pub id: CardId,
    pub title: String,
    pub owner_crate: String,
    pub first_milestone: Milestone,
    pub arithmetic: ArithmeticKind,
    pub supports: Vec<String>,
    pub intuition: String,
    pub assumptions: Vec<String>,
    pub flip: Vec<String>,
    pub inputs: Vec<Quantity>,
    pub outputs: Vec<Golden>,
    pub controls: Vec<Control>,
    pub mechanisms: Vec<MechanismCheckSpec>,
    pub surfaces: Vec<SurfaceSpec>,
}

impl Card {
    /// Returns `true` iff no `FACT` input has `reread = "pending"` (`NEG-01` rule 4).
    pub fn citable(&self) -> bool {
        !self.inputs.iter().any(|inp| {
            inp.tag == InputTag::Fact
                && inp
                    .reread
                    .as_deref()
                    .is_none_or(|r| r.trim().eq_ignore_ascii_case("pending"))
        })
    }

    /// Look up an input by name.
    pub fn input(&self, name: &str) -> Option<&Quantity> {
        self.inputs.iter().find(|i| i.name == name)
    }

    /// Look up a golden output by name.
    pub fn output(&self, name: &str) -> Option<&Golden> {
        self.outputs.iter().find(|o| o.name == name)
    }
}

/// Distinct validation and load error kinds for worked cards (`NEG-01` AC2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardErrorKind {
    Io,
    TomlSyntax,
    FloatLiteral,
    SchemaMismatch,
    IdStemMismatch,
    UnknownField,
    MissingField,
    InvalidEnum,
    InvalidNumber,
    InvalidBits,
    InvalidTolerance,
    MissingPrinted,
    UnprintedWithPrinted,
    MalformedPrinted,
    PrintedMismatch,
    FactMissingSource,
    FactMissingReread,
    MissingControl,
    DuplicateName,
    MilestoneOrder,
}

/// Structured card error carrying a distinct kind and the offending field name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardError {
    pub kind: CardErrorKind,
    pub field: String,
    pub message: String,
}

impl CardError {
    fn new(kind: CardErrorKind, field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind,
            field: field.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for CardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{:?}] field `{}`: {}",
            self.kind, self.field, self.message
        )
    }
}

impl std::error::Error for CardError {}

/// Outcome of comparing one measured value against a card golden output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub card_id: String,
    pub output_name: String,
    pub passed: bool,
    pub measured: String,
    pub golden: String,
    pub tolerance: String,
    pub detail: String,
}

/// Execution state for a lane, mechanism check, or surface entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaneOutcome {
    Pass,
    Fail { detail: String },
    NotRun { waiting_for: Milestone },
}

impl LaneOutcome {
    pub const fn as_label(&self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail { .. } => "fail",
            Self::NotRun { .. } => "not run",
        }
    }

    pub fn display_with_milestone(&self) -> String {
        match self {
            Self::Pass => "pass".to_owned(),
            Self::Fail { detail } => format!("fail ({detail})"),
            Self::NotRun { waiting_for } => format!("not run ({waiting_for})"),
        }
    }
}

/// Per-mechanism status inside a card's status row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MechanismStatus {
    pub name: String,
    pub first_milestone: Milestone,
    pub outcome: LaneOutcome,
}

/// Per-surface status inside a card's status row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceStatus {
    pub verb: String,
    pub first_milestone: Milestone,
    pub outcome: LaneOutcome,
}

/// Status record for one worked card (`NEG-01` `status()`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardStatus {
    pub id: String,
    pub first_milestone: Milestone,
    pub lane_a: LaneOutcome,
    pub lane_b: LaneOutcome,
    pub mechanisms: Vec<MechanismStatus>,
    pub surfaces: Vec<SurfaceStatus>,
    pub citable: bool,
    pub controls_total: usize,
    pub controls_caught: usize,
}

/// Aggregate summary counts separating `pass`, `fail`, and `not run` across cards,
/// mechanisms, and surfaces (`NEG-01` `card_mechanism_milestones`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StatusSummary {
    pub cards_total: usize,
    pub lane_a_pass: usize,
    pub lane_a_fail: usize,
    pub lane_a_not_run: usize,
    pub lane_b_pass: usize,
    pub lane_b_fail: usize,
    pub lane_b_not_run: usize,
    pub mechanisms_pass: usize,
    pub mechanisms_fail: usize,
    pub mechanisms_not_run: usize,
    pub surfaces_pass: usize,
    pub surfaces_fail: usize,
    pub surfaces_not_run: usize,
    pub total_not_run: usize,
    pub citable_cards: usize,
    pub uncitable_cards: usize,
}

/// Full deterministic status report ready for canonical JSON emission (`NEG-02`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusReport {
    pub schema: String,
    pub build_milestone: Milestone,
    pub cards: Vec<CardStatus>,
    pub summary: StatusSummary,
}

/// Recorded run outcomes fed into [`status_for_cards`].
#[derive(Debug, Clone, Default)]
pub struct CardRunResults {
    pub lane_a: BTreeMap<String, Result<(), String>>,
    pub lane_b: BTreeMap<String, Result<(), String>>,
    pub mechanisms: BTreeMap<(String, String), Result<(), String>>,
    pub surfaces: BTreeMap<(String, usize), Result<(), String>>,
    pub controls_caught: BTreeMap<String, usize>,
}

/// One entry of `registries/cards/INDEX.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardIndexEntry {
    pub id: String,
    pub milestone: Milestone,
}

/// Complete parsed `registries/cards/INDEX.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardIndex {
    pub entries: Vec<CardIndexEntry>,
}

impl CardIndex {
    pub fn by_id(&self) -> BTreeMap<&str, Milestone> {
        self.entries
            .iter()
            .map(|e| (e.id.as_str(), e.milestone))
            .collect()
    }
}

/// One finding emitted by [`lint_cards_registry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintFinding {
    pub code: &'static str,
    pub card_id: Option<String>,
    pub message: String,
}

/// Full output of [`lint_cards_registry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageReport {
    pub indexed_cards: usize,
    pub present_cards: Vec<String>,
    pub missing_cards: Vec<CardIndexEntry>,
    pub findings: Vec<LintFinding>,
}

impl CoverageReport {
    pub fn is_ok(&self) -> bool {
        self.findings.is_empty()
    }
}

// ---------------------------------------------------------------------------
// Exact decimal / rational / IEEE-754 arithmetic
// ---------------------------------------------------------------------------

/// Parse an exact rational from a string (`"5/16"`, `"-3/4"`, `"0.3125"`, `"3125e-4"`, `"-0.8"`).
///
/// Rejects commas, percent signs, whitespace, non-numeric tokens, and non-positive denominators.
pub fn parse_exact_rational(raw: &str) -> Result<Rational, String> {
    if raw.is_empty() || raw != raw.trim() {
        return Err(format!(
            "invalid number string {raw:?}: empty or surrounding whitespace"
        ));
    }
    if raw.contains(',') || raw.contains('%') {
        return Err(format!(
            "invalid number string {raw:?}: separators and percent signs are forbidden"
        ));
    }

    if let Some((p_str, q_str)) = raw.split_once('/') {
        if q_str.contains('/') {
            return Err(format!("invalid rational {raw:?}: multiple '/'"));
        }
        let p = parse_signed_digits(p_str)?;
        let q = parse_signed_digits(q_str)?;
        if !q.is_positive() {
            return Err(format!(
                "invalid rational {raw:?}: denominator must be strictly positive"
            ));
        }
        return Rational::new(p, q).map_err(|e| format!("rational {raw:?}: {e}"));
    }

    parse_decimal_string_to_rational(raw)
}

fn parse_signed_digits(raw: &str) -> Result<BigInt, String> {
    if raw.is_empty() {
        return Err("empty integer component".to_owned());
    }
    let (neg, digits) = if let Some(rest) = raw.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = raw.strip_prefix('+') {
        (false, rest)
    } else {
        (false, raw)
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid integer digits {raw:?}"));
    }
    let trimmed = digits.trim_start_matches('0');
    if trimmed.is_empty() {
        return Ok(BigInt::zero());
    }
    let canonical = if neg {
        format!("-{trimmed}")
    } else {
        trimmed.to_owned()
    };
    BigInt::parse_strict(&canonical).map_err(|e| format!("integer {raw:?}: {e}"))
}

fn parse_decimal_string_to_rational(raw: &str) -> Result<Rational, String> {
    let (neg, rest) = if let Some(r) = raw.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = raw.strip_prefix('+') {
        (false, r)
    } else {
        (false, raw)
    };
    if rest.is_empty() {
        return Err(format!("invalid decimal {raw:?}: missing digits"));
    }

    let (mantissa_str, exp_part) = match rest.find(['e', 'E']) {
        Some(idx) => (&rest[..idx], Some(&rest[idx + 1..])),
        None => (rest, None),
    };

    let sci_exp: i64 = match exp_part {
        Some(es) => {
            if es.is_empty() {
                return Err(format!("invalid decimal {raw:?}: empty exponent"));
            }
            let (e_neg, e_digits) = if let Some(r) = es.strip_prefix('-') {
                (true, r)
            } else if let Some(r) = es.strip_prefix('+') {
                (false, r)
            } else {
                (false, es)
            };
            if e_digits.is_empty() || !e_digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!(
                    "invalid decimal {raw:?}: malformed exponent {es:?}"
                ));
            }
            let mag: i64 = e_digits
                .parse()
                .map_err(|_| format!("invalid decimal {raw:?}: exponent overflow"))?;
            if e_neg { -mag } else { mag }
        }
        None => 0,
    };

    let (int_part, frac_part) = match mantissa_str.split_once('.') {
        Some((i, f)) => {
            if f.contains('.') {
                return Err(format!("invalid decimal {raw:?}: multiple decimal points"));
            }
            if i.is_empty() || f.is_empty() {
                return Err(format!(
                    "invalid decimal {raw:?}: digits required on both sides of '.'"
                ));
            }
            (i, f)
        }
        None => (mantissa_str, ""),
    };

    if int_part.is_empty()
        || !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(format!("invalid decimal {raw:?}: non-digit character"));
    }

    let mut combined = String::with_capacity(int_part.len() + frac_part.len());
    combined.push_str(int_part);
    combined.push_str(frac_part);
    let trimmed = combined.trim_start_matches('0');
    if trimmed.is_empty() {
        return Ok(Rational::zero());
    }

    let mantissa =
        BigInt::parse_strict(trimmed).map_err(|e| format!("decimal mantissa {raw:?}: {e}"))?;
    let signed_mantissa = if neg { mantissa.negate() } else { mantissa };

    let total_exp = sci_exp
        .checked_sub(frac_part.len() as i64)
        .ok_or_else(|| format!("decimal {raw:?}: exponent underflow"))?;

    if !(-4000..=4000).contains(&total_exp) {
        return Err(format!(
            "decimal {raw:?}: exponent {total_exp} exceeds safe exact rational range"
        ));
    }

    let ten = BigInt::from_u64(10);
    if total_exp >= 0 {
        let scale = ten
            .pow_u32(total_exp as u32)
            .map_err(|e| format!("decimal {raw:?}: {e}"))?;
        let num = signed_mantissa
            .mul(&scale)
            .map_err(|e| format!("decimal {raw:?}: {e}"))?;
        Rational::new(num, BigInt::one()).map_err(|e| format!("decimal {raw:?}: {e}"))
    } else {
        let scale = ten
            .pow_u32((-total_exp) as u32)
            .map_err(|e| format!("decimal {raw:?}: {e}"))?;
        Rational::new(signed_mantissa, scale).map_err(|e| format!("decimal {raw:?}: {e}"))
    }
}

/// Exact IEEE-754 binary64 -> dyadic `Rational` conversion (zero rounding).
pub fn f64_to_exact_rational(v: f64) -> Result<Rational, String> {
    if !v.is_finite() {
        return Err(format!(
            "non-finite f64 value `{v}` cannot be compared as rational"
        ));
    }
    if v == 0.0 {
        return Ok(Rational::zero());
    }
    let bits = v.to_bits();
    let neg = (bits >> 63) != 0;
    let raw_exp = ((bits >> 52) & 0x7ff) as i32;
    let frac = bits & ((1u64 << 52) - 1);

    let (mantissa, exp2) = if raw_exp == 0 {
        (frac, -1074i32)
    } else {
        ((1u64 << 52) | frac, raw_exp - 1075)
    };

    let mut num = BigInt::from_u64(mantissa);
    let den = if exp2 >= 0 {
        num = num
            .shl_bits(exp2 as usize)
            .map_err(|e| format!("f64 conversion overflow: {e}"))?;
        BigInt::one()
    } else {
        BigInt::one()
            .shl_bits((-exp2) as usize)
            .map_err(|e| format!("f64 conversion overflow: {e}"))?
    };
    if neg {
        num = num.negate();
    }
    Rational::new(num, den).map_err(|e| format!("f64 rational reduction: {e}"))
}

/// Parse a `0x...` IEEE-754 hex bit pattern matching `width` (32 or 64 bits).
pub fn parse_hex_bits(raw: &str, width: u8) -> Result<u64, String> {
    let expected_hex_digits = match width {
        32 => 8usize,
        64 => 16usize,
        other => return Err(format!("invalid bit width `{other}`: expected 32 or 64")),
    };
    let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) else {
        return Err(format!("bit pattern {raw:?} must begin with `0x`"));
    };
    if hex.len() != expected_hex_digits {
        return Err(format!(
            "bit pattern {raw:?} must have exactly {expected_hex_digits} hex digits for width {width}"
        ));
    }
    u64::from_str_radix(hex, 16).map_err(|e| format!("invalid hex bit pattern {raw:?}: {e}"))
}

fn pow10_rational(exp: i32) -> Result<Rational, String> {
    let ten = BigInt::from_u64(10);
    if exp >= 0 {
        let p = ten
            .pow_u32(exp as u32)
            .map_err(|e| format!("10^{exp}: {e}"))?;
        Rational::new(p, BigInt::one()).map_err(|e| format!("10^{exp}: {e}"))
    } else {
        let p = ten
            .pow_u32((-exp) as u32)
            .map_err(|e| format!("10^{exp}: {e}"))?;
        Rational::new(BigInt::one(), p).map_err(|e| format!("10^{exp}: {e}"))
    }
}

/// Validates a `printed` string under `NEG-01` rule 3 and returns `(exact_value, default_sig_figs)`.
///
/// Rejects thousands separators (`"2,000"`), percent signs (`"0.33%"`), prose words,
/// leading zeros (`"00"`), or malformed syntax. Trailing zeros of an integer without a
/// decimal point are not significant (`"2000"` -> 1 significant digit).
pub fn parse_printed_figure(printed: &str) -> Result<(Rational, usize), String> {
    if printed.is_empty() || printed != printed.trim() {
        return Err(format!(
            "malformed `printed` value {printed:?}: empty or whitespace"
        ));
    }
    if printed.contains(',') || printed.contains('%') || printed.contains('/') {
        return Err(format!(
            "malformed `printed` value {printed:?}: bare decimal number required (no ',', '%', or '/')"
        ));
    }
    let body = printed.strip_prefix('-').unwrap_or(printed);
    if body.is_empty() || body.starts_with('+') {
        return Err(format!("malformed `printed` value {printed:?}"));
    }

    let (mantissa, exp_opt) = match body.find(['e', 'E']) {
        Some(idx) => (&body[..idx], Some(&body[idx + 1..])),
        None => (body, None),
    };
    if let Some(es) = exp_opt {
        let ed = es
            .strip_prefix('-')
            .or_else(|| es.strip_prefix('+'))
            .unwrap_or(es);
        if ed.is_empty() || !ed.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("malformed exponent in `printed` {printed:?}"));
        }
    }

    let (int_part, frac_opt) = match mantissa.split_once('.') {
        Some((i, f)) => {
            if f.contains('.') || i.is_empty() || f.is_empty() {
                return Err(format!("malformed decimal point in `printed` {printed:?}"));
            }
            (i, Some(f))
        }
        None => (mantissa, None),
    };

    if int_part.is_empty() || !int_part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("malformed integer part in `printed` {printed:?}"));
    }
    if int_part.len() > 1 && int_part.starts_with('0') {
        return Err(format!("leading zero in `printed` {printed:?}"));
    }
    if let Some(f) = frac_opt
        && !f.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(format!(
            "malformed fractional part in `printed` {printed:?}"
        ));
    }

    let sig_figs = match frac_opt {
        Some(f) => {
            let mut all_digits = String::with_capacity(int_part.len() + f.len());
            all_digits.push_str(int_part);
            all_digits.push_str(f);
            let stripped = all_digits.trim_start_matches('0');
            if stripped.is_empty() {
                1usize
            } else {
                stripped.len()
            }
        }
        None => {
            let stripped = int_part.trim_end_matches('0');
            if stripped.is_empty() {
                1usize
            } else {
                stripped.len()
            }
        }
    };

    let rat = parse_decimal_string_to_rational(printed)?;
    Ok((rat, sig_figs))
}

/// Round an exact `Rational` to `sig_figs` significant decimal digits using exact
/// round-half-to-even (banker's rounding, zero floating point).
pub fn round_rational_half_even(val: &Rational, sig_figs: usize) -> Result<Rational, String> {
    if sig_figs == 0 {
        return Err("significant digit count must be >= 1".to_owned());
    }
    if val.is_zero() {
        return Ok(Rational::zero());
    }

    let neg = val.is_negative();
    let abs_val = val.abs();

    // Find exact decimal exponent k such that 10^k <= abs_val < 10^(k+1).
    let mut k: i32 = 0;
    while abs_val >= pow10_rational(k + 1)? {
        k += 1;
        if k > 2000 {
            return Err("exponent overflow during rounding".to_owned());
        }
    }
    while abs_val < pow10_rational(k)? {
        k -= 1;
        if k < -2000 {
            return Err("exponent underflow during rounding".to_owned());
        }
    }

    let place_exp = k - (sig_figs as i32 - 1);
    let scale_inv = pow10_rational(-place_exp)?;
    let scaled = abs_val
        .mul(&scale_inv)
        .map_err(|e| format!("scaling for rounding: {e}"))?;

    let (q, rem) = scaled
        .num()
        .div_rem_trunc(scaled.den())
        .map_err(|e| format!("rounding division: {e}"))?;
    let twice_rem = rem
        .add(&rem)
        .map_err(|e| format!("rounding tie check: {e}"))?;

    let q_rounded = match twice_rem.cmp(scaled.den()) {
        std::cmp::Ordering::Less => q,
        std::cmp::Ordering::Greater => q
            .add(&BigInt::one())
            .map_err(|e| format!("rounding increment: {e}"))?,
        std::cmp::Ordering::Equal => {
            // Exact halfway tie -> round to even.
            let is_odd = (q.limbs().first().copied().unwrap_or(0) & 1) != 0;
            if is_odd {
                q.add(&BigInt::one())
                    .map_err(|e| format!("half-even increment: {e}"))?
            } else {
                q
            }
        }
    };

    let signed_q = if neg { q_rounded.negate() } else { q_rounded };
    let q_rat = Rational::new(signed_q, BigInt::one()).map_err(|e| format!("rounded int: {e}"))?;
    let place = pow10_rational(place_exp)?;
    q_rat
        .mul(&place)
        .map_err(|e| format!("reconstructing rounded rational: {e}"))
}

fn verify_printed_matches(
    output_name: &str,
    value: &Rational,
    printed: &str,
    printed_sig: Option<usize>,
) -> Result<(), CardError> {
    let (printed_rat, inferred_sig) = parse_printed_figure(printed).map_err(|msg| {
        CardError::new(
            CardErrorKind::MalformedPrinted,
            format!("output[{output_name}].printed"),
            msg,
        )
    })?;
    let digits = match printed_sig {
        Some(0) => {
            return Err(CardError::new(
                CardErrorKind::MalformedPrinted,
                format!("output[{output_name}].printed_sig"),
                "printed_sig must be >= 1",
            ));
        }
        Some(s) => s,
        None => inferred_sig,
    };

    let rounded = round_rational_half_even(value, digits).map_err(|msg| {
        CardError::new(
            CardErrorKind::PrintedMismatch,
            format!("output[{output_name}].printed"),
            msg,
        )
    })?;

    if rounded != printed_rat {
        return Err(CardError::new(
            CardErrorKind::PrintedMismatch,
            format!("output[{output_name}].printed"),
            format!(
                "value {} rounded half-to-even to {digits} significant digit(s) is {}, which disagrees with printed `{printed}` ({})",
                value.to_slash_string(),
                rounded.to_slash_string(),
                printed_rat.to_slash_string(),
            ),
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// TOML loader & rules 1..8 validator
// ---------------------------------------------------------------------------

/// Inspect the source line of a `TomlErrorKind::OutsideSubset` parse failure to detect
/// float literals and report the offending field name distinctly (`NEG-01` rule 1 & AC2).
fn classify_toml_parse_error(bytes: &[u8], err: &toml::TomlError) -> CardError {
    let msg = err.to_string();
    let lower = msg.to_ascii_lowercase();
    if matches!(err.kind, TomlErrorKind::OutsideSubset(_)) && lower.contains("float") {
        let field =
            extract_field_name_at_line(bytes, err.line).unwrap_or_else(|| "value".to_owned());
        return CardError::new(
            CardErrorKind::FloatLiteral,
            field,
            format!(
                "float literal forbidden in frob.card/1 (write numbers as exact strings): {msg}"
            ),
        );
    }
    CardError::new(CardErrorKind::TomlSyntax, "toml", msg)
}

fn extract_field_name_at_line(bytes: &[u8], line_1based: u32) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let line = text.lines().nth(line_1based.saturating_sub(1) as usize)?;
    let eq_idx = line.find('=')?;
    let lhs = line[..eq_idx].trim();
    // Handle inline tables like `[[input]] name = "R0" value = 0.20` by scanning left of `=`.
    let key = lhs
        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .find(|tok| !tok.is_empty())?;
    Some(key.to_owned())
}

fn parse_string_list(
    fields: &mut Fields,
    key: &str,
    ctx: &str,
    allow_empty: bool,
) -> Result<Vec<String>, CardError> {
    let arr = fields.require_array(key).map_err(|e| {
        CardError::new(
            CardErrorKind::MissingField,
            format!("{ctx}.{key}"),
            e.to_string(),
        )
    })?;
    let mut out = Vec::with_capacity(arr.len());
    for (i, sp) in arr.into_iter().enumerate() {
        match sp.value {
            Value::Str(s) => out.push(s),
            other => {
                return Err(fields.fail(CardError::new(
                    CardErrorKind::InvalidEnum,
                    format!("{ctx}.{key}[{i}]"),
                    format!("expected string, got {}", other.type_name()),
                )));
            }
        }
    }
    if !allow_empty && out.is_empty() {
        return Err(fields.fail(CardError::new(
            CardErrorKind::MissingField,
            format!("{ctx}.{key}"),
            "array must not be empty",
        )));
    }
    Ok(out)
}

fn parse_input_row(idx: usize, tbl: Table) -> Result<Quantity, CardError> {
    let ctx = format!("input[{idx}]");
    let mut f = Fields::new(tbl, ctx.clone());

    let name = f.require_str("name").map_err(|e| {
        CardError::new(
            CardErrorKind::MissingField,
            format!("{ctx}.name"),
            e.to_string(),
        )
    })?;
    if name.trim().is_empty() {
        return Err(f.fail(CardError::new(
            CardErrorKind::MissingField,
            format!("{ctx}.name"),
            "input name must not be empty",
        )));
    }

    let raw_value = f.require_str("value").map_err(|e| {
        CardError::new(
            CardErrorKind::InvalidNumber,
            format!("input[{name}].value"),
            format!("input numbers must be exact strings: {e}"),
        )
    })?;
    let value = Exact::parse_rational(&raw_value).map_err(|msg| {
        f.fail(CardError::new(
            CardErrorKind::InvalidNumber,
            format!("input[{name}].value"),
            msg,
        ))
    })?;

    let unit = f.require_str("unit").map_err(|e| {
        CardError::new(
            CardErrorKind::MissingField,
            format!("input[{name}].unit"),
            e.to_string(),
        )
    })?;

    let tag_raw = f.require_str("tag").map_err(|e| {
        CardError::new(
            CardErrorKind::MissingField,
            format!("input[{name}].tag"),
            e.to_string(),
        )
    })?;
    let tag = InputTag::parse(&tag_raw).ok_or_else(|| {
        f.fail(CardError::new(
            CardErrorKind::InvalidEnum,
            format!("input[{name}].tag"),
            format!("invalid input tag `{tag_raw}` (expected `illustrative` or `FACT`)"),
        ))
    })?;

    let source = f.opt_str("source").map_err(|e| {
        CardError::new(
            CardErrorKind::InvalidEnum,
            format!("input[{name}].source"),
            e.to_string(),
        )
    })?;
    let reread = f.opt_str("reread").map_err(|e| {
        CardError::new(
            CardErrorKind::InvalidEnum,
            format!("input[{name}].reread"),
            e.to_string(),
        )
    })?;

    f.finish().map_err(|e| {
        CardError::new(
            CardErrorKind::UnknownField,
            format!("input[{name}]"),
            e.to_string(),
        )
    })?;

    if tag == InputTag::Fact {
        if source.as_deref().unwrap_or("").trim().is_empty() {
            return Err(CardError::new(
                CardErrorKind::FactMissingSource,
                format!("input[{name}].source"),
                format!("FACT input `{name}` requires a non-empty `source` register reference"),
            ));
        }
        if reread.as_deref().unwrap_or("").trim().is_empty() {
            return Err(CardError::new(
                CardErrorKind::FactMissingReread,
                format!("input[{name}].reread"),
                format!(
                    "FACT input `{name}` requires `reread` (`pending` or a dated reading mark)"
                ),
            ));
        }
    }

    Ok(Quantity {
        name,
        raw_value,
        value,
        unit,
        tag,
        source,
        reread,
    })
}

fn parse_output_value(
    name: &str,
    val: Value,
    tol_kind: TolKind,
    width: Option<u8>,
    is_token: bool,
) -> Result<Exact, CardError> {
    let field = format!("output[{name}].value");
    match val {
        Value::Str(s) => {
            if tol_kind == TolKind::Bits {
                let w = width.ok_or_else(|| {
                    CardError::new(
                        CardErrorKind::InvalidBits,
                        format!("output[{name}].width"),
                        "tol_kind = `bits` requires `width = 32` or `64`",
                    )
                })?;
                let bits = parse_hex_bits(&s, w)
                    .map_err(|msg| CardError::new(CardErrorKind::InvalidBits, &field, msg))?;
                return Ok(Exact::Bits { width: w, bits });
            }
            if is_token {
                if tol_kind != TolKind::Exact {
                    return Err(CardError::new(
                        CardErrorKind::InvalidTolerance,
                        format!("output[{name}].tol_kind"),
                        "token output must use tol_kind = `exact`",
                    ));
                }
                if s.trim().is_empty() {
                    return Err(CardError::new(
                        CardErrorKind::InvalidNumber,
                        &field,
                        "token value must not be empty",
                    ));
                }
                return Ok(Exact::Token(s));
            }
            // If exact tolerance and string is not parseable as a number, allow token ONLY when
            // explicitly a non-numeric verdict/label (Rule 7) and unprinted = true.
            match parse_exact_rational(&s) {
                Ok(r) => {
                    if tol_kind == TolKind::Count {
                        if !r.den().is_one() {
                            return Err(CardError::new(
                                CardErrorKind::InvalidNumber,
                                &field,
                                format!("count output `{name}` must be an integer, got `{s}`"),
                            ));
                        }
                        let n: i64 = r.num().to_decimal_string().parse().map_err(|_| {
                            CardError::new(
                                CardErrorKind::InvalidNumber,
                                &field,
                                format!("count output `{name}` integer `{s}` out of i64 range"),
                            )
                        })?;
                        Ok(Exact::Count(n))
                    } else {
                        Ok(Exact::Rational(r))
                    }
                }
                Err(num_err) => {
                    if tol_kind == TolKind::Exact && is_valid_token_literal(&s) {
                        Ok(Exact::Token(s))
                    } else {
                        Err(CardError::new(
                            CardErrorKind::InvalidNumber,
                            &field,
                            num_err,
                        ))
                    }
                }
            }
        }
        Value::Array(items) => {
            if items.is_empty() {
                return Err(CardError::new(
                    CardErrorKind::InvalidNumber,
                    &field,
                    "vector/matrix output must not be empty",
                ));
            }
            match &items[0].value {
                Value::Str(_) => {
                    let mut vec = Vec::with_capacity(items.len());
                    for (i, sp) in items.into_iter().enumerate() {
                        match sp.value {
                            Value::Str(s) => {
                                let r = parse_exact_rational(&s).map_err(|msg| {
                                    CardError::new(
                                        CardErrorKind::InvalidNumber,
                                        format!("{field}[{i}]"),
                                        msg,
                                    )
                                })?;
                                vec.push(r);
                            }
                            other => {
                                return Err(CardError::new(
                                    CardErrorKind::InvalidNumber,
                                    format!("{field}[{i}]"),
                                    format!(
                                        "vector elements must be strings, got {}",
                                        other.type_name()
                                    ),
                                ));
                            }
                        }
                    }
                    Ok(Exact::Vector(vec))
                }
                Value::Array(_) => {
                    let mut mat = Vec::with_capacity(items.len());
                    let mut expected_cols: Option<usize> = None;
                    for (r_idx, row_sp) in items.into_iter().enumerate() {
                        let Value::Array(cols) = row_sp.value else {
                            return Err(CardError::new(
                                CardErrorKind::InvalidNumber,
                                format!("{field}[{r_idx}]"),
                                "matrix rows must be arrays",
                            ));
                        };
                        if cols.is_empty() {
                            return Err(CardError::new(
                                CardErrorKind::InvalidNumber,
                                format!("{field}[{r_idx}]"),
                                "matrix rows must not be empty",
                            ));
                        }
                        if let Some(ec) = expected_cols
                            && cols.len() != ec
                        {
                            return Err(CardError::new(
                                CardErrorKind::InvalidNumber,
                                format!("{field}[{r_idx}]"),
                                format!("ragged matrix: expected {ec} columns, got {}", cols.len()),
                            ));
                        }
                        expected_cols = Some(cols.len());
                        let mut row_vals = Vec::with_capacity(cols.len());
                        for (c_idx, cell_sp) in cols.into_iter().enumerate() {
                            match cell_sp.value {
                                Value::Str(s) => {
                                    let r = parse_exact_rational(&s).map_err(|msg| {
                                        CardError::new(
                                            CardErrorKind::InvalidNumber,
                                            format!("{field}[{r_idx}][{c_idx}]"),
                                            msg,
                                        )
                                    })?;
                                    row_vals.push(r);
                                }
                                other => {
                                    return Err(CardError::new(
                                        CardErrorKind::InvalidNumber,
                                        format!("{field}[{r_idx}][{c_idx}]"),
                                        format!(
                                            "matrix entries must be strings, got {}",
                                            other.type_name()
                                        ),
                                    ));
                                }
                            }
                        }
                        mat.push(row_vals);
                    }
                    Ok(Exact::Matrix(mat))
                }
                other => Err(CardError::new(
                    CardErrorKind::InvalidNumber,
                    &field,
                    format!(
                        "array output must contain number strings or row arrays, got {}",
                        other.type_name()
                    ),
                )),
            }
        }
        other => Err(CardError::new(
            CardErrorKind::InvalidNumber,
            &field,
            format!(
                "output value must be a string or array of strings, got {}",
                other.type_name()
            ),
        )),
    }
}

fn is_valid_token_literal(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':' | b'/'))
}

fn parse_output_row(idx: usize, tbl: Table) -> Result<Golden, CardError> {
    let ctx = format!("output[{idx}]");
    let mut f = Fields::new(tbl, ctx.clone());

    let name = f.require_str("name").map_err(|e| {
        CardError::new(
            CardErrorKind::MissingField,
            format!("{ctx}.name"),
            e.to_string(),
        )
    })?;
    if name.trim().is_empty() {
        return Err(f.fail(CardError::new(
            CardErrorKind::MissingField,
            format!("{ctx}.name"),
            "output name must not be empty",
        )));
    }

    let raw_value = f.take("value").ok_or_else(|| {
        f.fail(CardError::new(
            CardErrorKind::MissingField,
            format!("output[{name}].value"),
            format!("missing required key `value` in output `{name}`"),
        ))
    })?;

    let unit = f
        .opt_str("unit")
        .map_err(|e| {
            CardError::new(
                CardErrorKind::InvalidEnum,
                format!("output[{name}].unit"),
                e.to_string(),
            )
        })?
        .unwrap_or_default();

    let tol_kind_raw = f.require_str("tol_kind").map_err(|e| {
        CardError::new(
            CardErrorKind::MissingField,
            format!("output[{name}].tol_kind"),
            e.to_string(),
        )
    })?;
    let tol_kind = TolKind::parse(&tol_kind_raw).ok_or_else(|| {
        f.fail(CardError::new(
            CardErrorKind::InvalidTolerance,
            format!("output[{name}].tol_kind"),
            format!("invalid tol_kind `{tol_kind_raw}` (expected exact, count, bits, rel, or abs)"),
        ))
    })?;

    let tol_str = f.opt_str("tol").map_err(|e| {
        CardError::new(
            CardErrorKind::InvalidTolerance,
            format!("output[{name}].tol"),
            e.to_string(),
        )
    })?;
    let width_i64 = f.opt_int("width").map_err(|e| {
        CardError::new(
            CardErrorKind::InvalidBits,
            format!("output[{name}].width"),
            e.to_string(),
        )
    })?;
    let width = match width_i64 {
        Some(32) => Some(32u8),
        Some(64) => Some(64u8),
        Some(other) => {
            return Err(f.fail(CardError::new(
                CardErrorKind::InvalidBits,
                format!("output[{name}].width"),
                format!("width must be 32 or 64, got {other}"),
            )));
        }
        None => None,
    };

    let printed = f.opt_str("printed").map_err(|e| {
        CardError::new(
            CardErrorKind::MalformedPrinted,
            format!("output[{name}].printed"),
            e.to_string(),
        )
    })?;
    let printed_sig = match f.opt_int("printed_sig").map_err(|e| {
        CardError::new(
            CardErrorKind::MalformedPrinted,
            format!("output[{name}].printed_sig"),
            e.to_string(),
        )
    })? {
        Some(v) if v >= 1 => Some(v as usize),
        Some(other) => {
            return Err(f.fail(CardError::new(
                CardErrorKind::MalformedPrinted,
                format!("output[{name}].printed_sig"),
                format!("printed_sig must be >= 1, got {other}"),
            )));
        }
        None => None,
    };
    let unprinted = f
        .opt_bool("unprinted")
        .map_err(|e| {
            CardError::new(
                CardErrorKind::InvalidEnum,
                format!("output[{name}].unprinted"),
                e.to_string(),
            )
        })?
        .unwrap_or(false);

    let kind_hint = f.opt_str("kind").map_err(|e| {
        CardError::new(
            CardErrorKind::InvalidEnum,
            format!("output[{name}].kind"),
            e.to_string(),
        )
    })?;
    let is_token_hint = matches!(kind_hint.as_deref(), Some("token"));
    if let Some(ref kh) = kind_hint
        && !matches!(
            kh.as_str(),
            "number" | "token" | "bits" | "vector" | "matrix"
        )
    {
        return Err(f.fail(CardError::new(
            CardErrorKind::InvalidEnum,
            format!("output[{name}].kind"),
            format!("invalid output kind `{kh}`"),
        )));
    }

    f.finish().map_err(|e| {
        CardError::new(
            CardErrorKind::UnknownField,
            format!("output[{name}]"),
            e.to_string(),
        )
    })?;

    // Rule 7: `unprinted = true` XOR `printed` present.
    match (unprinted, printed.as_ref()) {
        (true, Some(_)) => {
            return Err(CardError::new(
                CardErrorKind::UnprintedWithPrinted,
                format!("output[{name}].printed"),
                format!("output `{name}` sets both `unprinted = true` and `printed`"),
            ));
        }
        (false, None) => {
            return Err(CardError::new(
                CardErrorKind::MissingPrinted,
                format!("output[{name}].printed"),
                format!("output `{name}` must set either `printed` or `unprinted = true`"),
            ));
        }
        _ => {}
    }

    let tol = match tol_kind {
        TolKind::Rel | TolKind::Abs => {
            let raw_tol = tol_str.ok_or_else(|| {
                CardError::new(
                    CardErrorKind::InvalidTolerance,
                    format!("output[{name}].tol"),
                    format!("tol_kind = `{}` requires `tol`", tol_kind.as_str()),
                )
            })?;
            let r = parse_exact_rational(&raw_tol).map_err(|msg| {
                CardError::new(
                    CardErrorKind::InvalidTolerance,
                    format!("output[{name}].tol"),
                    msg,
                )
            })?;
            if !r.is_positive() {
                return Err(CardError::new(
                    CardErrorKind::InvalidTolerance,
                    format!("output[{name}].tol"),
                    format!("tolerance must be strictly positive, got `{raw_tol}`"),
                ));
            }
            Some(r)
        }
        TolKind::Exact | TolKind::Count | TolKind::Bits => {
            if let Some(raw_tol) = tol_str {
                let r = parse_exact_rational(&raw_tol).map_err(|msg| {
                    CardError::new(
                        CardErrorKind::InvalidTolerance,
                        format!("output[{name}].tol"),
                        msg,
                    )
                })?;
                if !r.is_zero() {
                    return Err(CardError::new(
                        CardErrorKind::InvalidTolerance,
                        format!("output[{name}].tol"),
                        format!(
                            "tol_kind = `{}` cannot carry non-zero tol `{raw_tol}`",
                            tol_kind.as_str()
                        ),
                    ));
                }
            }
            None
        }
    };

    let value = parse_output_value(&name, raw_value.value, tol_kind, width, is_token_hint)?;

    if let Some(ref printed_str) = printed {
        match &value {
            Exact::Rational(r) => verify_printed_matches(&name, r, printed_str, printed_sig)?,
            Exact::Count(n) => {
                let r = Rational::from_i64(*n);
                verify_printed_matches(&name, &r, printed_str, printed_sig)?;
            }
            Exact::Token(_) | Exact::Bits { .. } | Exact::Vector(_) | Exact::Matrix(_) => {
                return Err(CardError::new(
                    CardErrorKind::MalformedPrinted,
                    format!("output[{name}].printed"),
                    "non-scalar output (token, bits, vector, matrix) must set `unprinted = true` instead of `printed`",
                ));
            }
        }
    }

    Ok(Golden {
        name,
        value,
        unit,
        printed,
        printed_sig,
        unprinted,
        tol_kind,
        tol,
        width,
    })
}

fn parse_control_row(idx: usize, tbl: Table) -> Result<Control, CardError> {
    let ctx = format!("control[{idx}]");
    let mut f = Fields::new(tbl, ctx.clone());
    let name = f.require_str("name").map_err(|e| {
        CardError::new(
            CardErrorKind::MissingField,
            format!("{ctx}.name"),
            e.to_string(),
        )
    })?;
    let defect = f.require_str("defect").map_err(|e| {
        CardError::new(
            CardErrorKind::MissingField,
            format!("control[{name}].defect"),
            e.to_string(),
        )
    })?;
    let expect = f.require_str("expect").map_err(|e| {
        CardError::new(
            CardErrorKind::MissingField,
            format!("control[{name}].expect"),
            e.to_string(),
        )
    })?;
    f.finish().map_err(|e| {
        CardError::new(
            CardErrorKind::UnknownField,
            format!("control[{name}]"),
            e.to_string(),
        )
    })?;
    if name.trim().is_empty() || defect.trim().is_empty() || expect.trim().is_empty() {
        return Err(CardError::new(
            CardErrorKind::MissingField,
            format!("control[{name}]"),
            "control name, defect, and expect must all be non-empty",
        ));
    }
    Ok(Control {
        name,
        defect,
        expect,
    })
}

fn parse_mechanism_row(idx: usize, tbl: Table) -> Result<MechanismCheckSpec, CardError> {
    let ctx = format!("mechanism[{idx}]");
    let mut f = Fields::new(tbl, ctx.clone());
    let name = f.require_str("name").map_err(|e| {
        CardError::new(
            CardErrorKind::MissingField,
            format!("{ctx}.name"),
            e.to_string(),
        )
    })?;
    let ms_raw = f.require_str("first_milestone").map_err(|e| {
        CardError::new(
            CardErrorKind::MissingField,
            format!("mechanism[{name}].first_milestone"),
            e.to_string(),
        )
    })?;
    let first_milestone = Milestone::parse(&ms_raw).ok_or_else(|| {
        f.fail(CardError::new(
            CardErrorKind::InvalidEnum,
            format!("mechanism[{name}].first_milestone"),
            format!("invalid milestone `{ms_raw}`"),
        ))
    })?;
    f.finish().map_err(|e| {
        CardError::new(
            CardErrorKind::UnknownField,
            format!("mechanism[{name}]"),
            e.to_string(),
        )
    })?;
    Ok(MechanismCheckSpec {
        name,
        first_milestone,
    })
}

fn parse_surface_row(idx: usize, tbl: Table) -> Result<SurfaceSpec, CardError> {
    let ctx = format!("surface[{idx}]");
    let mut f = Fields::new(tbl, ctx.clone());
    let verb = f.require_str("verb").map_err(|e| {
        CardError::new(
            CardErrorKind::MissingField,
            format!("{ctx}.verb"),
            e.to_string(),
        )
    })?;
    let ms_raw = f.require_str("first_milestone").map_err(|e| {
        CardError::new(
            CardErrorKind::MissingField,
            format!("surface[{verb}].first_milestone"),
            e.to_string(),
        )
    })?;
    let first_milestone = Milestone::parse(&ms_raw).ok_or_else(|| {
        f.fail(CardError::new(
            CardErrorKind::InvalidEnum,
            format!("surface[{verb}].first_milestone"),
            format!("invalid milestone `{ms_raw}`"),
        ))
    })?;
    let args = parse_string_list(&mut f, "args", &format!("surface[{verb}]"), true)?;

    let mut map = BTreeMap::new();
    if let Some(map_tbl) = f.opt_table("map").map_err(|e| {
        CardError::new(
            CardErrorKind::InvalidEnum,
            format!("surface[{verb}].map"),
            e.to_string(),
        )
    })? {
        for (k, sp) in map_tbl.into_inner() {
            match sp.value {
                Value::Str(s) => {
                    map.insert(k, s);
                }
                other => {
                    return Err(f.fail(CardError::new(
                        CardErrorKind::InvalidEnum,
                        format!("surface[{verb}].map.{k}"),
                        format!("expected string pointer, got {}", other.type_name()),
                    )));
                }
            }
        }
    }

    let expect = if let Some(exp_tbl) = f.opt_table("expect").map_err(|e| {
        CardError::new(
            CardErrorKind::InvalidEnum,
            format!("surface[{verb}].expect"),
            e.to_string(),
        )
    })? {
        let mut ef = Fields::new(exp_tbl, format!("surface[{verb}].expect"));
        let exit = ef.require_int("exit").map_err(|e| {
            CardError::new(
                CardErrorKind::MissingField,
                format!("surface[{verb}].expect.exit"),
                e.to_string(),
            )
        })?;
        let refusal = ef.opt_str("refusal").map_err(|e| {
            CardError::new(
                CardErrorKind::InvalidEnum,
                format!("surface[{verb}].expect.refusal"),
                e.to_string(),
            )
        })?;
        ef.finish().map_err(|e| {
            CardError::new(
                CardErrorKind::UnknownField,
                format!("surface[{verb}].expect"),
                e.to_string(),
            )
        })?;
        Some(SurfaceExpect { exit, refusal })
    } else {
        None
    };

    f.finish().map_err(|e| {
        CardError::new(
            CardErrorKind::UnknownField,
            format!("surface[{verb}]"),
            e.to_string(),
        )
    })?;

    Ok(SurfaceSpec {
        verb,
        first_milestone,
        args,
        map,
        expect,
    })
}

/// Parse and validate a `frob.card/1` TOML document from raw bytes (`NEG-01` rules 1..8).
///
/// Pure function of `bytes` (determinism class D0).
pub fn parse_card_bytes(bytes: &[u8], expected_stem: Option<&str>) -> Result<Card, CardError> {
    let root = toml::parse(bytes).map_err(|e| classify_toml_parse_error(bytes, &e))?;
    let mut top = Fields::new(root, "card");

    let schema = top
        .require_str("schema")
        .map_err(|e| CardError::new(CardErrorKind::MissingField, "schema", e.to_string()))?;
    if schema != CARD_SCHEMA {
        return Err(top.fail(CardError::new(
            CardErrorKind::SchemaMismatch,
            "schema",
            format!("expected schema `{CARD_SCHEMA}`, got `{schema}`"),
        )));
    }

    let id_str = top
        .require_str("id")
        .map_err(|e| CardError::new(CardErrorKind::MissingField, "id", e.to_string()))?;
    if let Some(stem) = expected_stem
        && id_str != stem
    {
        return Err(top.fail(CardError::new(
            CardErrorKind::IdStemMismatch,
            "id",
            format!("card id `{id_str}` does not match file stem `{stem}`"),
        )));
    }

    let title = top
        .require_str("title")
        .map_err(|e| CardError::new(CardErrorKind::MissingField, "title", e.to_string()))?;
    let owner_crate = top
        .require_str("owner_crate")
        .map_err(|e| CardError::new(CardErrorKind::MissingField, "owner_crate", e.to_string()))?;

    let ms_raw = top.require_str("first_milestone").map_err(|e| {
        CardError::new(
            CardErrorKind::MissingField,
            "first_milestone",
            e.to_string(),
        )
    })?;
    let first_milestone = Milestone::parse(&ms_raw).ok_or_else(|| {
        top.fail(CardError::new(
            CardErrorKind::InvalidEnum,
            "first_milestone",
            format!("invalid milestone `{ms_raw}`"),
        ))
    })?;

    let arith_raw = top
        .require_str("arithmetic")
        .map_err(|e| CardError::new(CardErrorKind::MissingField, "arithmetic", e.to_string()))?;
    let arithmetic = ArithmeticKind::parse(&arith_raw).ok_or_else(|| {
        top.fail(CardError::new(
            CardErrorKind::InvalidEnum,
            "arithmetic",
            format!("invalid arithmetic `{arith_raw}` (expected illustrative, exact, or mixed)"),
        ))
    })?;

    let supports = parse_string_list(&mut top, "supports", "card", false)?;
    let intuition = top
        .require_str("intuition")
        .map_err(|e| CardError::new(CardErrorKind::MissingField, "intuition", e.to_string()))?;
    let assumptions = parse_string_list(&mut top, "assumptions", "card", false)?;
    let flip = parse_string_list(&mut top, "flip", "card", false)?;

    let raw_inputs = top
        .require_array("input")
        .map_err(|e| CardError::new(CardErrorKind::MissingField, "input", e.to_string()))?;
    let raw_outputs = top
        .require_array("output")
        .map_err(|e| CardError::new(CardErrorKind::MissingField, "output", e.to_string()))?;
    let raw_controls = top
        .opt_array("control")
        .map_err(|e| CardError::new(CardErrorKind::MissingControl, "control", e.to_string()))?
        .unwrap_or_default();
    let raw_mechanisms = top
        .opt_array("mechanism")
        .map_err(|e| CardError::new(CardErrorKind::InvalidEnum, "mechanism", e.to_string()))?
        .unwrap_or_default();
    let raw_surfaces = top
        .opt_array("surface")
        .map_err(|e| CardError::new(CardErrorKind::InvalidEnum, "surface", e.to_string()))?
        .unwrap_or_default();

    top.finish()
        .map_err(|e| CardError::new(CardErrorKind::UnknownField, "card", e.to_string()))?;

    let mut inputs = Vec::with_capacity(raw_inputs.len());
    let mut input_names = BTreeSet::new();
    for (idx, sp) in raw_inputs.into_iter().enumerate() {
        let Value::Table(tbl) = sp.value else {
            return Err(CardError::new(
                CardErrorKind::InvalidEnum,
                format!("input[{idx}]"),
                "expected table",
            ));
        };
        let q = parse_input_row(idx, tbl)?;
        if !input_names.insert(q.name.clone()) {
            return Err(CardError::new(
                CardErrorKind::DuplicateName,
                format!("input[{}].name", q.name),
                format!("duplicate input name `{}`", q.name),
            ));
        }
        inputs.push(q);
    }

    let mut outputs = Vec::with_capacity(raw_outputs.len());
    let mut output_names = BTreeSet::new();
    for (idx, sp) in raw_outputs.into_iter().enumerate() {
        let Value::Table(tbl) = sp.value else {
            return Err(CardError::new(
                CardErrorKind::InvalidEnum,
                format!("output[{idx}]"),
                "expected table",
            ));
        };
        let g = parse_output_row(idx, tbl)?;
        if !output_names.insert(g.name.clone()) {
            return Err(CardError::new(
                CardErrorKind::DuplicateName,
                format!("output[{}].name", g.name),
                format!("duplicate output name `{}`", g.name),
            ));
        }
        outputs.push(g);
    }
    if outputs.is_empty() {
        return Err(CardError::new(
            CardErrorKind::MissingField,
            "output",
            "card must declare at least one [[output]]",
        ));
    }

    if raw_controls.is_empty() {
        return Err(CardError::new(
            CardErrorKind::MissingControl,
            "control",
            "card must declare at least one [[control]] planted defect (NEG-01 rule 5)",
        ));
    }
    let mut controls = Vec::with_capacity(raw_controls.len());
    let mut control_names = BTreeSet::new();
    for (idx, sp) in raw_controls.into_iter().enumerate() {
        let Value::Table(tbl) = sp.value else {
            return Err(CardError::new(
                CardErrorKind::InvalidEnum,
                format!("control[{idx}]"),
                "expected table",
            ));
        };
        let c = parse_control_row(idx, tbl)?;
        if !control_names.insert(c.name.clone()) {
            return Err(CardError::new(
                CardErrorKind::DuplicateName,
                format!("control[{}].name", c.name),
                format!("duplicate control name `{}`", c.name),
            ));
        }
        controls.push(c);
    }

    let mut mechanisms = Vec::with_capacity(raw_mechanisms.len());
    let mut mech_names = BTreeSet::new();
    for (idx, sp) in raw_mechanisms.into_iter().enumerate() {
        let Value::Table(tbl) = sp.value else {
            return Err(CardError::new(
                CardErrorKind::InvalidEnum,
                format!("mechanism[{idx}]"),
                "expected table",
            ));
        };
        let m = parse_mechanism_row(idx, tbl)?;
        if m.first_milestone < first_milestone {
            return Err(CardError::new(
                CardErrorKind::MilestoneOrder,
                format!("mechanism[{}].first_milestone", m.name),
                format!(
                    "mechanism `{}` first_milestone ({}) precedes card first_milestone ({first_milestone})",
                    m.name, m.first_milestone
                ),
            ));
        }
        if !mech_names.insert(m.name.clone()) {
            return Err(CardError::new(
                CardErrorKind::DuplicateName,
                format!("mechanism[{}].name", m.name),
                format!("duplicate mechanism name `{}`", m.name),
            ));
        }
        mechanisms.push(m);
    }

    let mut surfaces = Vec::with_capacity(raw_surfaces.len());
    for (idx, sp) in raw_surfaces.into_iter().enumerate() {
        let Value::Table(tbl) = sp.value else {
            return Err(CardError::new(
                CardErrorKind::InvalidEnum,
                format!("surface[{idx}]"),
                "expected table",
            ));
        };
        let s = parse_surface_row(idx, tbl)?;
        if s.first_milestone < first_milestone {
            return Err(CardError::new(
                CardErrorKind::MilestoneOrder,
                format!("surface[{}].first_milestone", s.verb),
                format!(
                    "surface `{}` first_milestone ({}) precedes card first_milestone ({first_milestone})",
                    s.verb, s.first_milestone
                ),
            ));
        }
        surfaces.push(s);
    }

    Ok(Card {
        schema,
        id: CardId(id_str),
        title,
        owner_crate,
        first_milestone,
        arithmetic,
        supports,
        intuition,
        assumptions,
        flip,
        inputs,
        outputs,
        controls,
        mechanisms,
        surfaces,
    })
}

/// Locate repository root relative to `CARGO_MANIFEST_DIR`.
pub fn default_repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Load a worked card by ID from `registries/cards/<id>.toml` (`NEG-01` Loader API).
pub fn load(id: &str) -> Result<Card, CardError> {
    let path = default_repo_root()
        .join(CARDS_DIR_REL)
        .join(format!("{id}.toml"));
    load_from_path(&path)
}

/// Load and validate a worked card from an explicit path, enforcing `id == file stem`.
pub fn load_from_path(path: &Path) -> Result<Card, CardError> {
    let stem = path.file_stem().and_then(|s| s.to_str());
    let bytes = fs::read(path).map_err(|e| {
        CardError::new(
            CardErrorKind::Io,
            "path",
            format!("failed reading {}: {e}", path.display()),
        )
    })?;
    parse_card_bytes(&bytes, stem)
}

// ---------------------------------------------------------------------------
// Golden comparison (`check`)
// ---------------------------------------------------------------------------

fn compare_rational_pair(
    got: &Rational,
    golden: &Rational,
    tol_kind: TolKind,
    tol: Option<&Rational>,
) -> Result<(bool, String), String> {
    match tol_kind {
        TolKind::Exact => Ok((got == golden, "exact equality".to_owned())),
        TolKind::Count => {
            if !got.den().is_one() || !golden.den().is_one() {
                return Err("count comparison requires integers".to_owned());
            }
            Ok((got == golden, "integer equality".to_owned()))
        }
        TolKind::Abs => {
            let bound = tol.ok_or_else(|| "abs tolerance missing".to_owned())?;
            let diff = got.sub(golden).map_err(|e| format!("abs diff: {e}"))?.abs();
            Ok((
                &diff <= bound,
                format!(
                    "|got - golden| = {} <= {}",
                    diff.to_slash_string(),
                    bound.to_slash_string()
                ),
            ))
        }
        TolKind::Rel => {
            let bound = tol.ok_or_else(|| "rel tolerance missing".to_owned())?;
            let diff = got.sub(golden).map_err(|e| format!("rel diff: {e}"))?.abs();
            let scale = if golden.is_zero() {
                Rational::one()
            } else {
                golden.abs()
            };
            let limit = bound
                .mul(&scale)
                .map_err(|e| format!("rel bound product: {e}"))?;
            Ok((
                diff <= limit,
                format!(
                    "|got - golden| = {} <= {} * |golden| ({})",
                    diff.to_slash_string(),
                    bound.to_slash_string(),
                    limit.to_slash_string()
                ),
            ))
        }
        TolKind::Bits => Err("bits comparison requires Exact::Bits values".to_owned()),
    }
}

/// Compare a measured `Exact` value against a named `[[output]]` of `card` (`NEG-01` Loader API).
pub fn check(card: &Card, name: &str, got: Exact) -> CheckResult {
    let Some(golden) = card.output(name) else {
        return CheckResult {
            card_id: card.id.0.clone(),
            output_name: name.to_owned(),
            passed: false,
            measured: got.display_compact(),
            golden: "<missing>".to_owned(),
            tolerance: "<none>".to_owned(),
            detail: format!("card `{}` has no output named `{name}`", card.id),
        };
    };

    let tol_desc = match (&golden.tol, golden.width) {
        (Some(t), _) => format!("{} {}", golden.tol_kind.as_str(), t.to_slash_string()),
        (None, Some(w)) => format!("{} (width={w})", golden.tol_kind.as_str()),
        (None, None) => golden.tol_kind.as_str().to_owned(),
    };

    let (passed, detail) = match (&got, &golden.value) {
        (Exact::Rational(g), Exact::Rational(exp)) => {
            match compare_rational_pair(g, exp, golden.tol_kind, golden.tol.as_ref()) {
                Ok(res) => res,
                Err(msg) => (false, msg),
            }
        }
        (Exact::Count(g), Exact::Count(exp)) => {
            if matches!(golden.tol_kind, TolKind::Count | TolKind::Exact) {
                (g == exp, format!("got={g}, expected={exp}"))
            } else {
                (
                    false,
                    format!(
                        "count value requires tol_kind `count` or `exact`, got `{}`",
                        golden.tol_kind.as_str()
                    ),
                )
            }
        }
        (Exact::Count(g), Exact::Rational(exp)) => {
            let gr = Rational::from_i64(*g);
            match compare_rational_pair(&gr, exp, golden.tol_kind, golden.tol.as_ref()) {
                Ok(res) => res,
                Err(msg) => (false, msg),
            }
        }
        (Exact::Rational(g), Exact::Count(exp)) => {
            let er = Rational::from_i64(*exp);
            match compare_rational_pair(g, &er, golden.tol_kind, golden.tol.as_ref()) {
                Ok(res) => res,
                Err(msg) => (false, msg),
            }
        }
        (Exact::Token(g), Exact::Token(exp)) => (g == exp, format!("got={g:?}, expected={exp:?}")),
        (
            Exact::Bits {
                width: gw,
                bits: gb,
            },
            Exact::Bits {
                width: ew,
                bits: eb,
            },
        ) => {
            if gw != ew {
                (
                    false,
                    format!("bit width mismatch: got {gw}, expected {ew}"),
                )
            } else {
                (
                    gb == eb,
                    format!("got=0x{gb:X}, expected=0x{eb:X} (width={ew})"),
                )
            }
        }
        (Exact::Vector(gv), Exact::Vector(ev)) => {
            if gv.len() != ev.len() {
                (
                    false,
                    format!(
                        "vector length mismatch: got {}, expected {}",
                        gv.len(),
                        ev.len()
                    ),
                )
            } else {
                let mut ok = true;
                let mut first_fail = String::new();
                for (i, (g, e)) in gv.iter().zip(ev.iter()).enumerate() {
                    match compare_rational_pair(g, e, golden.tol_kind, golden.tol.as_ref()) {
                        Ok((true, _)) => {}
                        Ok((false, d)) => {
                            ok = false;
                            first_fail = format!("element[{i}] mismatch: {d}");
                            break;
                        }
                        Err(msg) => {
                            ok = false;
                            first_fail = format!("element[{i}] error: {msg}");
                            break;
                        }
                    }
                }
                if ok {
                    (
                        true,
                        format!("all {} vector elements within tolerance", ev.len()),
                    )
                } else {
                    (false, first_fail)
                }
            }
        }
        (Exact::Matrix(gm), Exact::Matrix(em)) => {
            if gm.len() != em.len() {
                (
                    false,
                    format!(
                        "matrix row count mismatch: got {}, expected {}",
                        gm.len(),
                        em.len()
                    ),
                )
            } else {
                let mut ok = true;
                let mut first_fail = String::new();
                'outer: for (r, (gr, er)) in gm.iter().zip(em.iter()).enumerate() {
                    if gr.len() != er.len() {
                        ok = false;
                        first_fail = format!(
                            "row[{r}] length mismatch: got {}, expected {}",
                            gr.len(),
                            er.len()
                        );
                        break;
                    }
                    for (c, (g, e)) in gr.iter().zip(er.iter()).enumerate() {
                        match compare_rational_pair(g, e, golden.tol_kind, golden.tol.as_ref()) {
                            Ok((true, _)) => {}
                            Ok((false, d)) => {
                                ok = false;
                                first_fail = format!("cell[{r}][{c}] mismatch: {d}");
                                break 'outer;
                            }
                            Err(msg) => {
                                ok = false;
                                first_fail = format!("cell[{r}][{c}] error: {msg}");
                                break 'outer;
                            }
                        }
                    }
                }
                if ok {
                    (
                        true,
                        format!("all {} matrix rows within tolerance", em.len()),
                    )
                } else {
                    (false, first_fail)
                }
            }
        }
        _ => (
            false,
            format!(
                "value kind mismatch: measured {} vs golden {}",
                got.display_compact(),
                golden.value.display_compact()
            ),
        ),
    };

    CheckResult {
        card_id: card.id.0.clone(),
        output_name: name.to_owned(),
        passed,
        measured: got.display_compact(),
        golden: golden.value.display_compact(),
        tolerance: tol_desc,
        detail,
    }
}

// ---------------------------------------------------------------------------
// Two-lane status computation & canonical D0 JSON
// ---------------------------------------------------------------------------

fn outcome_for_milestone(
    required: Milestone,
    build_milestone: Milestone,
    recorded: Option<&Result<(), String>>,
) -> LaneOutcome {
    if required > build_milestone {
        return LaneOutcome::NotRun {
            waiting_for: required,
        };
    }
    match recorded {
        Some(Ok(())) => LaneOutcome::Pass,
        Some(Err(detail)) => LaneOutcome::Fail {
            detail: detail.clone(),
        },
        None => LaneOutcome::NotRun {
            waiting_for: required,
        },
    }
}

/// Compute the deterministic status report for `cards` at `build_milestone`.
///
/// Guarantees `not run` is NEVER conflated with `pass`, for whole Lane B, for every
/// `[[mechanism]]` entry, and for every `[[surface]]` entry (`NEG-01` AC3).
pub fn status_for_cards(
    cards: &[Card],
    build_milestone: Milestone,
    results: &CardRunResults,
) -> StatusReport {
    let mut sorted_cards: Vec<&Card> = cards.iter().collect();
    sorted_cards.sort_by(|a, b| a.id.cmp(&b.id));

    let mut summary = StatusSummary {
        cards_total: sorted_cards.len(),
        ..StatusSummary::default()
    };
    let mut rows = Vec::with_capacity(sorted_cards.len());

    for card in sorted_cards {
        let cid = card.id.as_str();
        let citable = card.citable();
        if citable {
            summary.citable_cards += 1;
        } else {
            summary.uncitable_cards += 1;
        }

        let lane_a = match results.lane_a.get(cid) {
            Some(Ok(())) => LaneOutcome::Pass,
            Some(Err(detail)) => LaneOutcome::Fail {
                detail: detail.clone(),
            },
            None => LaneOutcome::NotRun {
                waiting_for: Milestone::M0,
            },
        };
        match lane_a {
            LaneOutcome::Pass => summary.lane_a_pass += 1,
            LaneOutcome::Fail { .. } => summary.lane_a_fail += 1,
            LaneOutcome::NotRun { .. } => {
                summary.lane_a_not_run += 1;
                summary.total_not_run += 1;
            }
        }

        let lane_b = outcome_for_milestone(
            card.first_milestone,
            build_milestone,
            results.lane_b.get(cid),
        );
        match lane_b {
            LaneOutcome::Pass => summary.lane_b_pass += 1,
            LaneOutcome::Fail { .. } => summary.lane_b_fail += 1,
            LaneOutcome::NotRun { .. } => {
                summary.lane_b_not_run += 1;
                summary.total_not_run += 1;
            }
        }

        let mut mechanisms = Vec::with_capacity(card.mechanisms.len());
        for m in &card.mechanisms {
            let outcome = outcome_for_milestone(
                m.first_milestone,
                build_milestone,
                results.mechanisms.get(&(cid.to_owned(), m.name.clone())),
            );
            match outcome {
                LaneOutcome::Pass => summary.mechanisms_pass += 1,
                LaneOutcome::Fail { .. } => summary.mechanisms_fail += 1,
                LaneOutcome::NotRun { .. } => {
                    summary.mechanisms_not_run += 1;
                    summary.total_not_run += 1;
                }
            }
            mechanisms.push(MechanismStatus {
                name: m.name.clone(),
                first_milestone: m.first_milestone,
                outcome,
            });
        }

        let mut surfaces = Vec::with_capacity(card.surfaces.len());
        for (s_idx, s) in card.surfaces.iter().enumerate() {
            let outcome = outcome_for_milestone(
                s.first_milestone,
                build_milestone,
                results.surfaces.get(&(cid.to_owned(), s_idx)),
            );
            match outcome {
                LaneOutcome::Pass => summary.surfaces_pass += 1,
                LaneOutcome::Fail { .. } => summary.surfaces_fail += 1,
                LaneOutcome::NotRun { .. } => {
                    summary.surfaces_not_run += 1;
                    summary.total_not_run += 1;
                }
            }
            surfaces.push(SurfaceStatus {
                verb: s.verb.clone(),
                first_milestone: s.first_milestone,
                outcome,
            });
        }

        let controls_caught = results.controls_caught.get(cid).copied().unwrap_or(0);
        rows.push(CardStatus {
            id: cid.to_owned(),
            first_milestone: card.first_milestone,
            lane_a,
            lane_b,
            mechanisms,
            surfaces,
            citable,
            controls_total: card.controls.len(),
            controls_caught,
        });
    }

    StatusReport {
        schema: CARD_STATUS_SCHEMA.to_owned(),
        build_milestone,
        cards: rows,
        summary,
    }
}

/// Live status list over all valid worked cards currently present in `registries/cards/` (`NEG-01`).
pub fn status() -> Vec<CardStatus> {
    let dir = default_repo_root().join(CARDS_DIR_REL);
    let mut cards = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.extension().and_then(|e| e.to_str()) == Some("toml")
                    && p.file_name().and_then(|n| n.to_str()) != Some("INDEX.toml")
            })
            .collect();
        paths.sort();
        for p in paths {
            if let Ok(card) = load_from_path(&p) {
                cards.push(card);
            }
        }
    }
    status_for_cards(&cards, CURRENT_BUILD_MILESTONE, &CardRunResults::default()).cards
}

fn write_lane_outcome_obj(
    o: &mut frob_core::canon::Object<'_>,
    outcome: &LaneOutcome,
) -> Result<(), frob_core::canon::CanonError> {
    match outcome {
        LaneOutcome::Pass => {
            o.str("status", "pass")?;
        }
        LaneOutcome::Fail { detail } => {
            o.str("detail", detail)?;
            o.str("status", "fail")?;
        }
        LaneOutcome::NotRun { waiting_for } => {
            o.str("status", "not run")?;
            o.str("waiting_for", waiting_for.as_str())?;
        }
    }
    Ok(())
}

impl Canonical for StatusReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), frob_core::canon::CanonError> {
        w.object(|o| {
            o.str("build_milestone", self.build_milestone.as_str())?;
            o.array("cards", |a| {
                for c in &self.cards {
                    a.push_object(|co| {
                        co.bool("citable", c.citable)?;
                        co.int53("controls_caught", c.controls_caught as i64)?;
                        co.int53("controls_total", c.controls_total as i64)?;
                        co.str("first_milestone", c.first_milestone.as_str())?;
                        co.str("id", &c.id)?;
                        co.object("lane_a", |lo| write_lane_outcome_obj(lo, &c.lane_a))?;
                        co.object("lane_b", |lo| write_lane_outcome_obj(lo, &c.lane_b))?;
                        co.array("mechanisms", |ma| {
                            for m in &c.mechanisms {
                                ma.push_object(|mo| {
                                    mo.str("first_milestone", m.first_milestone.as_str())?;
                                    mo.str("name", &m.name)?;
                                    mo.object("outcome", |lo| {
                                        write_lane_outcome_obj(lo, &m.outcome)
                                    })?;
                                    Ok(())
                                })?;
                            }
                            Ok(())
                        })?;
                        co.array("surfaces", |sa| {
                            for s in &c.surfaces {
                                sa.push_object(|so| {
                                    so.str("first_milestone", s.first_milestone.as_str())?;
                                    so.object("outcome", |lo| {
                                        write_lane_outcome_obj(lo, &s.outcome)
                                    })?;
                                    so.str("verb", &s.verb)?;
                                    Ok(())
                                })?;
                            }
                            Ok(())
                        })?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.str("schema", &self.schema)?;
            o.object("summary", |so| {
                so.int53("cards_total", self.summary.cards_total as i64)?;
                so.int53("citable_cards", self.summary.citable_cards as i64)?;
                so.int53("lane_a_fail", self.summary.lane_a_fail as i64)?;
                so.int53("lane_a_not_run", self.summary.lane_a_not_run as i64)?;
                so.int53("lane_a_pass", self.summary.lane_a_pass as i64)?;
                so.int53("lane_b_fail", self.summary.lane_b_fail as i64)?;
                so.int53("lane_b_not_run", self.summary.lane_b_not_run as i64)?;
                so.int53("lane_b_pass", self.summary.lane_b_pass as i64)?;
                so.int53("mechanisms_fail", self.summary.mechanisms_fail as i64)?;
                so.int53("mechanisms_not_run", self.summary.mechanisms_not_run as i64)?;
                so.int53("mechanisms_pass", self.summary.mechanisms_pass as i64)?;
                so.int53("surfaces_fail", self.summary.surfaces_fail as i64)?;
                so.int53("surfaces_not_run", self.summary.surfaces_not_run as i64)?;
                so.int53("surfaces_pass", self.summary.surfaces_pass as i64)?;
                so.int53("total_not_run", self.summary.total_not_run as i64)?;
                so.int53("uncitable_cards", self.summary.uncitable_cards as i64)?;
                Ok(())
            })?;
            Ok(())
        })
    }
}

/// Serialize a [`StatusReport`] to canonical D0 JSON bytes (for `NEG-02`).
pub fn status_json(report: &StatusReport) -> Result<String, String> {
    canon::to_canonical(report)
        .map(|b| b.as_str().to_owned())
        .map_err(|e| format!("canonical status JSON error: {e}"))
}

// ---------------------------------------------------------------------------
// Card index & coverage lint (`cards_registry_complete`)
// ---------------------------------------------------------------------------

/// Parse `registries/cards/INDEX.toml`.
pub fn parse_card_index_bytes(bytes: &[u8]) -> Result<CardIndex, String> {
    let root = toml::parse(bytes).map_err(|e| format!("parse INDEX.toml: {e}"))?;
    let mut top = Fields::new(root, "INDEX.toml");
    let schema = top.require_str("schema").map_err(|e| e.to_string())?;
    if schema != CARD_INDEX_SCHEMA {
        return Err(top.fail(format!(
            "INDEX.toml: expected schema `{CARD_INDEX_SCHEMA}`, got `{schema}`"
        )));
    }
    let raw_cards = top.require_array("card").map_err(|e| e.to_string())?;
    top.finish().map_err(|e| e.to_string())?;

    let mut entries = Vec::with_capacity(raw_cards.len());
    let mut seen = BTreeSet::new();
    for (idx, sp) in raw_cards.into_iter().enumerate() {
        let Value::Table(tbl) = sp.value else {
            return Err(format!("INDEX.toml card[{idx}]: expected table"));
        };
        let mut f = Fields::new(tbl, format!("INDEX.toml card[{idx}]"));
        let id = f.require_str("id").map_err(|e| e.to_string())?;
        let ms_raw = f.require_str("milestone").map_err(|e| e.to_string())?;
        let milestone = Milestone::parse(&ms_raw).ok_or_else(|| {
            f.fail(format!(
                "INDEX.toml card[{id}]: invalid milestone `{ms_raw}`"
            ))
        })?;
        f.finish().map_err(|e| e.to_string())?;
        if !seen.insert(id.clone()) {
            return Err(format!("INDEX.toml: duplicate id `{id}`"));
        }
        entries.push(CardIndexEntry { id, milestone });
    }
    Ok(CardIndex { entries })
}

fn parse_cargo_package_name(text: &str) -> Option<String> {
    let mut in_package = false;
    for raw_line in text.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if in_package
            && let Some((lhs, rhs)) = line.split_once('=')
            && lhs.trim() == "name"
        {
            let val = rhs.trim();
            if val.len() >= 2 && val.starts_with('"') && val.ends_with('"') {
                return Some(val[1..val.len() - 1].to_owned());
            }
        }
    }
    None
}

fn record_crate_from_dir(dir: &Path, crates: &mut BTreeSet<String>) {
    let member_toml = dir.join("Cargo.toml");
    let Ok(mb) = fs::read(&member_toml) else {
        return;
    };
    if let Ok(mtbl) = toml::parse(&mb)
        && let Some(Value::Table(pkg)) = mtbl.get("package")
        && let Some(Value::Str(name)) = pkg.get("name")
    {
        crates.insert(name.clone());
        return;
    }
    // Cargo.toml manifests may use Cargo TOML syntax outside the strict registry subset
    // (such as nested arrays inside inline dependency tables); fall back to reading `[package].name`.
    if let Ok(text) = std::str::from_utf8(&mb)
        && let Some(name) = parse_cargo_package_name(text)
    {
        crates.insert(name);
    }
}

/// Read workspace member package names from `<repo_root>/Cargo.toml` (expanding `dir/*` globs).
pub fn load_workspace_crate_names(repo_root: &Path) -> Result<BTreeSet<String>, String> {
    let bytes =
        fs::read(repo_root.join("Cargo.toml")).map_err(|e| format!("read Cargo.toml: {e}"))?;
    let root = toml::parse(&bytes).map_err(|e| format!("parse Cargo.toml: {e}"))?;
    let mut crates = BTreeSet::new();
    if let Some(Value::Table(ws)) = root.get("workspace")
        && let Some(Value::Array(members)) = ws.get("members")
    {
        for sp in members {
            let Value::Str(member_path) = &sp.value else {
                continue;
            };
            if let Some(prefix) = member_path.strip_suffix("/*") {
                let parent = repo_root.join(prefix);
                if let Ok(entries) = fs::read_dir(&parent) {
                    for entry in entries.filter_map(Result::ok) {
                        let path = entry.path();
                        if path.is_dir() {
                            record_crate_from_dir(&path, &mut crates);
                        }
                    }
                }
            } else {
                record_crate_from_dir(&repo_root.join(member_path), &mut crates);
            }
        }
    }
    Ok(crates)
}

fn scan_test_functions_in_dir(tests_dir: &Path) -> BTreeMap<String, BTreeSet<String>> {
    // Map lowercase card key (e.g. "gb_01") -> set of declared `fn <name>` test functions.
    let mut found: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let Ok(entries) = fs::read_dir(tests_dir) else {
        return found;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("rs"))
        .collect();
    paths.sort();

    for path in paths {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_owned();
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if stem.starts_with("gb_") && stem.len() == 5 {
            found.entry(stem.clone()).or_default();
        }
        let mut saw_test_attr = false;
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.starts_with("#[test]") || line.starts_with("#[core::prelude::v1::test]") {
                saw_test_attr = true;
                continue;
            }
            if saw_test_attr {
                if line.is_empty() || line.starts_with("#[") || line.starts_with("//") {
                    continue;
                }
                if let Some(after_fn) = line
                    .strip_prefix("fn ")
                    .or_else(|| line.strip_prefix("pub fn "))
                {
                    let fn_name: String = after_fn
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    if let Some(prefix) = extract_gb_fn_prefix(&fn_name) {
                        found.entry(prefix).or_default().insert(fn_name);
                    }
                }
                saw_test_attr = false;
            }
        }
    }
    found
}

fn extract_gb_fn_prefix(fn_name: &str) -> Option<String> {
    let rest = fn_name.strip_prefix("gb_")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.len() == 2 && rest[2..].starts_with('_') {
        Some(format!("gb_{digits}"))
    } else {
        None
    }
}

fn card_id_to_test_prefix(id: &str) -> Option<String> {
    let digits = id.strip_prefix("GB-")?;
    if digits.len() == 2 && digits.bytes().all(|b| b.is_ascii_digit()) {
        Some(format!("gb_{digits}"))
    } else {
        None
    }
}

fn test_prefix_to_card_id(prefix: &str) -> Option<String> {
    let digits = prefix.strip_prefix("gb_")?;
    if digits.len() == 2 && digits.bytes().all(|b| b.is_ascii_digit()) {
        Some(format!("GB-{digits}"))
    } else {
        None
    }
}

/// Run the full `NEG-01` coverage lint over `cards_dir`, `tests_dir`, and `workspace_crates`.
///
/// Checks:
/// 1. `INDEX.toml` parses cleanly (`frob.cards.index/1`).
/// 2. No `.toml` file outside `INDEX.toml` exists in `cards_dir` (e.g. `GB-42.toml` fails).
/// 3. Every card file loads cleanly (`id == stem`, rules 1..8), has `first_milestone >= index_milestone`,
///    and names an `owner_crate` present in `workspace_crates`.
/// 4. Every present card has at least one `#[test]` of each of the three kinds:
///    `gb_nn_reference*`, `gb_nn_mechanism*`, and `gb_nn_controls*`.
/// 5. No `gb_nn` test file or test function names a missing card file.
/// 6. Missing indexed cards are always reported in `missing_cards`; when `expect_through` is
///    `Some(mn)` (from `FROB_CARDS_EXPECT_THROUGH=Mn`), every missing card with
///    `index_milestone <= mn` fails the lint naming its ID.
pub fn lint_cards_registry(
    cards_dir: &Path,
    tests_dir: &Path,
    workspace_crates: &BTreeSet<String>,
    expect_through: Option<Milestone>,
) -> Result<CoverageReport, String> {
    let index_bytes = fs::read(cards_dir.join("INDEX.toml"))
        .map_err(|e| format!("read {}/INDEX.toml: {e}", cards_dir.display()))?;
    let index = parse_card_index_bytes(&index_bytes)?;
    let by_id = index.by_id();

    let mut findings = Vec::new();
    let mut present_ids: BTreeSet<String> = BTreeSet::new();

    let mut card_files: Vec<PathBuf> = fs::read_dir(cards_dir)
        .map_err(|e| format!("read_dir {}: {e}", cards_dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.extension().and_then(|e| e.to_str()) == Some("toml")
                && p.file_name().and_then(|n| n.to_str()) != Some("INDEX.toml")
        })
        .collect();
    card_files.sort();

    for path in card_files {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_owned();
        let Some(&index_ms) = by_id.get(stem.as_str()) else {
            findings.push(LintFinding {
                code: "extra-card-file",
                card_id: Some(stem.clone()),
                message: format!(
                    "card file `{}.toml` is not listed in registries/cards/INDEX.toml",
                    stem
                ),
            });
            continue;
        };

        match load_from_path(&path) {
            Ok(card) => {
                if card.first_milestone < index_ms {
                    findings.push(LintFinding {
                        code: "milestone-earlier-than-index",
                        card_id: Some(card.id.0.clone()),
                        message: format!(
                            "card `{}` first_milestone ({}) is earlier than INDEX.toml milestone ({index_ms})",
                            card.id, card.first_milestone
                        ),
                    });
                }
                if !workspace_crates.contains(&card.owner_crate) {
                    findings.push(LintFinding {
                        code: "unknown-owner-crate",
                        card_id: Some(card.id.0.clone()),
                        message: format!(
                            "card `{}` owner_crate `{}` is not a workspace member",
                            card.id, card.owner_crate
                        ),
                    });
                }
                present_ids.insert(card.id.0);
            }
            Err(err) => {
                findings.push(LintFinding {
                    code: "invalid-card",
                    card_id: Some(stem),
                    message: err.to_string(),
                });
            }
        }
    }

    let test_map = scan_test_functions_in_dir(tests_dir);

    // Every present card must have reference, mechanism, and controls test kinds.
    for id in &present_ids {
        if let Some(prefix) = card_id_to_test_prefix(id) {
            let fns = test_map.get(&prefix);
            for kind_suffix in ["reference", "mechanism", "controls"] {
                let want = format!("{prefix}_{kind_suffix}");
                let has_kind = fns.is_some_and(|set| set.iter().any(|f| f.starts_with(&want)));
                if !has_kind {
                    findings.push(LintFinding {
                        code: "missing-test-kind",
                        card_id: Some(id.clone()),
                        message: format!(
                            "card `{id}` is missing a `{want}*` test in {}",
                            tests_dir.display()
                        ),
                    });
                }
            }
        }
    }

    // No test file or test function may name a card whose file does not exist.
    for prefix in test_map.keys() {
        if let Some(id) = test_prefix_to_card_id(prefix)
            && !present_ids.contains(&id)
        {
            findings.push(LintFinding {
                code: "orphan-card-test",
                card_id: Some(id.clone()),
                message: format!(
                    "test(s) for `{id}` (`{prefix}_*`) exist in {}, but `{id}.toml` is missing",
                    tests_dir.display()
                ),
            });
        }
    }

    // Compute missing indexed cards in canonical index order.
    let mut missing_cards = Vec::new();
    for entry in &index.entries {
        if !present_ids.contains(&entry.id) {
            if let Some(target_ms) = expect_through
                && entry.milestone <= target_ms
            {
                findings.push(LintFinding {
                    code: "missing-expected-card",
                    card_id: Some(entry.id.clone()),
                    message: format!(
                        "card `{}` (index milestone {}) is missing under FROB_CARDS_EXPECT_THROUGH={target_ms}",
                        entry.id, entry.milestone
                    ),
                });
            }
            missing_cards.push(entry.clone());
        }
    }

    Ok(CoverageReport {
        indexed_cards: index.entries.len(),
        present_cards: present_ids.into_iter().collect(),
        missing_cards,
        findings,
    })
}

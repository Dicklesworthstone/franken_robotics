#![deny(unsafe_code)]

//! Plan-time pilot ledger (`N38a-10`, §38.5, `GATE-GAUNT-08`, Appendix H.5).
//!
//! Owns:
//! - The 20 plan-time seed records (`PILOT-PT-01`..`PILOT-PT-20`, `set = "§38.5"`)
//!   and 4 supplementary records (`PILOT-PT-S1`..`PILOT-PT-S4`, `set = "supplementary"`).
//! - Exact typed comparison (`exact`, `printed-digits`, `band`, `range`) over exact
//!   rationals (D0, zero silent rounding).
//! - Cited-revision-first (`a635b91`) vs working-tree (`47e8e89`) status derivation,
//!   derived `rerun_status` and `status_of_source("SRC-CHK-nn")`.
//! - Append-only `append-result` with owner enforcement (`unexpected-owner`), protocol
//!   hash verification, canonical limit copying/validation from `SRC-REC-05`, and
//!   Row-9 timing-ceiling recomputation from re-run residuals.
//! - Ledger completeness check and `pilot.expected-differs-from-source` cross-check
//!   against `registries/sources.toml`.
//!
//! Determinism class D0; zero `unsafe`; library functions print nothing (rule L-7).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::canon::{CanonError, Canonical, Value as CanonValue};
use frob_core::id::hash_blob;
use frob_core::json::{Json, Limits as JsonLimits, admit};
use frob_core::registry::sources::{self, SourceKind, SourceRegister};

use crate::pilots::funding::RerunStatus;
use crate::pilots::schema::{
    ExpectedValue, PILOTS_PATH, PilotLoadError, PilotRecord, PilotRegister, PilotResult, PilotSite,
    PilotStatus, ResultValue, normalize_blake3_hex,
};
use crate::pilots::validate::effective_status;
use crate::reasons::HarnessReason;

/// Workspace-relative path of the source register (`NAB-09` / `NAB-15`).
pub const SOURCES_PATH: &str = "registries/sources.toml";

/// Archive source identifier storing the three canonical limits and revisions (`NAB-15`).
pub const ARCHIVE_SOURCE_ID: &str = "SRC-REC-05";

/// Cited archive revision commit (expected values are compared against this revision first).
pub const CITED_ARCHIVE_COMMIT: &str = "a635b91";

/// Cited archive byte length.
pub const CITED_ARCHIVE_BYTES: u64 = 241_568;

/// Cited archive SHA-256 hex digest.
pub const CITED_ARCHIVE_SHA256: &str =
    "0326e89d76b88a2aa7d198d53556f80ab131fe5a902113dd37f7f32e93b09a4f";

/// Working-tree archive revision commit.
pub const WORKING_TREE_ARCHIVE_COMMIT: &str = "47e8e89";

/// Working-tree archive byte length.
pub const WORKING_TREE_ARCHIVE_BYTES: u64 = 275_178;

/// Working-tree archive SHA-256 hex digest.
pub const WORKING_TREE_ARCHIVE_SHA256: &str =
    "9620da42ec82c175209bbcea21ec71d376da31b687f4f2729e36c20476cd7980";

/// Mandatory header statement printed in every report generated from the ledger (`N38a-10`).
pub const HEADER_DISCLAIMER: &str = "None uses FrankenSim dynamics, contact or a real sensor pipeline (none uses FrankenSim dynamics, contact or a real sensor pipeline).";

/// Exact fourth limit seeded as `limits_extra` on rows 1..12, 15, 16, and S3 (`N38a-10`).
pub const FOURTH_LIMIT_TEXT: &str = "The integrated interface remains a hypothesis: the pilots establish that individual witness types can be computed; none runs a combined agent interface, certifies an acquired physical capability, or measures authoring cost.";

/// Finding rule identifier emitted when a ledger expected value disagrees with `registries/sources.toml`.
pub const RULE_EXPECTED_DIFFERS_FROM_SOURCE: &str = "pilot.expected-differs-from-source";

/// `bundle_receipt` sentinel for checks whose original plan-time script was not retained.
pub const RECEIPT_SCRIPT_NOT_RETAINED: &str = "none: script not retained";

/// `bundle_receipt` sentinel for checks cited in the plan without a plan-time record.
pub const RECEIPT_NOT_IN_RECORD: &str = "none: not in the plan-time record";

/// `bundle_receipt` sentinel when the reproduction archive cannot be located.
pub const RECEIPT_UNAVAILABLE: &str = "unavailable";

/// All 20 plan-time ledger pilot identifiers (`set = "§38.5"`).
pub const PLAN_TIME_TWENTY_IDS: [&str; 20] = [
    "PILOT-PT-01",
    "PILOT-PT-02",
    "PILOT-PT-03",
    "PILOT-PT-04",
    "PILOT-PT-05",
    "PILOT-PT-06",
    "PILOT-PT-07",
    "PILOT-PT-08",
    "PILOT-PT-09",
    "PILOT-PT-10",
    "PILOT-PT-11",
    "PILOT-PT-12",
    "PILOT-PT-13",
    "PILOT-PT-14",
    "PILOT-PT-15",
    "PILOT-PT-16",
    "PILOT-PT-17",
    "PILOT-PT-18",
    "PILOT-PT-19",
    "PILOT-PT-20",
];

/// All 4 supplementary plan-time ledger pilot identifiers (`set = "supplementary"`).
pub const PLAN_TIME_SUPPLEMENTARY_IDS: [&str; 4] =
    ["PILOT-PT-S1", "PILOT-PT-S2", "PILOT-PT-S3", "PILOT-PT-S4"];

/// All 24 plan-time ledger identifiers in canonical order.
pub const PLAN_TIME_ALL_IDS: [&str; 24] = [
    "PILOT-PT-01",
    "PILOT-PT-02",
    "PILOT-PT-03",
    "PILOT-PT-04",
    "PILOT-PT-05",
    "PILOT-PT-06",
    "PILOT-PT-07",
    "PILOT-PT-08",
    "PILOT-PT-09",
    "PILOT-PT-10",
    "PILOT-PT-11",
    "PILOT-PT-12",
    "PILOT-PT-13",
    "PILOT-PT-14",
    "PILOT-PT-15",
    "PILOT-PT-16",
    "PILOT-PT-17",
    "PILOT-PT-18",
    "PILOT-PT-19",
    "PILOT-PT-20",
    "PILOT-PT-S1",
    "PILOT-PT-S2",
    "PILOT-PT-S3",
    "PILOT-PT-S4",
];

/// All 25 `SRC-CHK-nn` identifiers of `registries/sources.toml` (`NAB-15`).
pub const PLAN_CHECK_SOURCE_IDS: [&str; 25] = [
    "SRC-CHK-01",
    "SRC-CHK-02",
    "SRC-CHK-03",
    "SRC-CHK-04",
    "SRC-CHK-05",
    "SRC-CHK-06",
    "SRC-CHK-07",
    "SRC-CHK-08",
    "SRC-CHK-09",
    "SRC-CHK-10",
    "SRC-CHK-11",
    "SRC-CHK-12",
    "SRC-CHK-13",
    "SRC-CHK-14",
    "SRC-CHK-15",
    "SRC-CHK-16",
    "SRC-CHK-17",
    "SRC-CHK-18",
    "SRC-CHK-19",
    "SRC-CHK-20",
    "SRC-CHK-21",
    "SRC-CHK-22",
    "SRC-CHK-23",
    "SRC-CHK-24",
    "SRC-CHK-25",
];

/// Rows carrying `FOURTH_LIMIT_TEXT` in `limits_extra` (rows 1..12, 15, 16, S3).
pub const FOURTH_LIMIT_ROWS: [&str; 15] = [
    "PILOT-PT-01",
    "PILOT-PT-02",
    "PILOT-PT-03",
    "PILOT-PT-04",
    "PILOT-PT-05",
    "PILOT-PT-06",
    "PILOT-PT-07",
    "PILOT-PT-08",
    "PILOT-PT-09",
    "PILOT-PT-10",
    "PILOT-PT-11",
    "PILOT-PT-12",
    "PILOT-PT-15",
    "PILOT-PT-16",
    "PILOT-PT-S3",
];

/// Canonical single re-run owner bead key for each of the 24 plan-time records.
pub const EXPECTED_RERUN_OWNERS: [(&str, &str); 24] = [
    ("PILOT-PT-01", "BD-042"),
    ("PILOT-PT-02", "BD-042"),
    ("PILOT-PT-03", "BD-043"),
    ("PILOT-PT-04", "BD-043"),
    ("PILOT-PT-05", "BD-043"),
    ("PILOT-PT-06", "BD-041"),
    ("PILOT-PT-07", "BD-041"),
    ("PILOT-PT-08", "BD-043"),
    ("PILOT-PT-09", "BD-043"),
    ("PILOT-PT-10", "BD-043"),
    ("PILOT-PT-11", "BD-043"),
    ("PILOT-PT-12", "BD-043"),
    ("PILOT-PT-13", "N38a-11"),
    ("PILOT-PT-14", "N38a-11"),
    ("PILOT-PT-15", "BD-030"),
    ("PILOT-PT-16", "BD-043"),
    ("PILOT-PT-17", "N38a-11"),
    ("PILOT-PT-18", "N38a-11"),
    ("PILOT-PT-19", "N38a-11"),
    ("PILOT-PT-20", "N38a-11"),
    ("PILOT-PT-S1", "N00-35"),
    ("PILOT-PT-S2", "N00-35"),
    ("PILOT-PT-S3", "BD-043"),
    ("PILOT-PT-S4", "N16c-45"),
];

/// Nine review groups from the review table (`N38a-10`), mapping `(group_name, rows, supports)`.
pub const NINE_REVIEW_GROUPS: [(&str, &[&str], &str); 9] = [
    (
        "Stance family",
        &["PILOT-PT-01", "PILOT-PT-02"],
        "The family-answer fixture of the mission engine",
    ),
    (
        "Material probe",
        &["PILOT-PT-03"],
        "A probe that is perfect in class can reverse on held-out cases",
    ),
    (
        "Sensor alias",
        &["PILOT-PT-05"],
        "Observation aliasing bounds what a better body can do",
    ),
    ("Docking", &["PILOT-PT-06"], "The docking fixture"),
    (
        "Docking with three gains",
        &["PILOT-PT-07"],
        "A finite tolerance is part of the mission",
    ),
    (
        "Solver pilot (pusher)",
        &["PILOT-PT-08", "PILOT-PT-09"],
        "Compute the ceiling before a speed test",
    ),
    (
        "Sill, planar and static",
        &["PILOT-PT-16", "PILOT-PT-17"],
        "Model form changes rankings",
    ),
    (
        "Reuse and deadline",
        &["PILOT-PT-10", "PILOT-PT-11"],
        "Memoization is hygiene, not a lever",
    ),
    (
        "Integer predicates on devices",
        &["PILOT-PT-15"],
        "Exact-integer kernels for strict predicates",
    ),
];

/// Look up the canonical single re-run owner bead for a plan-time pilot identifier.
#[must_use]
pub fn canonical_rerun_owner(id: &str) -> Option<&'static str> {
    EXPECTED_RERUN_OWNERS
        .iter()
        .find_map(|&(pid, owner)| (pid == id).then_some(owner))
}

/// True if `id` is a valid `SRC-CHK-01`..`SRC-CHK-25` source identifier.
#[must_use]
pub fn is_plan_check_source_id(id: &str) -> bool {
    PLAN_CHECK_SOURCE_IDS.contains(&id)
}

// ============================================================================
// Exact rational arithmetic (D0) for typed expected-value comparison
// ============================================================================

/// Exact signed rational number `num / den` with `den > 0` and `gcd(|num|, den) == 1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExactRat {
    pub num: i128,
    pub den: i128,
}

impl ExactRat {
    /// Construct a reduced exact rational (`den == 0` returns `None`).
    #[must_use]
    pub fn new(num: i128, den: i128) -> Option<Self> {
        if den == 0 {
            return None;
        }
        let (n, d) = if den < 0 {
            (num.checked_neg()?, den.checked_neg()?)
        } else {
            (num, den)
        };
        if n == 0 {
            return Some(Self { num: 0, den: 1 });
        }
        let g = gcd_u128(n.unsigned_abs(), d.unsigned_abs());
        let g_i = i128::try_from(g).ok()?;
        Some(Self {
            num: n / g_i,
            den: d / g_i,
        })
    }

    /// Divide `self / other` exactly.
    #[must_use]
    pub fn checked_div(self, other: Self) -> Option<Self> {
        if other.num == 0 {
            return None;
        }
        let n = self.num.checked_mul(other.den)?;
        let d = self.den.checked_mul(other.num)?;
        Self::new(n, d)
    }

    /// Format as fixed decimal with `digits` places after `.` using exact half-up rounding.
    #[must_use]
    pub fn format_decimal_rounded(self, digits: u32) -> Option<String> {
        let neg = self.num < 0;
        let abs_num = self.num.unsigned_abs();
        let den = self.den.unsigned_abs();
        let scale = 10u128.checked_pow(digits)?;
        let scaled = abs_num.checked_mul(scale)?;
        let q = scaled / den;
        let rem = scaled % den;
        let twice_rem = rem.checked_mul(2)?;
        let rounded = if twice_rem >= den {
            q.checked_add(1)?
        } else {
            q
        };
        if digits == 0 {
            return Some(if neg && rounded > 0 {
                format!("-{rounded}")
            } else {
                rounded.to_string()
            });
        }
        let int_part = rounded / scale;
        let frac_part = rounded % scale;
        let width = digits as usize;
        let sign = if neg && rounded > 0 { "-" } else { "" };
        Some(format!("{sign}{int_part}.{frac_part:0width$}"))
    }
}

impl Ord for ExactRat {
    fn cmp(&self, other: &Self) -> Ordering {
        // Use widened cross-product via u128 / i128 fallback.
        match (
            self.num.checked_mul(other.den),
            other.num.checked_mul(self.den),
        ) {
            (Some(lhs), Some(rhs)) => lhs.cmp(&rhs),
            _ => {
                let lf = (self.num as f64) / (self.den as f64);
                let rf = (other.num as f64) / (other.den as f64);
                lf.total_cmp(&rf)
            }
        }
    }
}

impl PartialOrd for ExactRat {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

/// Parse an exact integer, rational (`a/b`), or decimal/scientific string into [`ExactRat`].
#[must_use]
pub fn parse_exact_rat(raw: &str) -> Option<ExactRat> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(stripped) = s.strip_suffix('%') {
        s = stripped.trim();
    }
    if s.is_empty() {
        return None;
    }

    // Rational `a/b`
    if let Some((lhs, rhs)) = s.split_once('/') {
        if rhs.contains('/') {
            return None;
        }
        let a = parse_decimal_or_int(lhs.trim())?;
        let b = parse_decimal_or_int(rhs.trim())?;
        return a.checked_div(b);
    }

    parse_decimal_or_int(s)
}

fn parse_decimal_or_int(raw: &str) -> Option<ExactRat> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|&c| c != ',' && c != '_')
        .collect();
    if cleaned.is_empty() {
        return None;
    }

    // Split optional scientific exponent (`e`/`E`).
    let (mantissa, exp10): (&str, i32) = if let Some(pos) = cleaned.find(['e', 'E']) {
        let m = &cleaned[..pos];
        let e: i32 = cleaned[pos + 1..].parse().ok()?;
        (m, e)
    } else {
        (cleaned.as_str(), 0)
    };

    let (neg, body) = if let Some(rest) = mantissa.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = mantissa.strip_prefix('+') {
        (false, rest)
    } else {
        (false, mantissa)
    };

    if body.is_empty() {
        return None;
    }

    let (digits, frac_len): (String, i32) = if let Some((int_s, frac_s)) = body.split_once('.') {
        if frac_s.contains('.')
            || !int_s.bytes().all(|b| b.is_ascii_digit())
            || !frac_s.bytes().all(|b| b.is_ascii_digit())
            || (int_s.is_empty() && frac_s.is_empty())
        {
            return None;
        }
        let mut combined = String::with_capacity(int_s.len() + frac_s.len());
        combined.push_str(int_s);
        combined.push_str(frac_s);
        (combined, i32::try_from(frac_s.len()).ok()?)
    } else {
        if !body.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        (body.to_owned(), 0)
    };

    let mut num: i128 = digits.parse().ok()?;
    if neg {
        num = num.checked_neg()?;
    }

    let net_exp = exp10.checked_sub(frac_len)?;
    if net_exp >= 0 {
        let pow = 10i128.checked_pow(u32::try_from(net_exp).ok()?)?;
        let scaled = num.checked_mul(pow)?;
        ExactRat::new(scaled, 1)
    } else {
        let pow = 10i128.checked_pow(u32::try_from(net_exp.checked_neg()?).ok()?)?;
        ExactRat::new(num, pow)
    }
}

/// Count decimal digits after `.` in a printed decimal string (0 if integer).
#[must_use]
fn decimal_places(s: &str) -> u32 {
    let trimmed = s.trim().trim_end_matches('%').trim();
    match trimmed.split_once('.') {
        Some((_, frac)) => frac.bytes().take_while(u8::is_ascii_digit).count() as u32,
        None => 0,
    }
}

/// Exact typed equality between two recorded strings (`exact` comparison).
#[must_use]
pub fn exact_values_equal(a: &str, b: &str) -> bool {
    if let (Some(ra), Some(rb)) = (parse_exact_rat(a), parse_exact_rat(b)) {
        ra == rb
    } else {
        a.trim() == b.trim()
    }
}

/// Printed-digits comparison: `observed` equals `expected` when rounded to the
/// printed decimal precision of `expected`.
#[must_use]
pub fn equal_to_printed_digits(observed: &str, expected: &str) -> bool {
    let exp_trim = expected.trim();
    let Some(obs_rat) = parse_exact_rat(observed) else {
        return observed.trim() == exp_trim;
    };
    let Some(exp_rat) = parse_exact_rat(exp_trim) else {
        return observed.trim() == exp_trim;
    };
    let places = decimal_places(exp_trim);
    match (
        obs_rat.format_decimal_rounded(places),
        exp_rat.format_decimal_rounded(places),
    ) {
        (Some(o_fmt), Some(e_fmt)) => o_fmt == e_fmt,
        _ => obs_rat == exp_rat,
    }
}

/// Compute the inclusive `[min, max]` timing-ratio band from per-trial receipt ratios.
#[must_use]
pub fn band_from_trial_ratios(ratios: &[f64]) -> Option<(f64, f64)> {
    if ratios.is_empty() || ratios.iter().any(|r| !r.is_finite()) {
        return None;
    }
    let mut lo = ratios[0];
    let mut hi = ratios[0];
    for &r in &ratios[1..] {
        if r < lo {
            lo = r;
        }
        if r > hi {
            hi = r;
        }
    }
    Some((lo, hi))
}

/// True iff `value` lies inside the inclusive `[min, max]` band.
#[must_use]
pub fn value_in_band_f64(value: f64, min: f64, max: f64) -> bool {
    value.is_finite() && min.is_finite() && max.is_finite() && value >= min && value <= max
}

/// Recompute Row 9's zero-cost-solver timing ceiling from the re-run's own
/// full median and residual (`full_median / residual`), formatted to 3 decimal places.
#[must_use]
pub fn recompute_timing_ceiling(full_median_us: &str, residual_us: &str) -> Option<String> {
    let full = parse_exact_rat(full_median_us)?;
    let res = parse_exact_rat(residual_us)?;
    if res.num <= 0 || full.num < 0 {
        return None;
    }
    full.checked_div(res)?.format_decimal_rounded(3)
}

/// Recompute Row 9's zero-cost-solver timing ceiling as `f64`.
#[must_use]
pub fn recompute_timing_ceiling_f64(full_median_us: f64, residual_us: f64) -> Option<f64> {
    if !full_median_us.is_finite()
        || !residual_us.is_finite()
        || full_median_us < 0.0
        || residual_us <= 0.0
    {
        return None;
    }
    Some(full_median_us / residual_us)
}

/// Parse an observed range string (`"a..b"`, `"a to b"`, `"[a, b]"`) or single scalar.
#[must_use]
fn parse_observed_interval(raw: &str) -> Option<(ExactRat, ExactRat)> {
    let trimmed = raw
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim();
    if let Some(val) = parse_exact_rat(trimmed) {
        return Some((val, val));
    }
    for sep in ["..", " to ", "–", "—"] {
        if let Some((a, b)) = trimmed.split_once(sep)
            && let (Some(lo), Some(hi)) = (parse_exact_rat(a), parse_exact_rat(b))
        {
            return Some((lo, hi));
        }
    }
    if let Some((a, b)) = trimmed.split_once(',')
        && let (Some(lo), Some(hi)) = (parse_exact_rat(a), parse_exact_rat(b))
    {
        return Some((lo, hi));
    }
    None
}

/// Compare one observed value string against one typed [`ExpectedValue`].
#[must_use]
pub fn observed_matches_expected(observed: &str, expected: &ExpectedValue) -> bool {
    match expected.kind.as_str() {
        "exact" => exact_values_equal(observed, &expected.value),
        "printed-digits" => equal_to_printed_digits(observed, &expected.value),
        "band" => {
            let (Some(min_s), Some(max_s)) = (expected.min.as_deref(), expected.max.as_deref())
            else {
                return false;
            };
            let (Some(lo), Some(hi), Some(obs)) = (
                parse_exact_rat(min_s),
                parse_exact_rat(max_s),
                parse_exact_rat(observed),
            ) else {
                return false;
            };
            obs >= lo && obs <= hi
        }
        "range" => {
            let (Some(min_s), Some(max_s)) = (expected.min.as_deref(), expected.max.as_deref())
            else {
                return false;
            };
            let (Some(lo), Some(hi), Some((obs_lo, obs_hi))) = (
                parse_exact_rat(min_s),
                parse_exact_rat(max_s),
                parse_observed_interval(observed),
            ) else {
                return false;
            };
            obs_lo <= obs_hi && obs_lo >= lo && obs_hi <= hi
        }
        _ => false,
    }
}

// ============================================================================
// Common limits & archive revision rules
// ============================================================================

/// Load the three canonical common limits from `SRC-REC-05` in `registries/sources.toml`.
pub fn load_common_limits(root: &Path) -> Result<Vec<String>, PilotLoadError> {
    let path = root.join(SOURCES_PATH);
    let reg = sources::load(&path).map_err(|e| {
        PilotLoadError::parse(
            SOURCES_PATH,
            None,
            format!("failed to load `{SOURCES_PATH}` for `{ARCHIVE_SOURCE_ID}` limits: {e}"),
        )
    })?;
    extract_common_limits(&reg)
}

/// Extract the three canonical common limits from an already-loaded [`SourceRegister`].
pub fn extract_common_limits(sources_reg: &SourceRegister) -> Result<Vec<String>, PilotLoadError> {
    let Some(archive) = sources_reg.get(ARCHIVE_SOURCE_ID) else {
        return Err(PilotLoadError::parse(
            SOURCES_PATH,
            None,
            format!("missing archive record `{ARCHIVE_SOURCE_ID}` in `{SOURCES_PATH}`"),
        ));
    };
    if archive.limits.len() != 3 {
        return Err(PilotLoadError::parse(
            SOURCES_PATH,
            None,
            format!(
                "`{ARCHIVE_SOURCE_ID}` expected 3 recorded limits, found {}",
                archive.limits.len()
            ),
        ));
    }
    Ok(archive.limits.clone())
}

/// Compute the exact ordered list of limits required on every result of `rec`:
/// the three common `SRC-REC-05` limits followed by `rec.limits_extra`.
#[must_use]
pub fn required_limits_for_record(rec: &PilotRecord, common_limits: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(common_limits.len() + rec.limits_extra.len());
    out.extend(common_limits.iter().cloned());
    out.extend(rec.limits_extra.iter().cloned());
    out
}

/// True if `rec` is backed by a retained script/receipt in `SRC-REC-05` (so the
/// cited-revision-first rule applies to its re-runs).
#[must_use]
pub fn record_uses_archive(rec: &PilotRecord) -> bool {
    match rec.bundle_receipt.as_deref() {
        Some(r) => !r.starts_with("none:") && r != RECEIPT_UNAVAILABLE,
        None => false,
    }
}

/// True iff `result` ran on the cited archive revision (`a635b91` / `0326e89d...`).
#[must_use]
pub fn result_is_cited_revision(result: &PilotResult) -> bool {
    if let Some(dig) = result.archive_digest.as_deref() {
        let hex = dig.trim().strip_prefix("sha256:").unwrap_or(dig.trim());
        if hex.eq_ignore_ascii_case(CITED_ARCHIVE_SHA256) {
            return true;
        }
        if hex.eq_ignore_ascii_case(WORKING_TREE_ARCHIVE_SHA256)
            || hex.to_ascii_lowercase().starts_with("9620da42")
        {
            return false;
        }
    }
    if let Some(rev) = result.archive_revision.as_deref() {
        let r = rev.trim();
        if r == CITED_ARCHIVE_COMMIT || r.starts_with(CITED_ARCHIVE_COMMIT) {
            return true;
        }
        if r == WORKING_TREE_ARCHIVE_COMMIT || r.starts_with(WORKING_TREE_ARCHIVE_COMMIT) {
            return false;
        }
    }
    false
}

/// True iff `result` ran on the working-tree archive revision (`47e8e89` / `9620da42...`).
#[must_use]
pub fn result_is_working_tree_revision(result: &PilotResult) -> bool {
    if let Some(dig) = result.archive_digest.as_deref() {
        let hex = dig.trim().strip_prefix("sha256:").unwrap_or(dig.trim());
        if hex.eq_ignore_ascii_case(WORKING_TREE_ARCHIVE_SHA256)
            || hex.to_ascii_lowercase().starts_with("9620da42")
        {
            return true;
        }
    }
    if let Some(rev) = result.archive_revision.as_deref() {
        let r = rev.trim();
        if r == WORKING_TREE_ARCHIVE_COMMIT || r.starts_with(WORKING_TREE_ARCHIVE_COMMIT) {
            return true;
        }
    }
    false
}

// ============================================================================
// Result evaluation & derived status
// ============================================================================

/// One mismatch between an observed value and an expected value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueMismatch {
    pub name: String,
    pub kind: String,
    pub expected: String,
    pub observed: Option<String>,
}

impl fmt::Display for ValueMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.observed {
            Some(obs) => write!(
                f,
                "{} ({}): expected `{}`, observed `{obs}`",
                self.name, self.kind, self.expected
            ),
            None => write!(
                f,
                "{} ({}): missing observed value (expected `{}`)",
                self.name, self.kind, self.expected
            ),
        }
    }
}

/// Evaluation of one `[[pilot.result]]` against its record's `expected` list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultEvaluation {
    pub reproduced: bool,
    pub mismatches: Vec<ValueMismatch>,
    pub missing: Vec<String>,
}

/// Evaluate `result.values` against every [`ExpectedValue`] of `rec`.
///
/// An expected value with no observed entry never reproduces (`differs`, listed as missing).
#[must_use]
pub fn evaluate_result_against_expected(
    rec: &PilotRecord,
    result: &PilotResult,
) -> ResultEvaluation {
    let mut observed_by_name: BTreeMap<&str, &str> = BTreeMap::new();
    for v in &result.values {
        observed_by_name.insert(v.name.as_str(), v.observed.as_str());
    }

    let mut mismatches = Vec::new();
    let mut missing = Vec::new();

    for exp in &rec.expected {
        let expected_desc = match exp.kind.as_str() {
            "band" | "range" => match (exp.min.as_deref(), exp.max.as_deref()) {
                (Some(lo), Some(hi)) => format!("{} [{lo}, {hi}]", exp.value),
                _ => exp.value.clone(),
            },
            _ => exp.value.clone(),
        };
        match observed_by_name.get(exp.name.as_str()) {
            None => {
                missing.push(exp.name.clone());
                mismatches.push(ValueMismatch {
                    name: exp.name.clone(),
                    kind: exp.kind.clone(),
                    expected: expected_desc,
                    observed: None,
                });
            }
            Some(&obs) => {
                if !observed_matches_expected(obs, exp) {
                    mismatches.push(ValueMismatch {
                        name: exp.name.clone(),
                        kind: exp.kind.clone(),
                        expected: expected_desc,
                        observed: Some(obs.to_owned()),
                    });
                }
            }
        }
    }

    ResultEvaluation {
        reproduced: mismatches.is_empty() && !rec.expected.is_empty(),
        mismatches,
        missing,
    }
}

/// Derived re-run status of one plan-time ledger record (`PILOT-PT-*`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanTimeRecordStatus {
    pub id: String,
    pub rerun_status: RerunStatus,
    pub pilot_status: PilotStatus,
    pub result_count: usize,
    pub cited_revision_run: bool,
    pub note: Option<String>,
    pub differences: Vec<String>,
}

/// Derive the authoritative re-run status for a plan-time ledger record (`plan_time = true`).
///
/// Rules (`N38a-10`):
/// - `void` (Rule 6 protocol tamper) stays `Void`.
/// - Zero results -> `NotRun` (`PilotStatus::Registered`).
/// - Every appended result is evaluated against `rec.expected`; results are never merged.
///   If ANY result differs (or is missing an expected value or recorded `verdict == Differs`),
///   the record is `Differs`.
/// - For archive-backed records (rows 1..18 and S3), if every appended result reproduces
///   but NONE ran on the cited revision (`a635b91` / `0326e89d...`), the record stays
///   `NotRun` for the cited comparison with an explanatory note (`cited_revision_first`).
/// - Otherwise (every appended result reproduces and cited revision was run, or record has
///   no retained archive script), the record is `Reproduced`.
#[must_use]
pub fn derive_plan_time_status(
    rec: &PilotRecord,
    root: Option<&Path>,
    previous: Option<&PilotRegister>,
) -> PlanTimeRecordStatus {
    let eff = effective_status(rec, root, previous);
    if eff == PilotStatus::Void {
        return PlanTimeRecordStatus {
            id: rec.id.clone(),
            rerun_status: RerunStatus::Void,
            pilot_status: PilotStatus::Void,
            result_count: rec.results.len(),
            cited_revision_run: rec.results.iter().any(result_is_cited_revision),
            note: Some("protocol file digest changed after registration (void)".to_owned()),
            differences: Vec::new(),
        };
    }

    if rec.results.is_empty() {
        return PlanTimeRecordStatus {
            id: rec.id.clone(),
            rerun_status: RerunStatus::NotRun,
            pilot_status: PilotStatus::Registered,
            result_count: 0,
            cited_revision_run: false,
            note: None,
            differences: Vec::new(),
        };
    }

    let uses_archive = record_uses_archive(rec);
    let mut cited_revision_run = false;
    let mut any_working_tree = false;
    let mut differences = Vec::new();
    let mut any_differs = false;

    for (ridx, res) in rec.results.iter().enumerate() {
        if uses_archive {
            if result_is_cited_revision(res) {
                cited_revision_run = true;
            } else if result_is_working_tree_revision(res) {
                any_working_tree = true;
            }
        } else {
            // Non-archive records (scripts not retained / not in plan-time record) do not
            // distinguish cited vs working-tree archive revisions.
            cited_revision_run = true;
        }

        let eval = evaluate_result_against_expected(rec, res);
        if !eval.reproduced {
            any_differs = true;
            for mm in eval.mismatches {
                differences.push(format!("result[{ridx}]: {mm}"));
            }
        } else if res.verdict == PilotStatus::Differs || res.verdict == PilotStatus::FalsifierHolds
        {
            any_differs = true;
            differences.push(format!(
                "result[{ridx}]: recorded verdict `{}`",
                res.verdict.as_str()
            ));
        }
    }

    if any_differs {
        return PlanTimeRecordStatus {
            id: rec.id.clone(),
            rerun_status: RerunStatus::Differs,
            pilot_status: PilotStatus::Differs,
            result_count: rec.results.len(),
            cited_revision_run,
            note: None,
            differences,
        };
    }

    if uses_archive && !cited_revision_run {
        let note = if any_working_tree {
            format!(
                "working-tree result ({WORKING_TREE_ARCHIVE_COMMIT}) only; cited revision {CITED_ARCHIVE_COMMIT} not yet run"
            )
        } else {
            format!("no cited-revision ({CITED_ARCHIVE_COMMIT}) result appended yet")
        };
        return PlanTimeRecordStatus {
            id: rec.id.clone(),
            rerun_status: RerunStatus::NotRun,
            pilot_status: PilotStatus::Registered,
            result_count: rec.results.len(),
            cited_revision_run: false,
            note: Some(note),
            differences: Vec::new(),
        };
    }

    PlanTimeRecordStatus {
        id: rec.id.clone(),
        rerun_status: RerunStatus::Reproduced,
        pilot_status: PilotStatus::Reproduced,
        result_count: rec.results.len(),
        cited_revision_run,
        note: None,
        differences: Vec::new(),
    }
}

/// Query result for `pilots::status_of_source` and `pilots rerun-status <id>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RerunStatusQuery {
    pub query: String,
    pub record_id: Option<String>,
    pub status: RerunStatus,
    pub results: usize,
    pub cited_revision_run: bool,
    pub note: Option<String>,
}

impl Canonical for RerunStatusQuery {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("cited_revision_run", self.cited_revision_run)?;
            o.str("id", &self.query)?;
            match &self.note {
                Some(n) => o.str("note", n)?,
                None => o.null("note")?,
            }
            match &self.record_id {
                Some(r) => o.str("record_id", r)?,
                None => o.null("record_id")?,
            }
            o.int53("results", self.results as i64)?;
            o.str("status", self.status.as_str())?;
            Ok(())
        })
    }
}

/// Return the derived re-run status of a `SRC-CHK-nn` source identifier (`N38a-10`).
///
/// Fails closed to [`RerunStatus::NotRun`] for any source id that no plan-time record
/// covers (including `SRC-CHK-24` and `SRC-CHK-25`).
#[must_use]
pub fn status_of_source_in(
    reg: &PilotRegister,
    source_id: &str,
    root: Option<&Path>,
    previous: Option<&PilotRegister>,
) -> RerunStatus {
    query_source_status_in(reg, source_id, root, previous).status
}

/// Detailed source-status lookup returning the covering record id, result count,
/// and cited-revision flag.
#[must_use]
pub fn query_source_status_in(
    reg: &PilotRegister,
    source_id: &str,
    root: Option<&Path>,
    previous: Option<&PilotRegister>,
) -> RerunStatusQuery {
    let covering = reg
        .pilots
        .iter()
        .find(|p| p.plan_time && p.covers.iter().any(|c| c == source_id));
    match covering {
        Some(rec) => {
            let derived = derive_plan_time_status(rec, root, previous);
            RerunStatusQuery {
                query: source_id.to_owned(),
                record_id: Some(rec.id.clone()),
                status: derived.rerun_status,
                results: derived.result_count,
                cited_revision_run: derived.cited_revision_run,
                note: derived.note,
            }
        }
        None => RerunStatusQuery {
            query: source_id.to_owned(),
            record_id: None,
            status: RerunStatus::NotRun,
            results: 0,
            cited_revision_run: false,
            note: Some(format!(
                "uncovered source id `{source_id}` (fail-closed not-run)"
            )),
        },
    }
}

/// Query either a plan-time record identifier (`PILOT-PT-*`) or a `SRC-CHK-nn` source id.
///
/// Returns `None` only when `id` is neither a known pilot record nor a `SRC-CHK-nn` id.
#[must_use]
pub fn query_rerun_status_in(
    reg: &PilotRegister,
    id: &str,
    root: Option<&Path>,
    previous: Option<&PilotRegister>,
) -> Option<RerunStatusQuery> {
    if let Some(rec) = reg.get(id) {
        if rec.plan_time {
            let derived = derive_plan_time_status(rec, root, previous);
            return Some(RerunStatusQuery {
                query: id.to_owned(),
                record_id: Some(rec.id.clone()),
                status: derived.rerun_status,
                results: derived.result_count,
                cited_revision_run: derived.cited_revision_run,
                note: derived.note,
            });
        }
        let status = crate::pilots::funding::rerun_status_in(reg, id, root, previous)?;
        return Some(RerunStatusQuery {
            query: id.to_owned(),
            record_id: Some(rec.id.clone()),
            status,
            results: rec.results.len(),
            cited_revision_run: rec.results.iter().any(result_is_cited_revision),
            note: None,
        });
    }
    if is_plan_check_source_id(id) {
        return Some(query_source_status_in(reg, id, root, previous));
    }
    None
}

// ============================================================================
// Append-result path (`pilots append-result <record> --result <file.json>`)
// ============================================================================

/// Outcome of appending one `[[pilot.result]]` via [`append_plan_time_result`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppendResultOutcome {
    pub record_id: String,
    pub derived_status: RerunStatus,
    pub pilot_status: PilotStatus,
    pub result_count: usize,
    pub cited_revision_run: bool,
    pub missing_expected: Vec<String>,
    pub mismatches: Vec<String>,
    pub note: Option<String>,
    pub receipt: String,
}

impl Canonical for AppendResultOutcome {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("cited_revision_run", self.cited_revision_run)?;
            o.array("mismatches", |a| {
                for m in &self.mismatches {
                    a.push_str(m);
                }
                Ok(())
            })?;
            o.array("missing_expected", |a| {
                for m in &self.missing_expected {
                    a.push_str(m);
                }
                Ok(())
            })?;
            match &self.note {
                Some(n) => o.str("note", n)?,
                None => o.null("note")?,
            }
            o.str("receipt", &self.receipt)?;
            o.str("record_id", &self.record_id)?;
            o.int53("results", self.result_count as i64)?;
            o.str("status", self.derived_status.as_str())?;
            Ok(())
        })
    }
}

/// Append one plan-time result JSON document to `record_id` in `reg`.
///
/// Enforces every `N38a-10` append rule:
/// - Rejects unknown records or records outside the `plan_time = true` block.
/// - Rejects JSON documents that carry `"status"` or `"verdict"`.
/// - Rejects a foreign `"bead"` not equal to `rec.rerun_owner` (`unexpected-owner`).
/// - Rejects a mismatched `"protocol_blake3"` (`result-protocol-mismatch`).
/// - Rejects `"synthetic": false`.
/// - Copies the canonical limits (`SRC-REC-05` + `rec.limits_extra`) when `"limits"` is
///   omitted; rejects any explicit `"limits"` that omits or alters any required limit.
/// - Recomputes Row 9's timing ceiling (`composed_full_median / non_solver_residual`)
///   from the re-run's own residual whenever those values are present.
/// - Writes the canonical JSON receipt to `receipt_root/receipts/pilots/<hash>.json`
///   when `receipt` is omitted (or absent in a scratch root), ensuring Rule 2a holds.
pub fn append_plan_time_result(
    reg: &mut PilotRegister,
    record_id: &str,
    json_bytes: &[u8],
    workspace_root: &Path,
    receipt_root: &Path,
) -> Result<AppendResultOutcome, PilotLoadError> {
    let common_limits = load_common_limits(workspace_root)?;

    let Some(rec_idx) = reg.pilots.iter().position(|p| p.id == record_id) else {
        return Err(PilotLoadError::with_reason(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            HarnessReason::PlanTimeRecordUnknown,
            format!("unknown pilot record `{record_id}`"),
        ));
    };
    if !reg.pilots[rec_idx].plan_time {
        return Err(PilotLoadError::with_reason(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            HarnessReason::PlanTimeRecordUnknown,
            format!("record `{record_id}` is outside the `plan_time = true` ledger block"),
        ));
    }

    let admitted = admit(json_bytes, &JsonLimits::default()).map_err(|e| {
        PilotLoadError::parse(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            format!("invalid result JSON: {e}"),
        )
    })?;
    let root_obj = &admitted.root().value;
    if root_obj.as_object().is_none() {
        return Err(PilotLoadError::parse(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            "result JSON root must be an object",
        ));
    }

    // Rule: document must carry NO status or verdict.
    if let Some(st) = root_obj.get("status") {
        let raw = json_scalar_to_string(&st.value).unwrap_or_else(|| "<non-scalar>".to_owned());
        return Err(PilotLoadError::with_reason(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            HarnessReason::PilotPartMissing,
            format!(
                "result JSON must not state `status` (`{raw}`); status is derived by the ledger"
            ),
        ));
    }
    if let Some(vd) = root_obj.get("verdict") {
        let raw = json_scalar_to_string(&vd.value).unwrap_or_else(|| "<non-scalar>".to_owned());
        return Err(PilotLoadError::with_reason(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            HarnessReason::PilotPartMissing,
            format!(
                "result JSON must not state `verdict` (`{raw}`); verdict is derived by the ledger"
            ),
        ));
    }

    let bead = require_json_str(root_obj, "bead", record_id)?;
    let expected_owner = reg.pilots[rec_idx]
        .rerun_owner
        .as_deref()
        .or_else(|| canonical_rerun_owner(record_id))
        .unwrap_or("");
    if reg.pilots[rec_idx].rerun_owners.len() > 1 || bead != expected_owner {
        return Err(PilotLoadError::with_reason(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            HarnessReason::UnexpectedOwner,
            format!(
                "result `bead` `{bead}` does not match record `{record_id}` re-run owner `{expected_owner}`"
            ),
        ));
    }

    let date = require_json_str(root_obj, "date", record_id)?;
    let protocol_blake3 = require_json_str(root_obj, "protocol_blake3", record_id)?;
    let reg_hash = reg.pilots[rec_idx].protocol.normalized_hash();
    let res_hash = normalize_blake3_hex(&protocol_blake3);
    match (reg_hash, res_hash) {
        (Some(eh), Some(oh)) if eh == oh => {}
        _ => {
            return Err(PilotLoadError::with_reason(
                PILOTS_PATH,
                Some(record_id.to_owned()),
                HarnessReason::ResultProtocolMismatch,
                format!(
                    "result `protocol_blake3` `{protocol_blake3}` does not match registered `{}`",
                    reg.pilots[rec_idx].protocol.blake3
                ),
            ));
        }
    }

    let site_raw = require_json_str(root_obj, "site", record_id)?;
    let site = PilotSite::parse(&site_raw).ok_or_else(|| {
        PilotLoadError::parse(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            format!("invalid `site` `{site_raw}`"),
        )
    })?;
    let environment = require_json_str(root_obj, "environment", record_id)?;
    let commands = require_json_str_array(root_obj, "commands", record_id)?;
    let commit = require_json_str(root_obj, "commit", record_id)?;
    let hardware_fingerprint = require_json_str(root_obj, "hardware_fingerprint", record_id)?;
    let seed = require_json_scalar_str(root_obj, "seed", record_id)?;
    let archive_revision = opt_json_str(root_obj, "archive_revision", record_id)?;
    let archive_digest = opt_json_str(root_obj, "archive_digest", record_id)?;

    if let Some(syn_node) = root_obj.get("synthetic")
        && syn_node.value.as_bool() != Some(true)
    {
        return Err(PilotLoadError::with_reason(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            HarnessReason::PilotPartMissing,
            "plan-time pilot results must carry `synthetic = true`",
        ));
    }

    // Limits check: copy stored text if omitted; refuse altered/incomplete text if provided.
    let required_limits = required_limits_for_record(&reg.pilots[rec_idx], &common_limits);
    let limits = if let Some(lim_node) = root_obj.get("limits") {
        let provided = json_to_str_array(&lim_node.value, "limits", record_id)?;
        verify_limits_exact(record_id, &provided, &required_limits)?;
        provided
    } else {
        required_limits
    };

    // Parse observed values (either JSON object `{ name: val }` or array `[{ name, observed }]`).
    let mut obs_map = parse_json_values_map(root_obj, record_id)?;

    // Row 9 special rule: recompute timing ceiling from re-run's own full median and residual,
    // never blindly copying the recorded 1.46.
    if record_id == "PILOT-PT-09" {
        let full_opt = obs_map
            .get("composed_full_median")
            .or_else(|| obs_map.get("composed_full_median_us"))
            .or_else(|| obs_map.get("full_median_us"))
            .cloned();
        let res_opt = obs_map
            .get("non_solver_residual")
            .or_else(|| obs_map.get("non_solver_residual_us"))
            .or_else(|| obs_map.get("residual_us"))
            .cloned();
        if let (Some(full_s), Some(res_s)) = (full_opt, res_opt)
            && let Some(recomputed) = recompute_timing_ceiling(&full_s, &res_s)
        {
            obs_map.insert("zero_cost_solver_ceiling_warm".to_owned(), recomputed);
        }
    }

    // Build ordered ResultValue entries aligned to `rec.expected`, plus any extra observed fields.
    let mut values = Vec::new();
    let mut seen_names: BTreeSet<String> = BTreeSet::new();
    for exp in &reg.pilots[rec_idx].expected {
        if let Some(obs) = obs_map.get(&exp.name) {
            seen_names.insert(exp.name.clone());
            values.push(ResultValue {
                name: exp.name.clone(),
                observed: obs.clone(),
                expected: exp.value.clone(),
                kind: exp.kind.clone(),
            });
        }
    }
    for (k, v) in &obs_map {
        if !seen_names.contains(k) {
            values.push(ResultValue {
                name: k.clone(),
                observed: v.clone(),
                expected: String::new(),
                kind: "observed".to_owned(),
            });
        }
    }

    // Compute next monotonic ledger_seq strictly greater than protocol and prior results.
    let ledger_seq = match opt_json_str(root_obj, "ledger_seq", record_id)? {
        Some(seq) => Some(seq),
        None => Some(next_ledger_seq(&reg.pilots[rec_idx])),
    };

    // Determine receipt digest and ensure receipt file is committed under `receipt_root`.
    let receipt = match opt_json_str(root_obj, "receipt", record_id)? {
        Some(r) => {
            if r.strip_prefix("blake3:")
                .and_then(normalize_blake3_hex)
                .is_none()
            {
                return Err(PilotLoadError::with_reason(
                    PILOTS_PATH,
                    Some(record_id.to_owned()),
                    HarnessReason::PilotReceiptUncommitted,
                    format!("invalid `receipt` digest `{r}` (expected `blake3:<64-lower-hex>`)"),
                ));
            }
            r
        }
        None => {
            let hash = hash_blob(json_bytes).to_hex();
            let dir = receipt_root.join("receipts/pilots");
            fs::create_dir_all(&dir).map_err(|e| {
                PilotLoadError::parse(
                    PILOTS_PATH,
                    Some(record_id.to_owned()),
                    format!("create `{}` failed: {e}", dir.display()),
                )
            })?;
            let path = dir.join(format!("{hash}.json"));
            fs::write(&path, json_bytes).map_err(|e| {
                PilotLoadError::parse(
                    PILOTS_PATH,
                    Some(record_id.to_owned()),
                    format!("write receipt `{}` failed: {e}", path.display()),
                )
            })?;
            format!("blake3:{hash}")
        }
    };

    // Evaluate this candidate result first so its per-result verdict is accurate.
    let mut candidate = PilotResult {
        date,
        ledger_seq,
        protocol_blake3: if protocol_blake3.starts_with("blake3:") {
            protocol_blake3
        } else {
            format!("blake3:{protocol_blake3}")
        },
        site,
        environment,
        commands,
        values,
        verdict: PilotStatus::Reproduced,
        limits,
        receipt: receipt.clone(),
        synthetic: true,
        decisive_note: None,
        bead: Some(bead),
        commit: Some(commit),
        hardware_fingerprint: Some(hardware_fingerprint),
        seed: Some(seed),
        archive_revision,
        archive_digest,
    };

    let eval = evaluate_result_against_expected(&reg.pilots[rec_idx], &candidate);
    candidate.verdict = if eval.reproduced {
        PilotStatus::Reproduced
    } else {
        PilotStatus::Differs
    };

    // Append immutably and derive the overall record status across ALL results.
    reg.pilots[rec_idx].results.push(candidate);
    let derived = derive_plan_time_status(&reg.pilots[rec_idx], Some(receipt_root), None);
    reg.pilots[rec_idx].status = derived.pilot_status;

    Ok(AppendResultOutcome {
        record_id: record_id.to_owned(),
        derived_status: derived.rerun_status,
        pilot_status: derived.pilot_status,
        result_count: derived.result_count,
        cited_revision_run: derived.cited_revision_run,
        missing_expected: eval.missing,
        mismatches: eval.mismatches.into_iter().map(|m| m.to_string()).collect(),
        note: derived.note,
        receipt,
    })
}

fn verify_limits_exact(
    record_id: &str,
    provided: &[String],
    required: &[String],
) -> Result<(), PilotLoadError> {
    if provided.len() != required.len() {
        return Err(PilotLoadError::with_reason(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            HarnessReason::PilotPartMissing,
            format!(
                "result `limits` count {} differs from required {} (three common limits from `{ARCHIVE_SOURCE_ID}` plus record `limits_extra`)",
                provided.len(),
                required.len()
            ),
        ));
    }
    for (idx, (got, exp)) in provided.iter().zip(required.iter()).enumerate() {
        if got != exp {
            return Err(PilotLoadError::with_reason(
                PILOTS_PATH,
                Some(record_id.to_owned()),
                HarnessReason::PilotPartMissing,
                format!("result `limits[{idx}]` differs from stored text of record"),
            ));
        }
    }
    Ok(())
}

fn next_ledger_seq(rec: &PilotRecord) -> String {
    let mut max_seq = rec.protocol.ledger_seq.trim().parse::<u64>().unwrap_or(1);
    for r in &rec.results {
        if let Some(ref s) = r.ledger_seq
            && let Ok(n) = s.trim().parse::<u64>()
            && n > max_seq
        {
            max_seq = n;
        }
    }
    format!("{:04}", max_seq + 1)
}

fn require_json_str(obj: &Json<'_>, key: &str, record_id: &str) -> Result<String, PilotLoadError> {
    let Some(sp) = obj.get(key) else {
        return Err(PilotLoadError::parse(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            format!("result JSON missing required string field `{key}`"),
        ));
    };
    let Some(s) = sp.value.as_str() else {
        return Err(PilotLoadError::parse(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            format!("result JSON field `{key}` must be a string"),
        ));
    };
    if s.trim().is_empty() {
        return Err(PilotLoadError::parse(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            format!("result JSON field `{key}` must be non-empty"),
        ));
    }
    Ok(s.to_owned())
}

fn opt_json_str(
    obj: &Json<'_>,
    key: &str,
    record_id: &str,
) -> Result<Option<String>, PilotLoadError> {
    let Some(sp) = obj.get(key) else {
        return Ok(None);
    };
    if sp.value.is_null() {
        return Ok(None);
    }
    let Some(s) = sp.value.as_str() else {
        return Err(PilotLoadError::parse(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            format!("result JSON field `{key}` must be a string or null"),
        ));
    };
    Ok(Some(s.to_owned()))
}

fn require_json_scalar_str(
    obj: &Json<'_>,
    key: &str,
    record_id: &str,
) -> Result<String, PilotLoadError> {
    let Some(sp) = obj.get(key) else {
        return Err(PilotLoadError::parse(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            format!("result JSON missing required field `{key}`"),
        ));
    };
    json_scalar_to_string(&sp.value).ok_or_else(|| {
        PilotLoadError::parse(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            format!("result JSON field `{key}` must be a scalar (string, number, or bool)"),
        )
    })
}

fn require_json_str_array(
    obj: &Json<'_>,
    key: &str,
    record_id: &str,
) -> Result<Vec<String>, PilotLoadError> {
    let Some(sp) = obj.get(key) else {
        return Err(PilotLoadError::parse(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            format!("result JSON missing required string array `{key}`"),
        ));
    };
    json_to_str_array(&sp.value, key, record_id)
}

fn json_to_str_array(
    val: &Json<'_>,
    key: &str,
    record_id: &str,
) -> Result<Vec<String>, PilotLoadError> {
    let Some(items) = val.as_array() else {
        return Err(PilotLoadError::parse(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            format!("result JSON field `{key}` must be an array of strings"),
        ));
    };
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let Some(s) = item.value.as_str() else {
            return Err(PilotLoadError::parse(
                PILOTS_PATH,
                Some(record_id.to_owned()),
                format!("result JSON `{key}[{idx}]` must be a string"),
            ));
        };
        out.push(s.to_owned());
    }
    Ok(out)
}

fn json_scalar_to_string(val: &Json<'_>) -> Option<String> {
    match val {
        Json::Str(s) => Some(s.clone()),
        Json::Num(lex) => Some((*lex).to_owned()),
        Json::Bool(b) => Some(if *b {
            "true".to_owned()
        } else {
            "false".to_owned()
        }),
        Json::Null | Json::Arr(_) | Json::Obj(_) => None,
    }
}

fn parse_json_values_map(
    obj: &Json<'_>,
    record_id: &str,
) -> Result<BTreeMap<String, String>, PilotLoadError> {
    let Some(sp) = obj.get("values") else {
        return Err(PilotLoadError::parse(
            PILOTS_PATH,
            Some(record_id.to_owned()),
            "result JSON missing required `values` field",
        ));
    };
    let mut map = BTreeMap::new();
    match &sp.value {
        Json::Obj(members) => {
            for m in members {
                let s = json_scalar_to_string(&m.value.value).ok_or_else(|| {
                    PilotLoadError::parse(
                        PILOTS_PATH,
                        Some(record_id.to_owned()),
                        format!("result JSON `values.{}` must be scalar", m.name),
                    )
                })?;
                map.insert(m.name.clone(), s);
            }
        }
        Json::Arr(items) => {
            for (idx, item) in items.iter().enumerate() {
                let name = item
                    .value
                    .get("name")
                    .and_then(|s| s.value.as_str())
                    .ok_or_else(|| {
                        PilotLoadError::parse(
                            PILOTS_PATH,
                            Some(record_id.to_owned()),
                            format!("result JSON `values[{idx}]` missing string `name`"),
                        )
                    })?;
                let obs = item
                    .value
                    .get("observed")
                    .and_then(|s| json_scalar_to_string(&s.value))
                    .ok_or_else(|| {
                        PilotLoadError::parse(
                            PILOTS_PATH,
                            Some(record_id.to_owned()),
                            format!("result JSON `values[{idx}]` missing scalar `observed`"),
                        )
                    })?;
                map.insert(name.to_owned(), obs);
            }
        }
        _ => {
            return Err(PilotLoadError::parse(
                PILOTS_PATH,
                Some(record_id.to_owned()),
                "result JSON `values` must be an object or array of {name, observed}",
            ));
        }
    }
    Ok(map)
}

// ============================================================================
// Completeness check & source cross-check
// ============================================================================

/// One finding from [`check_plan_time_ledger`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanTimeFinding {
    pub record_id: Option<String>,
    pub reason: Option<HarnessReason>,
    pub rule: String,
    pub detail: String,
}

impl fmt::Display for PlanTimeFinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prefix = match &self.record_id {
            Some(id) => format!("[{}] ({id}) ", self.rule),
            None => format!("[{}] ", self.rule),
        };
        match self.reason {
            Some(r) => write!(
                f,
                "{}",
                r.format_failure_line(&format!("{prefix}{}", self.detail))
            ),
            None => write!(f, "{prefix}{}", self.detail),
        }
    }
}

/// Complete status and audit report for the plan-time pilot ledger (`N38a-10`, `GATE-GAUNT-08`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanTimeLedgerReport {
    pub header_disclaimer: String,
    pub first_common_limit: String,
    pub twenty_statuses: Vec<PlanTimeRecordStatus>,
    pub supplementary_statuses: Vec<PlanTimeRecordStatus>,
    pub rerun_count: usize,
    pub reproduced_count: usize,
    pub differing_count: usize,
    pub not_run_count: usize,
    pub missing_reruns: Vec<String>,
    pub differences: Vec<String>,
    pub uncovered_sources: Vec<String>,
    pub findings: Vec<PlanTimeFinding>,
    pub gate_gaunt_08_rerun_clause_met: bool,
    pub summary_line: String,
}

impl PlanTimeLedgerReport {
    /// True iff no ledger invariant failed (including missing reruns when required).
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.findings.is_empty()
    }
}

impl Canonical for PlanTimeLedgerReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("differences", |a| {
                for d in &self.differences {
                    a.push_str(d);
                }
                Ok(())
            })?;
            o.int53("differing", self.differing_count as i64)?;
            o.array("findings", |a| {
                for fnd in &self.findings {
                    a.push_object(|fo| {
                        fo.str("detail", &fnd.detail)?;
                        match fnd.reason {
                            Some(r) => fo.str("reason", r.as_str())?,
                            None => fo.null("reason")?,
                        }
                        match &fnd.record_id {
                            Some(id) => fo.str("record_id", id)?,
                            None => fo.null("record_id")?,
                        }
                        fo.str("rule", &fnd.rule)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.str("first_common_limit", &self.first_common_limit)?;
            o.bool(
                "gate_gaunt_08_rerun_clause_met",
                self.gate_gaunt_08_rerun_clause_met,
            )?;
            o.str("header_disclaimer", &self.header_disclaimer)?;
            o.array("missing_reruns", |a| {
                for m in &self.missing_reruns {
                    a.push_str(m);
                }
                Ok(())
            })?;
            o.int53("not_run", self.not_run_count as i64)?;
            o.bool("ok", self.is_ok())?;
            o.int53("reproduced", self.reproduced_count as i64)?;
            o.int53("rerun", self.rerun_count as i64)?;
            o.str("summary_line", &self.summary_line)?;
            o.array("supplementary", |a| {
                for s in &self.supplementary_statuses {
                    a.push_object(|so| {
                        so.bool("cited_revision_run", s.cited_revision_run)?;
                        so.str("id", &s.id)?;
                        so.int53("results", s.result_count as i64)?;
                        so.str("status", s.rerun_status.as_str())?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.array("twenty", |a| {
                for t in &self.twenty_statuses {
                    a.push_object(|to| {
                        to.bool("cited_revision_run", t.cited_revision_run)?;
                        to.str("id", &t.id)?;
                        to.int53("results", t.result_count as i64)?;
                        to.str("status", t.rerun_status.as_str())?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.array("uncovered_sources", |a| {
                for u in &self.uncovered_sources {
                    a.push_str(u);
                }
                Ok(())
            })?;
            Ok(())
        })
    }
}

/// Validate the plan-time pilot ledger (`N38a-10` completeness clauses (a)–(e)) and
/// evaluate `GATE-GAUNT-08`'s re-run clause from the ledger alone.
///
/// When `require_all_twenty_rerun` is `true`, every one of `PILOT-PT-01..20` must carry
/// at least one reproducing or differing result (with a cited-revision result on archive
/// records); any pilot without one is reported in `missing_reruns` and fails `is_ok()`.
pub fn check_plan_time_ledger(
    reg: &PilotRegister,
    root: &Path,
    require_all_twenty_rerun: bool,
) -> Result<PlanTimeLedgerReport, PilotLoadError> {
    let common_limits = load_common_limits(root)?;
    let first_common_limit = common_limits
        .first()
        .cloned()
        .unwrap_or_else(|| HEADER_DISCLAIMER.to_owned());

    let mut findings: Vec<PlanTimeFinding> = Vec::new();
    let mut pt_by_id: BTreeMap<&str, &PilotRecord> = BTreeMap::new();
    for rec in &reg.pilots {
        if rec.plan_time {
            pt_by_id.insert(rec.id.as_str(), rec);
        }
    }

    // (a) Check all 20 seed records and 4 supplementary records exist, with no stray plan_time ids.
    for id in PLAN_TIME_TWENTY_IDS {
        match pt_by_id.get(id) {
            None => findings.push(PlanTimeFinding {
                record_id: Some(id.to_owned()),
                reason: Some(HarnessReason::Missing),
                rule: "plan-time.seed-missing".to_owned(),
                detail: format!("missing required plan-time seed record `{id}`"),
            }),
            Some(rec) => {
                if rec.set.as_deref() != Some("§38.5") {
                    findings.push(PlanTimeFinding {
                        record_id: Some(id.to_owned()),
                        reason: None,
                        rule: "plan-time.set".to_owned(),
                        detail: format!("expected `set = \"§38.5\"`, found `{:?}`", rec.set),
                    });
                }
            }
        }
    }
    for id in PLAN_TIME_SUPPLEMENTARY_IDS {
        match pt_by_id.get(id) {
            None => findings.push(PlanTimeFinding {
                record_id: Some(id.to_owned()),
                reason: Some(HarnessReason::Missing),
                rule: "plan-time.supplementary-missing".to_owned(),
                detail: format!("missing required supplementary record `{id}`"),
            }),
            Some(rec) => {
                if rec.set.as_deref() != Some("supplementary") {
                    findings.push(PlanTimeFinding {
                        record_id: Some(id.to_owned()),
                        reason: None,
                        rule: "plan-time.set".to_owned(),
                        detail: format!(
                            "expected `set = \"supplementary\"`, found `{:?}`",
                            rec.set
                        ),
                    });
                }
            }
        }
    }

    // (b), (d), (e) Per-record metadata, single owner (`unexpected-owner`), bundle_receipt,
    // limits_extra, covers uniqueness, and appended result integrity.
    let mut src_cover_map: BTreeMap<String, String> = BTreeMap::new();
    for id in PLAN_TIME_ALL_IDS {
        let Some(&rec) = pt_by_id.get(id) else {
            continue;
        };

        if rec.synthetic != Some(true) {
            findings.push(PlanTimeFinding {
                record_id: Some(id.to_owned()),
                reason: None,
                rule: "plan-time.synthetic".to_owned(),
                detail: "plan-time seed record must declare `synthetic = true`".to_owned(),
            });
        }
        if rec.expected.is_empty() {
            findings.push(PlanTimeFinding {
                record_id: Some(id.to_owned()),
                reason: Some(HarnessReason::PilotPartMissing),
                rule: "plan-time.expected-empty".to_owned(),
                detail: "plan-time seed record must carry at least one typed expected value"
                    .to_owned(),
            });
        }

        // Single-owner check (`unexpected-owner` on rows 19/20 or any mismatching/extra owner).
        let canonical_owner = canonical_rerun_owner(id).unwrap_or("");
        if rec.rerun_owners.len() != 1 || rec.rerun_owner.as_deref() != Some(canonical_owner) {
            findings.push(PlanTimeFinding {
                record_id: Some(id.to_owned()),
                reason: Some(HarnessReason::UnexpectedOwner),
                rule: "plan-time.owner".to_owned(),
                detail: format!(
                    "expected sole `rerun_owner = \"{canonical_owner}\"`, found `{:?}`",
                    rec.rerun_owners
                ),
            });
        }

        // bundle_receipt check
        match rec.bundle_receipt.as_deref() {
            Some(r) if is_valid_bundle_receipt(r) => {}
            other => findings.push(PlanTimeFinding {
                record_id: Some(id.to_owned()),
                reason: Some(HarnessReason::PilotPartMissing),
                rule: "plan-time.bundle-receipt".to_owned(),
                detail: format!(
                    "invalid or missing `bundle_receipt` `{other:?}` (expected `sha256:<64hex>`, `{RECEIPT_SCRIPT_NOT_RETAINED}`, `{RECEIPT_NOT_IN_RECORD}`, or `{RECEIPT_UNAVAILABLE}`)"
                ),
            }),
        }

        // Fourth-limit check
        let needs_fourth = FOURTH_LIMIT_ROWS.contains(&id);
        if needs_fourth && !rec.limits_extra.iter().any(|l| l == FOURTH_LIMIT_TEXT) {
            findings.push(PlanTimeFinding {
                record_id: Some(id.to_owned()),
                reason: Some(HarnessReason::PilotPartMissing),
                rule: "plan-time.fourth-limit".to_owned(),
                detail: "missing required fourth limit in `limits_extra`".to_owned(),
            });
        } else if !needs_fourth && !rec.limits_extra.is_empty() {
            findings.push(PlanTimeFinding {
                record_id: Some(id.to_owned()),
                reason: None,
                rule: "plan-time.fourth-limit".to_owned(),
                detail: format!(
                    "record `{id}` should not carry `limits_extra` (found {})",
                    rec.limits_extra.len()
                ),
            });
        }

        // `covers` uniqueness check
        for src_id in &rec.covers {
            if !is_plan_check_source_id(src_id) {
                findings.push(PlanTimeFinding {
                    record_id: Some(id.to_owned()),
                    reason: None,
                    rule: "plan-time.covers-invalid".to_owned(),
                    detail: format!("`covers` names unknown plan-check source id `{src_id}`"),
                });
            } else if let Some(prev_rec) = src_cover_map.insert(src_id.clone(), id.to_owned()) {
                findings.push(PlanTimeFinding {
                    record_id: Some(id.to_owned()),
                    reason: None,
                    rule: "plan-time.covers-duplicate".to_owned(),
                    detail: format!(
                        "`{src_id}` is covered by both `{prev_rec}` and `{id}` (at most one allowed)"
                    ),
                });
            }
        }

        // Validate every appended result's `synthetic = true`, exact limits, and owner.
        let required_limits = required_limits_for_record(rec, &common_limits);
        for (ridx, res) in rec.results.iter().enumerate() {
            if !res.synthetic {
                findings.push(PlanTimeFinding {
                    record_id: Some(id.to_owned()),
                    reason: None,
                    rule: "plan-time.result-synthetic".to_owned(),
                    detail: format!("result[{ridx}] must carry `synthetic = true`"),
                });
            }
            if let Some(ref b) = res.bead
                && b != canonical_owner
            {
                findings.push(PlanTimeFinding {
                    record_id: Some(id.to_owned()),
                    reason: Some(HarnessReason::UnexpectedOwner),
                    rule: "plan-time.result-owner".to_owned(),
                    detail: format!(
                        "result[{ridx}] bead `{b}` does not match owner `{canonical_owner}`"
                    ),
                });
            }
            if let Err(err) = verify_limits_exact(id, &res.limits, &required_limits) {
                findings.push(PlanTimeFinding {
                    record_id: Some(id.to_owned()),
                    reason: err.reason,
                    rule: "plan-time.result-limits".to_owned(),
                    detail: format!("result[{ridx}]: {}", err.detail),
                });
            }
        }

        // Truthfulness check: a record marked `reproduced` must actually reproduce under derived rules.
        let derived = derive_plan_time_status(rec, Some(root), None);
        if rec.status == PilotStatus::Reproduced && derived.rerun_status != RerunStatus::Reproduced
        {
            findings.push(PlanTimeFinding {
                record_id: Some(id.to_owned()),
                reason: Some(HarnessReason::PlanTimeDiffers),
                rule: "plan-time.false-reproduced".to_owned(),
                detail: format!(
                    "record marked `reproduced` but derived status is `{}` ({})",
                    derived.rerun_status,
                    if derived.differences.is_empty() {
                        derived.note.clone().unwrap_or_else(|| {
                            "missing reproducing cited-revision result".to_owned()
                        })
                    } else {
                        derived.differences.join("; ")
                    }
                ),
            });
        }
    }

    // Collect uncovered `SRC-CHK-nn` ids in canonical order.
    let uncovered_sources: Vec<String> = PLAN_CHECK_SOURCE_IDS
        .iter()
        .filter(|&&sid| !src_cover_map.contains_key(sid))
        .map(|&s| s.to_owned())
        .collect();

    // Summarize the 20 core rows (and separately the 4 supplementary rows).
    let mut twenty_statuses = Vec::with_capacity(20);
    let mut supplementary_statuses = Vec::with_capacity(4);
    let mut rerun_count = 0usize;
    let mut reproduced_count = 0usize;
    let mut differing_count = 0usize;
    let mut not_run_count = 0usize;
    let mut missing_reruns = Vec::new();
    let mut differences = Vec::new();

    for id in PLAN_TIME_TWENTY_IDS {
        let Some(&rec) = pt_by_id.get(id) else {
            not_run_count += 1;
            missing_reruns.push(id.to_owned());
            continue;
        };
        let st = derive_plan_time_status(rec, Some(root), None);
        match st.rerun_status {
            RerunStatus::Reproduced => {
                rerun_count += 1;
                reproduced_count += 1;
            }
            RerunStatus::Differs => {
                rerun_count += 1;
                differing_count += 1;
                for d in &st.differences {
                    differences.push(format!("{id}: {d}"));
                }
            }
            RerunStatus::NotRun | RerunStatus::Void => {
                not_run_count += 1;
                missing_reruns.push(id.to_owned());
                if require_all_twenty_rerun {
                    findings.push(PlanTimeFinding {
                        record_id: Some(id.to_owned()),
                        reason: Some(HarnessReason::PlanTimeNotRun),
                        rule: "plan-time.missing-rerun".to_owned(),
                        detail: format!(
                            "plan-time pilot `{id}` has no complete cited-revision re-run result (status={})",
                            st.rerun_status
                        ),
                    });
                }
            }
        }
        twenty_statuses.push(st);
    }

    for id in PLAN_TIME_SUPPLEMENTARY_IDS {
        if let Some(&rec) = pt_by_id.get(id) {
            supplementary_statuses.push(derive_plan_time_status(rec, Some(root), None));
        }
    }

    let summary_line = if differences.is_empty() {
        format!(
            "pilots re-run {rerun_count} of 20, reproduced {reproduced_count}, differing {differing_count}, differences: none"
        )
    } else {
        format!(
            "pilots re-run {rerun_count} of 20, reproduced {reproduced_count}, differing {differing_count}, differences: {}",
            differences.join("; ")
        )
    };

    let gate_gaunt_08_rerun_clause_met =
        rerun_count == 20 && reproduced_count == 20 && differing_count == 0 && findings.is_empty();

    Ok(PlanTimeLedgerReport {
        header_disclaimer: HEADER_DISCLAIMER.to_owned(),
        first_common_limit,
        twenty_statuses,
        supplementary_statuses,
        rerun_count,
        reproduced_count,
        differing_count,
        not_run_count,
        missing_reruns,
        differences,
        uncovered_sources,
        findings,
        gate_gaunt_08_rerun_clause_met,
        summary_line,
    })
}

fn is_valid_bundle_receipt(raw: &str) -> bool {
    if raw == RECEIPT_SCRIPT_NOT_RETAINED
        || raw == RECEIPT_NOT_IN_RECORD
        || raw == RECEIPT_UNAVAILABLE
    {
        return true;
    }
    if let Some(hex) = raw.strip_prefix("sha256:") {
        return hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    }
    false
}

/// One mismatch discovered by [`check_ledger_and_sources_agree`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceAgreementMismatch {
    pub rule: String,
    pub record_id: String,
    pub source_id: String,
    pub figure_name: String,
    pub ledger_value: String,
    pub source_value: String,
}

impl fmt::Display for SourceAgreementMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} vs {}:{}: ledger `{}` != source `{}`",
            self.rule,
            self.record_id,
            self.source_id,
            self.figure_name,
            self.ledger_value,
            self.source_value
        )
    }
}

/// Cross-check (f) (`ledger_and_sources_agree`): verify every expected figure in the
/// plan-time ledger that references a `SRC-CHK-nn` figure in `registries/sources.toml`
/// agrees under exact typed comparison.
///
/// Any mismatch is returned with rule `pilot.expected-differs-from-source` naming both values.
pub fn check_ledger_and_sources_agree(
    reg: &PilotRegister,
    root: &Path,
) -> Result<Vec<SourceAgreementMismatch>, PilotLoadError> {
    let sources_reg = sources::load(&root.join(SOURCES_PATH)).map_err(|e| {
        PilotLoadError::parse(
            SOURCES_PATH,
            None,
            format!("failed to load `{SOURCES_PATH}`: {e}"),
        )
    })?;
    Ok(check_ledger_and_sources_agree_in(reg, &sources_reg))
}

/// Pure in-memory cross-check between a [`PilotRegister`] and a [`SourceRegister`].
#[must_use]
pub fn check_ledger_and_sources_agree_in(
    reg: &PilotRegister,
    sources_reg: &SourceRegister,
) -> Vec<SourceAgreementMismatch> {
    let mut mismatches = Vec::new();

    for rec in &reg.pilots {
        if !rec.plan_time {
            continue;
        }
        // Every `covers` entry must exist as a `plan-check` in sources.toml.
        for src_id in &rec.covers {
            match sources_reg.get(src_id) {
                None => mismatches.push(SourceAgreementMismatch {
                    rule: RULE_EXPECTED_DIFFERS_FROM_SOURCE.to_owned(),
                    record_id: rec.id.clone(),
                    source_id: src_id.clone(),
                    figure_name: "<source>".to_owned(),
                    ledger_value: "covered".to_owned(),
                    source_value: "missing".to_owned(),
                }),
                Some(src) if src.kind != SourceKind::PlanCheck => {
                    mismatches.push(SourceAgreementMismatch {
                        rule: RULE_EXPECTED_DIFFERS_FROM_SOURCE.to_owned(),
                        record_id: rec.id.clone(),
                        source_id: src_id.clone(),
                        figure_name: "<kind>".to_owned(),
                        ledger_value: "plan-check".to_owned(),
                        source_value: src.kind.as_str().to_owned(),
                    });
                }
                Some(_) => {}
            }
        }

        // Every expected value with `source_ref = "SRC-CHK-nn:<figure_name>"` must match
        // the source register's typed figure exactly.
        for ev in &rec.expected {
            let Some(ref sref) = ev.source_ref else {
                continue;
            };
            let Some((src_id, fig_name)) = sref.split_once(':') else {
                mismatches.push(SourceAgreementMismatch {
                    rule: RULE_EXPECTED_DIFFERS_FROM_SOURCE.to_owned(),
                    record_id: rec.id.clone(),
                    source_id: sref.clone(),
                    figure_name: ev.name.clone(),
                    ledger_value: ev.value.clone(),
                    source_value: "<malformed source_ref>".to_owned(),
                });
                continue;
            };
            let Some(src) = sources_reg.get(src_id) else {
                mismatches.push(SourceAgreementMismatch {
                    rule: RULE_EXPECTED_DIFFERS_FROM_SOURCE.to_owned(),
                    record_id: rec.id.clone(),
                    source_id: src_id.to_owned(),
                    figure_name: fig_name.to_owned(),
                    ledger_value: ev.value.clone(),
                    source_value: "<missing source>".to_owned(),
                });
                continue;
            };
            let fig_opt = src
                .readings
                .iter()
                .flat_map(|r| r.figures.iter())
                .find(|f| f.name == fig_name);
            let Some(fig) = fig_opt else {
                mismatches.push(SourceAgreementMismatch {
                    rule: RULE_EXPECTED_DIFFERS_FROM_SOURCE.to_owned(),
                    record_id: rec.id.clone(),
                    source_id: src_id.to_owned(),
                    figure_name: fig_name.to_owned(),
                    ledger_value: ev.value.clone(),
                    source_value: "<missing figure>".to_owned(),
                });
                continue;
            };
            if !exact_values_equal(&ev.value, &fig.value) {
                mismatches.push(SourceAgreementMismatch {
                    rule: RULE_EXPECTED_DIFFERS_FROM_SOURCE.to_owned(),
                    record_id: rec.id.clone(),
                    source_id: src_id.to_owned(),
                    figure_name: fig_name.to_owned(),
                    ledger_value: ev.value.clone(),
                    source_value: fig.value.clone(),
                });
            }
        }
    }

    mismatches
}

/// Render a deterministic human-readable status report for the plan-time pilot ledger.
///
/// Prints the mandatory header disclaimer (`none uses FrankenSim dynamics, contact or a
/// real sensor pipeline`) and the first limit of `SRC-REC-05`, followed by the M0 summary
/// line, the 20 + 4 status table, uncovered `SRC-CHK-nn` ids, and `GATE-GAUNT-08` status.
#[must_use]
pub fn render_plan_time_report(report: &PlanTimeLedgerReport) -> String {
    let mut out = String::new();
    out.push_str("# FrankenRobotics Plan-Time Pilot Ledger (N38a-10, §38.5)\n\n");
    out.push_str(&format!(
        "**Limits (header):** {}\n",
        report.header_disclaimer
    ));
    out.push_str(&format!(
        "**First limit (SRC-REC-05):** {}\n\n",
        report.first_common_limit
    ));
    out.push_str(&format!("Summary: {}\n", report.summary_line));
    out.push_str(&format!(
        "GATE-GAUNT-08 re-run clause: {}\n",
        if report.gate_gaunt_08_rerun_clause_met {
            "PASS"
        } else {
            "NOT-MET"
        }
    ));
    out.push_str(&format!(
        "Uncovered SRC-CHK ids (fail-closed not-run): {}\n\n",
        if report.uncovered_sources.is_empty() {
            "none".to_owned()
        } else {
            report.uncovered_sources.join(", ")
        }
    ));
    out.push_str("| ID | Set | Status | Results | Cited revision |\n");
    out.push_str("|---|---|---|---|---|\n");
    for st in &report.twenty_statuses {
        out.push_str(&format!(
            "| {} | §38.5 | {} | {} | {} |\n",
            st.id,
            st.rerun_status.as_str(),
            st.result_count,
            if st.cited_revision_run { "yes" } else { "no" }
        ));
    }
    for st in &report.supplementary_statuses {
        out.push_str(&format!(
            "| {} | supplementary | {} | {} | {} |\n",
            st.id,
            st.rerun_status.as_str(),
            st.result_count,
            if st.cited_revision_run { "yes" } else { "no" }
        ));
    }
    out
}

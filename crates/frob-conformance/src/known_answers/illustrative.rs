#![deny(unsafe_code)]

//! Two formulas served by two illustrative cards each, kept as separate fixture identities
//! (`N38b-48`, `ADR-GAUNT-06`, Appendix M.37, `GATE-GAUNT-02`).
//!
//! Covers:
//! - Pair 1 (`formula = "inelastic-closure"`): `KA-302` (`backlash-closure/actuator-card`) and
//!   `KA-403` (`backlash-closure/contact-card`).
//! - Pair 2 (`formula = "thermal-critical-current"`): `KA-308` (`thermal-runaway/chapter-card`)
//!   and `KA-185` (`thermal-runaway/construction-card`), plus evaluation of the third adopted
//!   card (`KA-836`, `thermal-runaway-card2`, out of scope for registry tagging here).
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::fs;
use std::path::Path;

use frob_core::canon::{CanonError, Canonical, Value as CanonValue, to_canonical};
use frob_core::testkit::registry::{Row, Tolerance, constants_equal};

use crate::known_answers::validate::{KaError, RegistryReport, is_printed_same_as};
use crate::known_answers::{PLAN_TIME_PRINTED_SAME_AS, row_key};
use crate::reasons::HarnessReason;

/// Canonical formula key for Pair 1 (inelastic closure of a backlash gap).
pub const FORMULA_INELASTIC_CLOSURE: &str = "inelastic-closure";

/// Canonical formula key for Pair 2 (critical current of thermal runaway).
pub const FORMULA_THERMAL_CRITICAL_CURRENT: &str = "thermal-critical-current";

/// Fixture identity for `KA-302` (Actuator chapter illustrative card).
pub const FIXTURE_BACKLASH_ACTUATOR: &str = "backlash-closure/actuator-card";

/// Fixture identity for `KA-403` (Contact chapter illustrative card).
pub const FIXTURE_BACKLASH_CONTACT: &str = "backlash-closure/contact-card";

/// Fixture identity for `KA-308` (Actuator chapter thermal card).
pub const FIXTURE_THERMAL_CHAPTER: &str = "thermal-runaway/chapter-card";

/// Fixture identity for `KA-185` (Actuator construction C-38 thermal card).
pub const FIXTURE_THERMAL_CONSTRUCTION: &str = "thermal-runaway/construction-card";

/// Fixture identity for `KA-836` (adopted corrected thermal card, `N38b-40`).
pub const FIXTURE_THERMAL_ADOPTED: &str = "thermal-runaway-card2";

/// Directory holding shared formula derivations (`docs/derivations/formulas/<formula>.md`).
pub const FORMULA_DERIVATION_DIR: &str = "docs/derivations/formulas";

/// Input card for the `inelastic-closure` formula.
#[derive(Debug, Clone, PartialEq)]
pub struct InelasticClosureCard {
    /// Gear ratio `N > 0`.
    pub n: f64,
    /// Rotor inertia `J_r` in `kg·m²`.
    pub j_r: f64,
    /// Output link inertia `J_2` in `kg·m²`.
    pub j_2: f64,
    /// Relative closing angular velocity `Δω` at the output shaft in `rad/s`.
    pub delta_omega: f64,
    /// Optional rotor angular velocity `ω_0` in `rad/s` (used with `beta_deg` for crossing time).
    pub omega_0: Option<f64>,
    /// Optional output-side backlash gap `β` in degrees.
    pub beta_deg: Option<f64>,
}

/// Output quantities of the `inelastic-closure` formula.
#[derive(Debug, Clone, PartialEq)]
pub struct InelasticClosureResult {
    /// Reflected rotor inertia `J_1 = N² · J_r` in `kg·m²`.
    pub j_1: f64,
    /// Output-referred relative closing speed `Δω` in `rad/s`.
    pub delta_omega: f64,
    /// Common post-impact angular velocity `J_1 · Δω / (J_1 + J_2)` in `rad/s`.
    pub common_speed_rad_s: f64,
    /// Energy dissipated in the inelastic impact `½ · (J_1 · J_2 / (J_1 + J_2)) · Δω²` in `J`.
    pub energy_lost_j: f64,
    /// Gap crossing time `β · N / ω_0` in `s`, when both `beta_deg` and `omega_0` are given.
    pub crossing_time_s: Option<f64>,
}

/// Input card for the `thermal-critical-current` formula.
#[derive(Debug, Clone, PartialEq)]
pub struct ThermalCriticalCurrentCard {
    /// Thermal conductance to ambient `G` in `W/K`.
    pub g: f64,
    /// Reference winding resistance `R_0` in `Ω`.
    pub r_0: f64,
    /// Linear resistance temperature coefficient `α` in `K⁻¹`.
    pub alpha: f64,
}

/// One scalar comparison of a formula evaluation against a row's printed truth value.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueCheck {
    pub name: String,
    pub unit: String,
    pub observed: f64,
    pub expected: f64,
    pub rel_error: f64,
    pub tolerance_rel: f64,
    pub passed: bool,
}

/// Result of evaluating one card against one known-answer row's truth and tolerance.
#[derive(Debug, Clone, PartialEq)]
pub struct RowCardCheck {
    pub row_id: String,
    pub row_fixture: String,
    pub card_fixture: String,
    pub formula: String,
    pub checks: Vec<ValueCheck>,
}

impl RowCardCheck {
    /// Returns `true` when at least one check ran and every check passed within tolerance.
    #[must_use]
    pub fn all_passed(&self) -> bool {
        !self.checks.is_empty() && self.checks.iter().all(|c| c.passed)
    }
}

/// One row's summary inside a [`FormulaGroupSummary`].
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaRowSummary {
    pub id: String,
    pub fixture: String,
    pub same_as: String,
    pub derivation: String,
    pub constants: BTreeMap<String, String>,
    pub values: BTreeMap<String, f64>,
}

/// Per-formula summary printed by `formula_rows_listed` and consumed by E2E scripts.
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaGroupSummary {
    pub formula: String,
    pub formula_derivation: String,
    pub fixtures: Vec<FormulaRowSummary>,
}

/// Canonical relative path of a formula's shared derivation document.
#[must_use]
pub fn formula_derivation_path(formula: &str) -> String {
    format!("{FORMULA_DERIVATION_DIR}/{formula}.md")
}

/// Evaluate the `inelastic-closure` formula on `card`.
#[must_use]
pub fn eval_inelastic_closure(card: &InelasticClosureCard) -> InelasticClosureResult {
    let j_1 = card.n * card.n * card.j_r;
    let denom = j_1 + card.j_2;
    let common_speed_rad_s = (j_1 * card.delta_omega) / denom;
    let energy_lost_j = 0.5 * ((j_1 * card.j_2) / denom) * card.delta_omega * card.delta_omega;
    let crossing_time_s = match (card.beta_deg, card.omega_0) {
        (Some(beta_deg), Some(omega_0)) if omega_0 > 0.0 => {
            let beta_rad = beta_deg * (PI / 180.0);
            Some((beta_rad * card.n) / omega_0)
        }
        _ => None,
    };
    InelasticClosureResult {
        j_1,
        delta_omega: card.delta_omega,
        common_speed_rad_s,
        energy_lost_j,
        crossing_time_s,
    }
}

/// Evaluate the `thermal-critical-current` formula `I_crit = √(G / (R_0 · α))` on `card`.
#[must_use]
pub fn eval_thermal_critical_current(card: &ThermalCriticalCurrentCard) -> f64 {
    (card.g / (card.r_0 * card.alpha)).sqrt()
}

/// Return the third card of `thermal-critical-current`: the adopted corrected fixture (`KA-836`,
/// `thermal-runaway-card2`, `N38b-40`), with `G = 1/2.2 W/K`, `R_0 = 0.54 Ω`, `α = 0.00393 K⁻¹`.
#[must_use]
pub fn adopted_thermal_card() -> ThermalCriticalCurrentCard {
    ThermalCriticalCurrentCard {
        g: 1.0 / 2.2,
        r_0: 0.54,
        alpha: 0.00393,
    }
}

/// Compute the thermal heating slope `s = I² · R_0 · α` in `W/K` for a card at constant current `i_a`.
#[must_use]
pub fn adopted_thermal_slope_w_per_k(card: &ThermalCriticalCurrentCard, i_a: f64) -> f64 {
    i_a * i_a * card.r_0 * card.alpha
}

/// Parse a numeric constant string (decimal, scientific notation, or `num/den` fraction) into `f64`.
fn parse_constant_f64(raw: &str, key: &str, row_id: &str) -> Result<f64, String> {
    let trimmed = raw.trim();
    if let Some((num_s, den_s)) = trimmed.split_once('/') {
        let num: f64 = num_s.trim().parse().map_err(|_| {
            format!("row `{row_id}` constant `{key}` has invalid numerator `{trimmed}`")
        })?;
        let den: f64 = den_s.trim().parse().map_err(|_| {
            format!("row `{row_id}` constant `{key}` has invalid denominator `{trimmed}`")
        })?;
        if !num.is_finite() || !den.is_finite() || den == 0.0 {
            return Err(format!(
                "row `{row_id}` constant `{key}` has non-finite or zero-denominator fraction `{trimmed}`"
            ));
        }
        return Ok(num / den);
    }
    let val: f64 = trimmed.parse().map_err(|_| {
        format!("row `{row_id}` constant `{key}` is not a valid number: `{trimmed}`")
    })?;
    if !val.is_finite() {
        return Err(format!(
            "row `{row_id}` constant `{key}` must be finite, got `{trimmed}`"
        ));
    }
    Ok(val)
}

fn require_constant_f64(row: &Row, key: &str) -> Result<f64, String> {
    let rk = row_key(row);
    let raw = row
        .constants
        .get(key)
        .ok_or_else(|| format!("row `{rk}` missing required constant `{key}`"))?;
    parse_constant_f64(raw, key, rk)
}

fn optional_constant_f64(row: &Row, key: &str) -> Result<Option<f64>, String> {
    let rk = row_key(row);
    match row.constants.get(key) {
        Some(raw) => parse_constant_f64(raw, key, rk).map(Some),
        None => Ok(None),
    }
}

/// Extract an [`InelasticClosureCard`] from a registry row's `constants` block.
pub fn inelastic_closure_card_from_row(row: &Row) -> Result<InelasticClosureCard, String> {
    let rk = row_key(row);
    let n = require_constant_f64(row, "N")?;
    let j_r = require_constant_f64(row, "J_r")?;
    let j_2 = require_constant_f64(row, "J_2")?;
    if n <= 0.0 || j_r <= 0.0 || j_2 <= 0.0 {
        return Err(format!(
            "row `{rk}` inelastic-closure constants must be positive (N={n}, J_r={j_r}, J_2={j_2})"
        ));
    }
    let omega_0 = optional_constant_f64(row, "omega_0")?;
    let beta_deg = optional_constant_f64(row, "beta_deg")?;
    let delta_omega = match optional_constant_f64(row, "delta_omega")? {
        Some(dw) => dw,
        None => match omega_0 {
            Some(w0) => w0 / n,
            None => {
                return Err(format!(
                    "row `{rk}` must provide either `delta_omega` or `omega_0` in constants"
                ));
            }
        },
    };
    Ok(InelasticClosureCard {
        n,
        j_r,
        j_2,
        delta_omega,
        omega_0,
        beta_deg,
    })
}

/// Extract a [`ThermalCriticalCurrentCard`] from a registry row's `constants` block.
pub fn thermal_card_from_row(row: &Row) -> Result<ThermalCriticalCurrentCard, String> {
    let rk = row_key(row);
    let g = require_constant_f64(row, "G")?;
    let r_0 = require_constant_f64(row, "R_0")?;
    let alpha = require_constant_f64(row, "alpha")?;
    if g <= 0.0 || r_0 <= 0.0 || alpha <= 0.0 {
        return Err(format!(
            "row `{rk}` thermal-critical-current constants must be positive (G={g}, R_0={r_0}, alpha={alpha})"
        ));
    }
    Ok(ThermalCriticalCurrentCard { g, r_0, alpha })
}

/// Extract the final numeric token immediately before `unit_marker` after `prefix` inside `text`.
fn parse_printed_after(text: &str, prefix: &str, unit_marker: &str) -> Option<f64> {
    let start = text.find(prefix)? + prefix.len();
    let rest = &text[start..];
    let end = rest.find(unit_marker)?;
    let raw = rest[..end]
        .trim()
        .replace(',', "")
        .replace('−', "-")
        .replace(' ', "");
    let token = raw
        .rsplit(['=', '≈', ':'])
        .next()?
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')');
    token.parse::<f64>().ok()
}

fn rel_err(observed: f64, expected: f64) -> f64 {
    if expected == 0.0 {
        observed.abs()
    } else {
        (observed - expected).abs() / expected.abs()
    }
}

fn make_check(
    name: &str,
    unit: &str,
    observed: f64,
    expected: f64,
    tolerance_rel: f64,
) -> ValueCheck {
    let err = rel_err(observed, expected);
    ValueCheck {
        name: name.to_owned(),
        unit: unit.to_owned(),
        observed,
        expected,
        rel_error: err,
        tolerance_rel,
        passed: err <= tolerance_rel,
    }
}

fn row_rel_tolerance(row: &Row, default_rel: f64) -> f64 {
    match &row.tolerance {
        Tolerance::Rel(s) => s.trim().parse::<f64>().unwrap_or(default_rel),
        _ => default_rel,
    }
}

/// Evaluate `card_row`'s constants through `row`'s formula and check against `row`'s printed
/// truth values and relative tolerance (`N38b-48`: 1% for backlash rows `KA-302`/`KA-403`;
/// 0.5% for thermal critical-current rows `KA-308`/`KA-185`).
pub fn check_illustrative_card_against_row(
    row: &Row,
    card_row: &Row,
) -> Result<RowCardCheck, String> {
    let rk = row_key(row);
    let truth = row
        .truth
        .value
        .as_str()
        .ok_or_else(|| format!("row `{rk}` truth must be a text string"))?;

    let mut checks = Vec::new();
    match row.formula.as_str() {
        FORMULA_INELASTIC_CLOSURE => {
            let tol = row_rel_tolerance(row, 0.01);
            let card = inelastic_closure_card_from_row(card_row)?;
            let res = eval_inelastic_closure(&card);
            if rk == "KA-302" {
                let exp_w = parse_printed_after(truth, "(illustrative):", "rad/s")
                    .ok_or_else(|| format!("row `{rk}` missing printed common speed"))?;
                let exp_e = parse_printed_after(truth, "rad/s and", "J")
                    .ok_or_else(|| format!("row `{rk}` missing printed energy lost"))?;
                checks.push(make_check(
                    "common_speed",
                    "rad/s",
                    res.common_speed_rad_s,
                    exp_w,
                    tol,
                ));
                checks.push(make_check(
                    "energy_lost",
                    "J",
                    res.energy_lost_j,
                    exp_e,
                    tol,
                ));
            } else if rk == "KA-403" {
                let exp_t_ms = parse_printed_after(truth, "Crossing time", "ms")
                    .ok_or_else(|| format!("row `{rk}` missing printed crossing time"))?;
                let exp_w = parse_printed_after(truth, "output speed", "rad/s")
                    .ok_or_else(|| format!("row `{rk}` missing printed output speed"))?;
                if let Some(t_s) = res.crossing_time_s {
                    checks.push(make_check(
                        "crossing_time",
                        "ms",
                        t_s * 1000.0,
                        exp_t_ms,
                        tol,
                    ));
                }
                checks.push(make_check(
                    "output_speed",
                    "rad/s",
                    res.common_speed_rad_s,
                    exp_w,
                    tol,
                ));
            } else {
                return Err(format!(
                    "row `{rk}` has formula `{FORMULA_INELASTIC_CLOSURE}` without a known truth parser"
                ));
            }
        }
        FORMULA_THERMAL_CRITICAL_CURRENT => {
            let tol = row_rel_tolerance(row, 0.005);
            let card = thermal_card_from_row(card_row)?;
            let i_crit = eval_thermal_critical_current(&card);
            let exp_i = if rk == "KA-308" {
                parse_printed_after(truth, "I_crit =", "A")
                    .ok_or_else(|| format!("row `{rk}` missing printed I_crit"))?
            } else if rk == "KA-185" {
                parse_printed_after(truth, "Critical current", "A")
                    .ok_or_else(|| format!("row `{rk}` missing printed critical current"))?
            } else {
                return Err(format!(
                    "row `{rk}` has formula `{FORMULA_THERMAL_CRITICAL_CURRENT}` without a known truth parser"
                ));
            };
            checks.push(make_check("i_crit", "A", i_crit, exp_i, tol));
        }
        other => {
            return Err(format!("row `{rk}` has unsupported formula `{other}`"));
        }
    }

    Ok(RowCardCheck {
        row_id: rk.to_owned(),
        row_fixture: row.fixture.clone(),
        card_fixture: card_row.fixture.clone(),
        formula: row.formula.clone(),
        checks,
    })
}

/// Loader check (`N38b-48`, `ADR-GAUNT-06`):
///
/// 1. Two rows sharing the same `formula` under different `fixture` names MUST have distinct
///    constants blocks (identical constants under two fixture names should be one fixture).
/// 2. More generally, any two rows with non-empty `constants` under different `fixture` names
///    must not carry identical constants.
/// 3. Two rows carrying the same `formula` and the same `fixture` name must not disagree on
///    their non-empty constants.
///
/// Returns `Ok(())` when every pair satisfies all three rules.
pub fn formula_rows_have_distinct_cards(rows: &[Row], file: &str) -> Result<(), KaError> {
    let with_constants: Vec<&Row> = rows.iter().filter(|r| !r.constants.is_empty()).collect();

    for (i, a) in with_constants.iter().enumerate() {
        for b in &with_constants[(i + 1)..] {
            let a_key = row_key(a);
            let b_key = row_key(b);
            let same_formula = !a.formula.is_empty() && a.formula == b.formula;
            let equal_consts = constants_equal(&a.constants, &b.constants);

            if a.fixture != b.fixture && equal_consts {
                let formula_note = if same_formula {
                    format!(" sharing formula `{}`", a.formula)
                } else {
                    String::new()
                };
                return Err(KaError::new(
                    file,
                    Some(b_key.to_owned()),
                    Some(HarnessReason::SameAsInvalid),
                    format!(
                        "rows `{a_key}` (fixture `{}`) and `{b_key}` (fixture `{}`){formula_note} have identical constants under different fixture names; merge into one fixture",
                        a.fixture, b.fixture
                    ),
                ));
            }

            if same_formula && a.fixture == b.fixture && !equal_consts {
                return Err(KaError::new(
                    file,
                    Some(b_key.to_owned()),
                    Some(HarnessReason::SameAsInvalid),
                    format!(
                        "rows `{a_key}` and `{b_key}` share formula `{}` and fixture `{}` but disagree on constants",
                        a.formula, a.fixture
                    ),
                ));
            }
        }
    }

    Ok(())
}

/// Verify that every row carrying a non-empty `formula` field has an existing shared formula
/// derivation file at `docs/derivations/formulas/<formula>.md`, and that the row's own
/// derivation file exists and cites that shared formula derivation.
pub fn validate_formula_derivations(root: &Path, rows: &[Row], file: &str) -> Result<(), KaError> {
    for row in rows {
        let formula = row.formula.trim();
        if formula.is_empty() {
            continue;
        }
        let rk = row_key(row);
        let shared_rel = formula_derivation_path(formula);
        let shared_full = root.join(&shared_rel);
        if !shared_full.is_file() {
            return Err(KaError::new(
                file,
                Some(rk.to_owned()),
                None,
                format!(
                    "row `{rk}` formula `{formula}` requires shared derivation `{shared_rel}`, which does not exist"
                ),
            ));
        }

        let card_rel = row.derivation.trim();
        let card_full = root.join(card_rel);
        let card_text = fs::read_to_string(&card_full).map_err(|e| {
            KaError::new(
                file,
                Some(rk.to_owned()),
                None,
                format!("failed reading card derivation `{card_rel}` for `{rk}`: {e}"),
            )
        })?;
        let tail_ref = format!("formulas/{formula}.md");
        if !card_text.contains(&shared_rel) && !card_text.contains(&tail_ref) {
            return Err(KaError::new(
                file,
                Some(rk.to_owned()),
                None,
                format!(
                    "card derivation `{card_rel}` for `{rk}` must cite shared formula derivation `{shared_rel}`"
                ),
            ));
        }
    }
    Ok(())
}

/// Verify that no row carrying a `formula` carries a `same_as` mark and that the suite's count
/// of printed/illustrative same-fixture marks remains `14` (`N38b-48`, `PLAN_TIME_PRINTED_SAME_AS`).
///
/// If a `same_as` link is added onto a formula-linked illustrative card row (even if fixtures
/// were merged to bypass `validate_same_as`), the effective mark count rises above `14` (e.g.,
/// `15`) and this check rejects it explicitly.
pub fn check_illustrative_same_as_and_count(
    rows: &[Row],
    report: &RegistryReport,
    file: &str,
) -> Result<usize, KaError> {
    let mut extra_formula_marks = Vec::new();
    for row in rows {
        if !row.formula.trim().is_empty() && !row.same_as.trim().is_empty() {
            let rk = row_key(row);
            let target = row.same_as.trim();
            if !is_printed_same_as(rk, target) {
                extra_formula_marks.push((rk.to_owned(), target.to_owned(), row.formula.clone()));
            }
        }
    }

    let effective_marks = report.same_as.printed_count + extra_formula_marks.len();
    if let Some((rk, target, formula)) = extra_formula_marks.first() {
        return Err(KaError::new(
            file,
            Some(rk.clone()),
            Some(HarnessReason::SameAsInvalid),
            format!(
                "illustrative-card row `{rk}` (formula `{formula}`) must not carry `same_as = \"{target}\"`; suite same-fixture marks count would be {effective_marks} (expected {PLAN_TIME_PRINTED_SAME_AS})"
            ),
        ));
    }

    if report.same_as.printed_count != PLAN_TIME_PRINTED_SAME_AS {
        return Err(KaError::new(
            file,
            None,
            Some(HarnessReason::SameAsInvalid),
            format!(
                "suite printed same-fixture marks count is {} (expected {PLAN_TIME_PRINTED_SAME_AS})",
                report.same_as.printed_count
            ),
        ));
    }

    Ok(effective_marks)
}

/// Group all rows carrying a non-empty `formula` field into deterministic per-formula summaries
/// with evaluated card values and derivation paths (`N38b-48` `formula_rows_listed`).
pub fn formula_listings(rows: &[Row]) -> Result<Vec<FormulaGroupSummary>, String> {
    let mut grouped: BTreeMap<String, Vec<FormulaRowSummary>> = BTreeMap::new();
    for row in rows {
        let formula = row.formula.trim();
        if formula.is_empty() {
            continue;
        }
        let mut values = BTreeMap::new();
        match formula {
            FORMULA_INELASTIC_CLOSURE => {
                let card = inelastic_closure_card_from_row(row)?;
                let res = eval_inelastic_closure(&card);
                values.insert("j_1_kg_m2".to_owned(), res.j_1);
                values.insert("common_speed_rad_s".to_owned(), res.common_speed_rad_s);
                values.insert("energy_lost_j".to_owned(), res.energy_lost_j);
                if let Some(t_s) = res.crossing_time_s {
                    values.insert("crossing_time_ms".to_owned(), t_s * 1000.0);
                }
            }
            FORMULA_THERMAL_CRITICAL_CURRENT => {
                let card = thermal_card_from_row(row)?;
                let i_crit = eval_thermal_critical_current(&card);
                values.insert("i_crit_a".to_owned(), i_crit);
            }
            _ => {}
        }
        grouped
            .entry(formula.to_owned())
            .or_default()
            .push(FormulaRowSummary {
                id: row_key(row).to_owned(),
                fixture: row.fixture.clone(),
                same_as: row.same_as.clone(),
                derivation: row.derivation.clone(),
                constants: row.constants.clone(),
                values,
            });
    }

    Ok(grouped
        .into_iter()
        .map(|(formula, fixtures)| FormulaGroupSummary {
            formula_derivation: formula_derivation_path(&formula),
            formula,
            fixtures,
        })
        .collect())
}

/// Format a [`FormulaGroupSummary`] as one canonical D0 JSON line.
pub fn formula_listing_json(group: &FormulaGroupSummary) -> Result<String, String> {
    let bytes =
        to_canonical(&GroupJson(group)).map_err(|e| format!("canonical JSON error: {e}"))?;
    Ok(bytes.as_str().to_owned())
}

struct GroupJson<'a>(&'a FormulaGroupSummary);

impl Canonical for GroupJson<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        let g = self.0;
        w.object(|o| {
            o.array("fixtures", |arr| {
                for row in &g.fixtures {
                    arr.push_object(|ro| {
                        ro.object("constants", |co| {
                            for (k, v) in &row.constants {
                                co.str(k, v)?;
                            }
                            Ok(())
                        })?;
                        ro.str("derivation", &row.derivation)?;
                        ro.str("fixture", &row.fixture)?;
                        ro.str("id", &row.id)?;
                        ro.str("same_as", &row.same_as)?;
                        ro.object("values", |vo| {
                            for (k, v) in &row.values {
                                vo.f64_shortest(k, *v)?;
                            }
                            Ok(())
                        })?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.str("formula", &g.formula)?;
            o.str("formula_derivation", &g.formula_derivation)?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas_match_analytic_values() {
        let act = eval_inelastic_closure(&InelasticClosureCard {
            n: 9.0,
            j_r: 1e-4,
            j_2: 0.02,
            delta_omega: 2.0,
            omega_0: None,
            beta_deg: None,
        });
        assert!((act.j_1 - 0.0081).abs() < 1e-12);
        assert!((act.common_speed_rad_s - 162.0 / 281.0).abs() < 1e-12);
        assert!((act.energy_lost_j - 81.0 / 7025.0).abs() < 1e-12);

        let contact = eval_inelastic_closure(&InelasticClosureCard {
            n: 10.0,
            j_r: 1e-4,
            j_2: 0.05,
            delta_omega: 0.5,
            omega_0: Some(5.0),
            beta_deg: Some(0.5),
        });
        assert!((contact.j_1 - 0.01).abs() < 1e-12);
        assert!((contact.common_speed_rad_s - 1.0 / 12.0).abs() < 1e-12);
        assert!((contact.crossing_time_s.expect("crossing time") - PI / 180.0).abs() < 1e-12);

        let i_ch = eval_thermal_critical_current(&ThermalCriticalCurrentCard {
            g: 0.80,
            r_0: 0.20,
            alpha: 0.00393,
        });
        let i_con = eval_thermal_critical_current(&ThermalCriticalCurrentCard {
            g: 0.5,
            r_0: 0.1,
            alpha: 0.0039,
        });
        let adopted = adopted_thermal_card();
        let i_ad = eval_thermal_critical_current(&adopted);
        assert!((i_ch - 31.9031613611).abs() < 1e-6);
        assert!((i_con - 35.8057437020).abs() < 1e-6);
        assert!((i_ad - 14.6350936048).abs() < 1e-6);
        assert!(adopted_thermal_slope_w_per_k(&adopted, 25.4) > adopted.g);
    }
}

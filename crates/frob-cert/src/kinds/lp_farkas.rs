//! Independent exact separation of a fixed bounded linear system (BD-132).
//!
//! The fixed profile proves that A*f = w has no solution in the declared
//! independent normal-force box. It binds that complete system, port ordering,
//! authority and a closed singleton domain to the query before doing arithmetic.
//! An explicitly tagged affine-RHS interval profile is implemented separately;
//! passive authority and additional equations are refused by both profiles.
//! For z = transpose(A)*y, the box support is the sum of z_i*capacity_i when
//! z_i >= 0 and z_i*floor_i otherwise. A certificate accepts only when y*w is
//! strictly larger than that support. No producer-supplied result is trusted.

use std::collections::BTreeSet;

use crate::bigint::{ArithError, BigInt};
use crate::json::{JsonValue, parse_canonical, serialize_canonical};
use crate::kinds::registry::{CheckOutcome, CheckVerdict, Checker};
use crate::kinds::rules::RuleId;
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;
use crate::schema::{Bundle, Polarity, RuleRejection};

pub const PAYLOAD_SCHEMA: &str = "frob.cert.payload.lp-farkas/1";
pub const AUTHORITY: &str = "independent-normal-force";
pub const DOMAIN_CHART: &str = "fixed box linear system";
pub const FRAME: &str = "scaled linear equations in force units";
pub const QUANTIFIERS: &[&str] = &[
    "exists_causal_policy_per_design",
    "forall_admitted_worlds",
    "forall_admitted_executions",
];
pub const PRIMITIVE_EQUATIONS: &[&str] =
    &["A*f = w", "force_floors_newton <= f <= capacities_newton"];
pub const MAX_DIMENSION: usize = 64;
/// Conservative limb-work budget, charged before parsing or exact operations.
pub const MAX_EXACT_WORK: usize = 8_000_000;

const STATEMENT_KEYS: &[&str] = &[
    "schema",
    "ports_ordered",
    "matrix",
    "rhs_newton",
    "capacities_newton",
    "force_floors_newton",
];

/// Values independently derived by the box-separation checker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Separation {
    pub z: Vec<Rational>,
    pub beta: Rational,
    pub y_tw: Rational,
    pub gap: Rational,
}

pub(crate) struct LpFarkasChecker;
pub(crate) static CHECKER: LpFarkasChecker = LpFarkasChecker;

impl Checker for LpFarkasChecker {
    fn kind(&self) -> &'static str {
        "lp-farkas"
    }

    fn version(&self) -> u32 {
        1
    }

    fn check(&self, payload: &JsonValue) -> CheckVerdict {
        if payload.get("profile").is_some() {
            return rejected(RuleRejection::new(
                RuleId::KindOutOfScope,
                "proof.payload.profile",
                "a tagged interval profile requires the complete bound domain",
            ))
            .verdict;
        }
        match recompute_separation(payload, &COMPILED_LIMITS) {
            Ok(_) => CheckVerdict::Accept,
            Err(error) => rejected(error).verdict,
        }
    }

    fn check_bundle(&self, bundle: &Bundle, limits: &Limits) -> CheckOutcome {
        if let Some(profile) = bundle.proof.payload.get("profile") {
            if profile.as_str() != Some(super::lp_farkas_interval::PROFILE) {
                return rejected(RuleRejection::new(
                    RuleId::KindOutOfScope,
                    "proof.payload.profile",
                    "unknown lp-farkas profile",
                ));
            }
            return super::lp_farkas_interval::check_bundle(bundle, limits);
        }
        let result = bind_statement(bundle, limits)
            .and_then(|()| recompute_separation(&bundle.proof.payload, limits));
        match result {
            Ok(value) => CheckOutcome {
                verdict: CheckVerdict::Accept,
                path: "proof.payload".to_string(),
                recomputed_values: Some(JsonValue::Obj(vec![
                    (
                        "z".to_string(),
                        JsonValue::Arr(value.z.iter().map(rational_json).collect()),
                    ),
                    ("beta".to_string(), rational_json(&value.beta)),
                    ("y_tw".to_string(), rational_json(&value.y_tw)),
                    ("gap".to_string(), rational_json(&value.gap)),
                ])),
            },
            Err(error) => rejected(error),
        }
    }
}

pub(super) fn rational_json(value: &Rational) -> JsonValue {
    JsonValue::Str(value.to_slash_string())
}

pub(super) fn rejected(error: RuleRejection) -> CheckOutcome {
    CheckOutcome {
        verdict: CheckVerdict::Reject {
            rule: error.rule,
            refusal: error.refusal,
            repairs: &[],
            message: error.message,
        },
        path: error.path,
        recomputed_values: None,
    }
}

pub(super) fn closed_object(
    value: &JsonValue,
    keys: &[&str],
    path: &str,
) -> Result<(), RuleRejection> {
    let entries = value
        .as_obj()
        .ok_or_else(|| RuleRejection::new(RuleId::SchemaFieldType, path, "expected an object"))?;
    for (index, (key, _)) in entries.iter().enumerate() {
        if !keys.contains(&key.as_str()) {
            return Err(RuleRejection::new(
                RuleId::SchemaUnknownField,
                format!("{path}.{key}"),
                "field is not part of this lp-farkas profile",
            ));
        }
        if entries[..index].iter().any(|(previous, _)| previous == key) {
            return Err(RuleRejection::new(
                RuleId::JsonDuplicateKey,
                path,
                "duplicate field",
            ));
        }
    }
    Ok(())
}

pub(super) fn required<'a>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a JsonValue, RuleRejection> {
    value.get(key).ok_or_else(|| {
        RuleRejection::new(RuleId::SchemaMissingField, path, "missing required field")
    })
}

pub(super) fn array<'a>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a [JsonValue], RuleRejection> {
    required(value, key, path)?
        .as_arr()
        .ok_or_else(|| RuleRejection::new(RuleId::SchemaFieldType, path, "expected an array"))
}

fn strings_match(value: &JsonValue, expected: &[&str]) -> bool {
    value.as_arr().is_some_and(|values| {
        values.len() == expected.len()
            && values
                .iter()
                .zip(expected)
                .all(|(actual, expected)| actual.as_str() == Some(*expected))
    })
}

fn bind_statement(bundle: &Bundle, limits: &Limits) -> Result<(), RuleRejection> {
    bind_profile(
        bundle,
        limits,
        STATEMENT_KEYS,
        PRIMITIVE_EQUATIONS,
        bind_fixed_domain,
    )
    .map(|_| ())
}

/// Shared complete-statement binding. The profile-specific domain callback runs
/// in the same position as the original fixed-domain check, before authority and
/// definitions validation and before any proof-witness arithmetic.
pub(super) fn bind_profile(
    bundle: &Bundle,
    limits: &Limits,
    statement_keys: &[&str],
    primitive_equations: &[&str],
    validate_domain: impl FnOnce(&Bundle, &JsonValue) -> Result<(), RuleRejection>,
) -> Result<JsonValue, RuleRejection> {
    if bundle.claim.kind != "family-exclusion"
        || bundle.claim.horizon != "static"
        || !bundle
            .claim
            .quantifiers
            .iter()
            .map(String::as_str)
            .eq(QUANTIFIERS.iter().copied())
        || bundle.claim.cost_bounds.is_some()
        || bundle.claim.unresolved_mass.is_some()
        || !bundle.lineage.alpha_spend.is_empty()
    {
        return Err(RuleRejection::new(
            RuleId::KindOutOfScope,
            "claim",
            "lp-farkas v1 requires static family-exclusion with the mission quantifiers and no cost, unresolved mass or alpha spending",
        ));
    }
    if !bundle.proof.side_conditions.is_empty()
        || !bundle.proof.required_side_conditions.is_empty()
        || !bundle
            .proof
            .primitive_equations
            .iter()
            .map(String::as_str)
            .eq(primitive_equations.iter().copied())
    {
        return Err(RuleRejection::new(
            RuleId::SideConditionRejected,
            "proof.primitive_equations",
            "only the profile's linear equalities and independent force box are checked; auxiliary conditions are not admitted",
        ));
    }
    let query = parse_canonical(bundle.query.bytes.as_bytes(), limits).map_err(|error| {
        RuleRejection::new(
            RuleId::QueryMismatch,
            "query.bytes",
            format!("query must be canonical: {error}"),
        )
    })?;
    closed_object(
        &query,
        &[
            "assumptions",
            "domain",
            "model",
            "policy_class",
            "quantifiers",
            "schema",
            "statement",
        ],
        "query.bytes",
    )?;
    if query.get("schema").and_then(JsonValue::as_str) != Some("frob.mission.query/1")
        || query.get("model").and_then(JsonValue::as_str) != Some(bundle.plant.model.as_str())
        || !query
            .get("quantifiers")
            .is_some_and(|value| strings_match(value, QUANTIFIERS))
    {
        return Err(RuleRejection::new(
            RuleId::QueryMismatch,
            "query.bytes",
            "expected the declared plant model and static mission quantifiers",
        ));
    }
    let statement = required(&query, "statement", "query.bytes.statement")?;
    bind_raw_statement_fields(statement, &bundle.proof.payload, statement_keys)?;
    let domain = required(&query, "domain", "query.bytes.domain")?;
    validate_domain(bundle, domain)?;
    let policy = required(&query, "policy_class", "query.bytes.policy_class")?;
    closed_object(
        policy,
        &["authority", "kind", "randomization"],
        "query.bytes.policy_class",
    )?;
    let authority_ok = bundle
        .proof
        .payload
        .get("authority")
        .and_then(JsonValue::as_str)
        == Some(AUTHORITY)
        && policy.get("authority").and_then(JsonValue::as_str) == Some(AUTHORITY)
        && policy.get("kind").and_then(JsonValue::as_str) == Some("independent-box")
        && policy.get("randomization").and_then(JsonValue::as_str) == Some("none");
    let assumptions_ok = bundle.assumptions.len() == 1 && {
        let assumption = &bundle.assumptions[0];
        assumption.id == "authority"
            && assumption.value.as_ref().and_then(JsonValue::as_str) == Some(AUTHORITY)
            && assumption.survives == Polarity::Grow
            && assumption.blake3.is_none()
            && assumption.class.is_none()
    };
    let query_assumptions = array(&query, "assumptions", "query.bytes.assumptions")?;
    let query_authority_ok = if query_assumptions.len() == 1 {
        let assumption = &query_assumptions[0];
        closed_object(
            assumption,
            &["id", "value", "survives"],
            "query.bytes.assumptions[0]",
        )?;
        assumption.get("id").and_then(JsonValue::as_str) == Some("authority")
            && assumption.get("value").and_then(JsonValue::as_str) == Some(AUTHORITY)
            && assumption.get("survives").and_then(JsonValue::as_str) == Some("grow")
    } else {
        false
    };
    if !authority_ok || !assumptions_ok || !query_authority_ok {
        return Err(RuleRejection::new(
            RuleId::LpFarkasAuthority,
            "proof.payload.authority",
            "the query, policy and sole authority assumption must declare independent-normal-force with survives=grow",
        ));
    }
    let ports = array(
        &bundle.proof.payload,
        "ports_ordered",
        "proof.payload.ports_ordered",
    )?;
    if bundle.definitions.units != "SI"
        || bundle.definitions.frame != FRAME
        || !bundle.definitions.clocks.is_empty()
        || ports.len() != bundle.definitions.ports_ordered.len()
        || !ports
            .iter()
            .zip(&bundle.definitions.ports_ordered)
            .all(|(actual, expected)| actual.as_str() == Some(expected.as_str()))
    {
        return Err(RuleRejection::new(
            RuleId::LpFarkasBoundsQuery,
            "definitions",
            "fixed SI force equations require their declared frame, no clocks and the identical ordered ports",
        ));
    }
    Ok(query)
}

/// Check the full raw mathematical statement without interpreting its numbers.
pub(super) fn bind_raw_statement_fields(
    statement: &JsonValue,
    payload: &JsonValue,
    statement_keys: &[&str],
) -> Result<(), RuleRejection> {
    closed_object(statement, statement_keys, "query.bytes.statement")?;
    if statement.get("schema").and_then(JsonValue::as_str) != Some(PAYLOAD_SCHEMA) {
        return Err(RuleRejection::new(
            RuleId::LpFarkasBoundsQuery,
            "query.bytes.statement.schema",
            "query statement must name the lp-farkas schema",
        ));
    }
    // A raised capacity cannot hide behind an invalid multiplier or the later
    // non-strict separation failure. The interval ingress also invokes this
    // before constructing its exact rational endpoints.
    for key in statement_keys {
        let agrees = match (statement.get(key), payload.get(key)) {
            (Some(expected), Some(actual)) => {
                serialize_canonical(expected) == serialize_canonical(actual)
            }
            _ => false,
        };
        if !agrees {
            return Err(RuleRejection::new(
                RuleId::LpFarkasBoundsQuery,
                format!("proof.payload.{key}"),
                "linear system, force bounds and port ordering must exactly match the embedded query",
            ));
        }
    }
    Ok(())
}

fn bind_fixed_domain(bundle: &Bundle, domain: &JsonValue) -> Result<(), RuleRejection> {
    closed_object(domain, &["chart", "cell"], "query.bytes.domain")?;
    let cell = required(domain, "cell", "query.bytes.domain.cell")?;
    closed_object(cell, &["lo", "hi", "closed"], "query.bytes.domain.cell")?;
    let closed = cell.get("closed").and_then(JsonValue::as_arr);
    if domain.get("chart").and_then(JsonValue::as_str) != Some(DOMAIN_CHART)
        || !cell
            .get("lo")
            .is_some_and(|value| strings_match(value, &["0", "1"]))
        || !cell
            .get("hi")
            .is_some_and(|value| strings_match(value, &["0", "1"]))
        || !closed.is_some_and(|ends| ends == [JsonValue::Bool(true), JsonValue::Bool(true)])
        || bundle.domain.chart != DOMAIN_CHART
        || bundle.domain.cell.lo != [Rational::zero()]
        || bundle.domain.cell.hi != [Rational::zero()]
        || bundle.domain.cell.closed.as_deref() != Some(&[(true, true)])
    {
        return Err(RuleRejection::new(
            RuleId::KindOutOfScope,
            "domain",
            "lp-farkas v1 covers only the fixed closed singleton; parameterized or open cells require another profile",
        ));
    }
    Ok(())
}

fn arithmetic_error(error: ArithError, path: &str) -> RuleRejection {
    RuleRejection::new(
        RuleId::parse(error.rule()).unwrap_or(RuleId::NumRationalForm),
        path,
        error.to_string(),
    )
}

/// Charge conservative cubic limb work for GCD and schoolbook arithmetic before
/// executing it. A small entry count alone does not bound exact-arithmetic cost.
pub(super) struct ExactWork {
    remaining: usize,
    bits: usize,
}

impl ExactWork {
    pub(super) fn new(limits: &Limits) -> Self {
        Self {
            remaining: MAX_EXACT_WORK,
            bits: limits.max_bigint_bits.min(COMPILED_LIMITS.max_bigint_bits),
        }
    }

    fn charge(&mut self, words: usize, path: &str) -> Result<(), RuleRejection> {
        let words = words.max(1);
        let cost = words
            .saturating_mul(words)
            .saturating_mul(words)
            .saturating_mul(16);
        self.remaining = self.remaining.checked_sub(cost).ok_or_else(|| {
            RuleRejection::new(
                RuleId::LimitsExceeded,
                path,
                "lp-farkas exact arithmetic work budget exceeded",
            )
        })?;
        Ok(())
    }

    fn operands(&mut self, a: &Rational, b: &Rational, path: &str) -> Result<(), RuleRejection> {
        let a_bits = a.num().bit_len().max(a.den().bit_len());
        let b_bits = b.num().bit_len().max(b.den().bit_len());
        self.charge(a_bits.saturating_add(b_bits).div_ceil(32), path)
    }

    fn checked(
        &self,
        value: Result<Rational, ArithError>,
        path: &str,
    ) -> Result<Rational, RuleRejection> {
        let value = value.map_err(|error| arithmetic_error(error, path))?;
        value
            .num()
            .check_limit(self.bits)
            .map_err(|error| arithmetic_error(error, path))?;
        value
            .den()
            .check_limit(self.bits)
            .map_err(|error| arithmetic_error(error, path))?;
        Ok(value)
    }

    pub(super) fn parse(
        &mut self,
        value: &JsonValue,
        path: &str,
    ) -> Result<Rational, RuleRejection> {
        let text = value.as_str().ok_or_else(|| {
            RuleRejection::new(
                RuleId::NumRationalForm,
                path,
                "expected a strict rational slash string",
            )
        })?;
        self.charge(text.len().saturating_mul(4).div_ceil(32), path)?;
        let (numerator, denominator, fractional) = match text.split_once('/') {
            Some((n, d)) => (n, d, true),
            None => (text, "1", false),
        };
        let parse_integer = |text| {
            BigInt::parse_strict_with_limit(text, self.bits).map_err(|error| match error {
                ArithError::LimitsExceeded { .. } => arithmetic_error(error, path),
                _ => RuleRejection::new(RuleId::NumRationalForm, path, error.to_string()),
            })
        };
        let numerator = parse_integer(numerator)?;
        let denominator = parse_integer(denominator)?;
        if !denominator.is_positive()
            || (fractional && denominator.is_one())
            || !numerator
                .gcd(&denominator)
                .map_err(|error| arithmetic_error(error, path))?
                .is_one()
        {
            return Err(RuleRejection::new(
                RuleId::NumRationalForm,
                path,
                "rational must be reduced with a positive denominator, and whole numbers must omit /1",
            ));
        }
        self.checked(Rational::new(numerator, denominator), path)
    }

    // Check caller-selected bit limits on intermediate integers as well as on
    // reduced rational results; a reduction must not conceal an oversized step.
    pub(super) fn add(
        &mut self,
        a: &Rational,
        b: &Rational,
        path: &str,
    ) -> Result<Rational, RuleRejection> {
        self.operands(a, b, path)?;
        let compute = || -> Result<Rational, ArithError> {
            let gcd = a.den().gcd(b.den())?;
            let (a_den, _) = a.den().div_rem_trunc(&gcd)?;
            let (b_den, _) = b.den().div_rem_trunc(&gcd)?;
            let left = a.num().mul_with_limit(&b_den, self.bits)?;
            let right = b.num().mul_with_limit(&a_den, self.bits)?;
            let numerator = left.add_with_limit(&right, self.bits)?;
            let denominator = a_den.mul_with_limit(b.den(), self.bits)?;
            Rational::new(numerator, denominator)
        };
        self.checked(compute(), path)
    }

    pub(super) fn mul(
        &mut self,
        a: &Rational,
        b: &Rational,
        path: &str,
    ) -> Result<Rational, RuleRejection> {
        self.operands(a, b, path)?;
        let compute = || -> Result<Rational, ArithError> {
            let left_gcd = a.num().gcd(b.den())?;
            let right_gcd = b.num().gcd(a.den())?;
            let (a_num, _) = a.num().div_rem_trunc(&left_gcd)?;
            let (b_den, _) = b.den().div_rem_trunc(&left_gcd)?;
            let (b_num, _) = b.num().div_rem_trunc(&right_gcd)?;
            let (a_den, _) = a.den().div_rem_trunc(&right_gcd)?;
            Rational::new(
                a_num.mul_with_limit(&b_num, self.bits)?,
                a_den.mul_with_limit(&b_den, self.bits)?,
            )
        };
        self.checked(compute(), path)
    }

    pub(super) fn sub(
        &mut self,
        a: &Rational,
        b: &Rational,
        path: &str,
    ) -> Result<Rational, RuleRejection> {
        self.add(a, &b.negate(), path)
    }

    pub(super) fn vector(
        &mut self,
        values: &[JsonValue],
        path: &str,
    ) -> Result<Vec<Rational>, RuleRejection> {
        values
            .iter()
            .enumerate()
            .map(|(index, value)| self.parse(value, &format!("{path}[{index}]")))
            .collect()
    }
}

/// Recompute a strict separation for a fixed rational linear system and box.
/// This payload-only entry point does not validate a query or bundle envelope.
pub fn recompute_separation(
    payload: &JsonValue,
    limits: &Limits,
) -> Result<Separation, RuleRejection> {
    closed_object(
        payload,
        &[
            "schema",
            "ports_ordered",
            "matrix",
            "rhs_newton",
            "capacities_newton",
            "force_floors_newton",
            "authority",
            "multipliers",
        ],
        "proof.payload",
    )?;
    if required(payload, "schema", "proof.payload.schema")?.as_str() != Some(PAYLOAD_SCHEMA) {
        return Err(RuleRejection::new(
            RuleId::SchemaUnknown,
            "proof.payload.schema",
            "unknown lp-farkas payload schema",
        ));
    }
    if required(payload, "authority", "proof.payload.authority")?.as_str() != Some(AUTHORITY) {
        return Err(RuleRejection::new(
            RuleId::LpFarkasAuthority,
            "proof.payload.authority",
            "only independent-normal-force is admitted",
        ));
    }
    let ports = array(payload, "ports_ordered", "proof.payload.ports_ordered")?;
    let rows = array(payload, "matrix", "proof.payload.matrix")?;
    let n = ports.len();
    let m = rows.len();
    if n > MAX_DIMENSION || m > MAX_DIMENSION {
        return Err(RuleRejection::new(
            RuleId::LimitsExceeded,
            "proof.payload.matrix",
            "at most 64 rows and 64 ports are admitted",
        ));
    }
    if n == 0 || m == 0 {
        return Err(RuleRejection::new(
            RuleId::SchemaFieldType,
            "proof.payload.matrix",
            "the fixed system must have at least one row and one port",
        ));
    }
    let count = m * n + 2 * m + 2 * n;
    if count
        > limits
            .max_numeric_entries
            .min(COMPILED_LIMITS.max_numeric_entries)
    {
        return Err(RuleRejection::new(
            RuleId::LimitsExceeded,
            "proof.payload",
            "too many rational entries",
        ));
    }
    let mut seen_ports = BTreeSet::new();
    for (index, port) in ports.iter().enumerate() {
        let name = port
            .as_str()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| {
                RuleRejection::new(
                    RuleId::SchemaFieldType,
                    format!("proof.payload.ports_ordered[{index}]"),
                    "port must be a nonempty string",
                )
            })?;
        if !seen_ports.insert(name) {
            return Err(RuleRejection::new(
                RuleId::SchemaFieldType,
                "proof.payload.ports_ordered",
                "ports must be unique",
            ));
        }
    }
    let mut work = ExactWork::new(limits);
    let mut vectors = Vec::with_capacity(4);
    for (key, expected) in [
        ("rhs_newton", m),
        ("capacities_newton", n),
        ("force_floors_newton", n),
        ("multipliers", m),
    ] {
        let path = format!("proof.payload.{key}");
        let values = array(payload, key, &path)?;
        if values.len() != expected {
            return Err(RuleRejection::new(
                RuleId::SchemaFieldType,
                path,
                "vector length does not match system dimensions",
            ));
        }
        vectors.push(work.vector(values, &path)?);
    }
    let rhs = &vectors[0];
    let capacities = &vectors[1];
    let floors = &vectors[2];
    let multipliers = &vectors[3];
    let mut matrix = Vec::with_capacity(m);
    for (index, row) in rows.iter().enumerate() {
        let path = format!("proof.payload.matrix[{index}]");
        let values = row.as_arr().ok_or_else(|| {
            RuleRejection::new(
                RuleId::SchemaFieldType,
                &path,
                "matrix row must be an array",
            )
        })?;
        if values.len() != n {
            return Err(RuleRejection::new(
                RuleId::SchemaFieldType,
                path,
                "matrix column count must match the port count",
            ));
        }
        matrix.push(work.vector(values, &path)?);
    }
    for i in 0..n {
        let path = format!("proof.payload.force_floors_newton[{i}]");
        if floors[i].is_negative()
            || capacities[i].is_negative()
            || work.sub(&floors[i], &capacities[i], &path)?.is_positive()
        {
            return Err(RuleRejection::new(
                RuleId::LpFarkasBoundsQuery,
                path,
                "force box requires 0 <= floor <= capacity at every port",
            ));
        }
    }
    let mut z = vec![Rational::zero(); n];
    for (row, multiplier) in matrix.iter().zip(multipliers) {
        for (column, coefficient) in row.iter().enumerate() {
            let path = format!("proof.payload.matrix[*][{column}]");
            let term = work.mul(coefficient, multiplier, &path)?;
            z[column] = work.add(&z[column], &term, &path)?;
        }
    }
    let mut beta = Rational::zero();
    for i in 0..n {
        let endpoint = if z[i].is_negative() {
            &floors[i]
        } else {
            &capacities[i]
        };
        let term = work.mul(&z[i], endpoint, "proof.payload.capacities_newton")?;
        beta = work.add(&beta, &term, "proof.payload.capacities_newton")?;
    }
    let mut y_tw = Rational::zero();
    for (multiplier, target) in multipliers.iter().zip(rhs) {
        let term = work.mul(multiplier, target, "proof.payload.rhs_newton")?;
        y_tw = work.add(&y_tw, &term, "proof.payload.rhs_newton")?;
    }
    let gap = work.sub(&y_tw, &beta, "proof.payload.multipliers")?;
    if !gap.is_positive() {
        return Err(RuleRejection::new(
            RuleId::LpFarkasSeparation,
            "proof.payload.multipliers",
            format!(
                "strict separation requires y_tw > beta; recomputed y_tw={y_tw}, beta={beta}, gap={gap}"
            ),
        ));
    }
    Ok(Separation { z, beta, y_tw, gap })
}

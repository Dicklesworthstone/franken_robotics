//! Independent enclosure of one dimensionless scalar constraint over a rational box.
//!
//! This profile establishes only the explicit inequality expression <= 0.
//! All coordinates, including unsplit coordinates, retain their declared ranges.
//! The actual canonical JSON DAG is carried in the proof and bound to the query;
//! its digest is not the producer core's domain-separated binary ExprDag identity.

use std::collections::BTreeMap;

use crate::bigint::{ArithError, BigInt};
use crate::blake3;
use crate::interval::{INTERVAL_IMPL_ID, Interval};
use crate::json::{JsonValue, parse_canonical, serialize_canonical};
use crate::kinds::registry::{CheckOutcome, CheckVerdict, Checker};
use crate::kinds::rules::RuleId;
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;
use crate::schema::{Bundle, Domain, DomainCell, RuleRejection};

pub const PAYLOAD_SCHEMA: &str = "frob.cert.payload.interval-box/1";
pub const PROFILE: &str = "single-constraint-box";
pub const FRAME: &str = "dimensionless scalar parameter space";
pub const CHART: &str = "dimensionless parameter box";
pub const PRIMITIVE_EQUATION: &str = "expression <= 0";
pub const QUANTIFIERS: &[&str] = &[
    "exists_causal_policy_per_design",
    "forall_admitted_worlds",
    "forall_admitted_executions",
];
pub const MAX_VARIABLES: usize = 64;
pub const MAX_SPLIT_PARAMETERS: usize = 6;
pub const MAX_NODES: usize = 4096;
pub const MAX_EDGES: usize = 16_384;
pub const MAX_EXPONENT: u32 = 32;
pub const MAX_EXACT_WORK: usize = 8_000_000;

const STATEMENT_KEYS: &[&str] = &[
    "schema",
    "profile",
    "variables",
    "split_set",
    "box",
    "comparator",
    "dag_blake3",
    "precision",
    "dag",
];
const PAYLOAD_KEYS: &[&str] = &[
    "schema",
    "profile",
    "variables",
    "split_set",
    "box",
    "comparator",
    "dag_blake3",
    "precision",
    "assertion",
    "enclosure",
];

/// The enclosure was independently computed, not copied from the claimed bounds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnclosureSummary {
    pub enclosure: Interval,
    pub assertion: &'static str,
    pub variables: usize,
    pub split_parameters: usize,
    pub nodes: usize,
    pub work: usize,
    pub dag_blake3: String,
}

impl EnclosureSummary {
    pub fn into_json(self) -> JsonValue {
        JsonValue::Obj(vec![
            ("assertion".into(), JsonValue::Str(self.assertion.into())),
            ("dag_blake3".into(), JsonValue::Str(self.dag_blake3)),
            ("enclosure".into(), interval_json(&self.enclosure)),
            ("nodes".into(), JsonValue::Int(self.nodes as i64)),
            (
                "split_parameters".into(),
                JsonValue::Int(self.split_parameters as i64),
            ),
            ("variables".into(), JsonValue::Int(self.variables as i64)),
            ("work".into(), JsonValue::Int(self.work as i64)),
        ])
    }
}

fn interval_json(interval: &Interval) -> JsonValue {
    JsonValue::Obj(vec![
        (
            "hi_grid".into(),
            JsonValue::Str(interval.hi_grid().to_string()),
        ),
        ("impl".into(), JsonValue::Str(INTERVAL_IMPL_ID.into())),
        (
            "lo_grid".into(),
            JsonValue::Str(interval.lo_grid().to_string()),
        ),
        (
            "precision".into(),
            JsonValue::Int(i64::from(interval.prec())),
        ),
    ])
}

pub(crate) struct IntervalBoxChecker;
pub(crate) static CHECKER: IntervalBoxChecker = IntervalBoxChecker;

impl Checker for IntervalBoxChecker {
    fn kind(&self) -> &'static str {
        "interval-box"
    }

    fn version(&self) -> u32 {
        1
    }

    fn check(&self, _payload: &JsonValue) -> CheckVerdict {
        rejected(RuleRejection::new(
            RuleId::SideEquationsMissing,
            "proof.equations_dag",
            "interval-box requires the actual primitive DAG in a complete bundle",
        ))
        .verdict
    }

    fn check_bundle(&self, bundle: &Bundle, limits: &Limits) -> CheckOutcome {
        let result = bind_statement(bundle, limits)
            .and_then(|dag| recompute_enclosure(&bundle.proof.payload, dag, limits));
        match result {
            Ok(summary) => CheckOutcome {
                verdict: CheckVerdict::Accept,
                path: "proof.payload".into(),
                recomputed_values: Some(summary.into_json()),
            },
            Err(error) => rejected(error),
        }
    }
}

fn rejected(error: RuleRejection) -> CheckOutcome {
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

fn fail(path: &str, message: impl Into<String>) -> RuleRejection {
    RuleRejection::new(RuleId::IntervalBoxCheckFailed, path, message)
}

fn limit(path: &str, message: impl Into<String>) -> RuleRejection {
    RuleRejection::new(RuleId::LimitsExceeded, path, message)
}

fn scope(path: &str, message: impl Into<String>) -> RuleRejection {
    RuleRejection::new(RuleId::KindOutOfScope, path, message)
}

fn arithmetic(error: ArithError, path: &str) -> RuleRejection {
    match error {
        ArithError::LimitsExceeded { .. } => limit(path, error.to_string()),
        _ => fail(path, error.to_string()),
    }
}

fn required<'a>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a JsonValue, RuleRejection> {
    value.get(key).ok_or_else(|| {
        RuleRejection::new(RuleId::SchemaMissingField, path, format!("missing {key}"))
    })
}

fn array<'a>(value: &'a JsonValue, path: &str) -> Result<&'a [JsonValue], RuleRejection> {
    value
        .as_arr()
        .ok_or_else(|| RuleRejection::new(RuleId::SchemaFieldType, path, "expected an array"))
}

fn closed(value: &JsonValue, keys: &[&str], path: &str) -> Result<(), RuleRejection> {
    let entries = value
        .as_obj()
        .ok_or_else(|| RuleRejection::new(RuleId::SchemaFieldType, path, "expected an object"))?;
    for (index, (key, _)) in entries.iter().enumerate() {
        if !keys.contains(&key.as_str()) {
            return Err(RuleRejection::new(
                RuleId::SchemaUnknownField,
                format!("{path}.{key}"),
                "field is outside the single-constraint interval profile",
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

fn same(actual: &JsonValue, expected: &JsonValue) -> bool {
    serialize_canonical(actual) == serialize_canonical(expected)
}

fn payload_shape(payload: &JsonValue) -> Result<(), RuleRejection> {
    closed(payload, PAYLOAD_KEYS, "proof.payload")?;
    if payload.get("schema").and_then(JsonValue::as_str) != Some(PAYLOAD_SCHEMA) {
        return Err(RuleRejection::new(
            RuleId::SchemaUnknown,
            "proof.payload.schema",
            "expected the interval-box payload schema",
        ));
    }
    if payload.get("profile").and_then(JsonValue::as_str) != Some(PROFILE)
        || payload.get("comparator").and_then(JsonValue::as_str) != Some("<=")
    {
        return Err(scope(
            "proof.payload",
            "only the single dimensionless constraint expression <= 0 is supported",
        ));
    }
    Ok(())
}

/// Arithmetic-free statement binding, also used before parsing domain endpoints.
pub(crate) fn bind_raw_statement(
    query: &JsonValue,
    payload: &JsonValue,
    dag: &JsonValue,
    domain: &JsonValue,
) -> Result<(), RuleRejection> {
    payload_shape(payload)?;
    closed(
        query,
        &[
            "schema",
            "model",
            "assumptions",
            "domain",
            "policy_class",
            "quantifiers",
            "statement",
        ],
        "query.bytes",
    )?;
    if query.get("schema").and_then(JsonValue::as_str) != Some("frob.mission.query/1") {
        return Err(RuleRejection::new(
            RuleId::QueryMismatch,
            "query.bytes.schema",
            "expected a mission query for one explicitly declared scalar constraint",
        ));
    }
    let quantifiers = array(
        required(query, "quantifiers", "query.quantifiers")?,
        "query.quantifiers",
    )?;
    if !quantifiers
        .iter()
        .map(JsonValue::as_str)
        .eq(QUANTIFIERS.iter().copied().map(Some))
        || !array(
            required(query, "assumptions", "query.assumptions")?,
            "query.assumptions",
        )?
        .is_empty()
    {
        return Err(scope(
            "query.bytes",
            "the single-constraint query requires the exact mission prefix and no extra assumptions",
        ));
    }
    let policy = required(query, "policy_class", "query.policy_class")?;
    closed(policy, &["kind", "randomization"], "query.policy_class")?;
    if policy.get("kind").and_then(JsonValue::as_str) != Some("static-single-constraint")
        || policy.get("randomization").and_then(JsonValue::as_str) != Some("none")
    {
        return Err(scope(
            "query.policy_class",
            "only the explicit static single-constraint policy is checked",
        ));
    }
    let statement = required(query, "statement", "query.bytes.statement")?;
    closed(statement, STATEMENT_KEYS, "query.bytes.statement")?;
    for key in STATEMENT_KEYS.iter().copied().filter(|key| *key != "dag") {
        let actual = required(payload, key, &format!("proof.payload.{key}"))?;
        let expected = required(statement, key, &format!("query.bytes.statement.{key}"))?;
        if !same(actual, expected) {
            return Err(RuleRejection::new(
                RuleId::QueryMismatch,
                format!("proof.payload.{key}"),
                "payload differs from the complete scalar-constraint query",
            ));
        }
    }
    if !same(
        dag,
        required(statement, "dag", "query.bytes.statement.dag")?,
    ) {
        return Err(RuleRejection::new(
            RuleId::QueryMismatch,
            "proof.equations_dag",
            "the actual primitive DAG differs from the complete query",
        ));
    }
    validate_domain_shape(domain, "domain")?;
    for (actual, path) in [
        (
            required(payload, "box", "proof.payload.box")?,
            "proof.payload.box",
        ),
        (required(query, "domain", "query.domain")?, "query.domain"),
    ] {
        validate_domain_shape(actual, path)?;
        if !same(actual, domain) {
            return Err(RuleRejection::new(
                RuleId::QueryDomain,
                path,
                "every coordinate and endpoint membership must match the complete declared box",
            ));
        }
    }
    check_dag_digest(payload, dag)?;
    Ok(())
}

fn check_dag_digest(payload: &JsonValue, dag: &JsonValue) -> Result<String, RuleRejection> {
    let digest = blake3::hash_hex(serialize_canonical(dag).as_bytes());
    if payload.get("dag_blake3").and_then(JsonValue::as_str) != Some(digest.as_str()) {
        return Err(RuleRejection::new(
            RuleId::HashEquationsDigest,
            "proof.payload.dag_blake3",
            "digest must equal plain BLAKE3 of the actual canonical JSON primitive DAG",
        ));
    }
    Ok(digest)
}

fn bind_statement<'a>(bundle: &'a Bundle, limits: &Limits) -> Result<&'a JsonValue, RuleRejection> {
    let assertion = bundle
        .proof
        .payload
        .get("assertion")
        .and_then(JsonValue::as_str);
    let expected_claim = match assertion {
        Some("holds") => "family-inclusion",
        Some("fails") => "family-exclusion",
        _ => return Err(scope("proof.payload.assertion", "expected holds or fails")),
    };
    if bundle.claim.kind != expected_claim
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
        || !bundle.assumptions.is_empty()
    {
        return Err(scope(
            "claim",
            "this profile proves only the declared static scalar inequality, with no additional assertions or assumptions",
        ));
    }
    if !bundle.proof.side_conditions.is_empty()
        || !bundle.proof.required_side_conditions.is_empty()
        || bundle.proof.primitive_equations.len() != 1
        || bundle.proof.primitive_equations[0] != PRIMITIVE_EQUATION
    {
        return Err(RuleRejection::new(
            RuleId::SideConditionRejected,
            "proof.primitive_equations",
            "the sole primitive assertion must be expression <= 0; auxiliary conditions are not admitted",
        ));
    }
    if bundle.definitions.units != "SI"
        || bundle.definitions.frame != FRAME
        || !bundle.definitions.clocks.is_empty()
        || !bundle.definitions.ports_ordered.is_empty()
    {
        return Err(RuleRejection::new(
            RuleId::FieldType,
            "definitions",
            "expected dimensionless scalar parameter space with no clocks or physical ports",
        ));
    }
    let dag = bundle.proof.equations_dag.as_ref().ok_or_else(|| {
        RuleRejection::new(
            RuleId::SideEquationsMissing,
            "proof.equations_dag",
            "the actual primitive expression DAG must travel in the bundle",
        )
    })?;
    let query = parse_canonical(bundle.query.bytes.as_bytes(), limits).map_err(|error| {
        RuleRejection::new(RuleId::QueryMismatch, "query.bytes", error.to_string())
    })?;
    let domain = required(&query, "domain", "query.domain")?;
    bind_raw_statement(&query, &bundle.proof.payload, dag, domain)?;
    if query.get("model").and_then(JsonValue::as_str) != Some(bundle.plant.model.as_str())
        || !array(
            required(&query, "assumptions", "query.assumptions")?,
            "query.assumptions",
        )?
        .is_empty()
    {
        return Err(RuleRejection::new(
            RuleId::QueryMismatch,
            "query.bytes",
            "the explicit model and empty assumption list must match the query",
        ));
    }
    Ok(dag)
}

/// Validate only the closed wire shape, without parsing any untrusted integer.
pub(crate) fn validate_domain_shape(
    domain: &JsonValue,
    path: &str,
) -> Result<usize, RuleRejection> {
    closed(domain, &["chart", "cell"], path)?;
    if domain.get("chart").and_then(JsonValue::as_str) != Some(CHART) {
        return Err(scope(
            path,
            "expected the dimensionless parameter box chart",
        ));
    }
    let cell = required(domain, "cell", path)?;
    closed(cell, &["lo", "hi", "closed"], &format!("{path}.cell"))?;
    let lo = array(required(cell, "lo", path)?, path)?;
    let hi = array(required(cell, "hi", path)?, path)?;
    let markers = array(required(cell, "closed", path)?, path)?;
    if lo.is_empty() || lo.len() > MAX_VARIABLES {
        return Err(limit(path, "box must have between 1 and 64 coordinates"));
    }
    if lo.len() != hi.len() || lo.len() != markers.len() {
        return Err(fail(
            path,
            "box endpoints and membership arrays have different dimensions",
        ));
    }
    for (index, (lower, upper)) in lo.iter().zip(hi).enumerate() {
        for value in [lower, upper] {
            let pair = array(value, path)?;
            if pair.len() != 2 || pair.iter().any(|part| part.as_str().is_none()) {
                return Err(RuleRejection::new(
                    RuleId::NumRationalForm,
                    format!("{path}.cell[{index}]"),
                    "each coordinate is a reduced integer pair, including in a one-dimensional box",
                ));
            }
        }
        let pair = array(&markers[index], path)?;
        if pair.len() != 2 || pair.iter().any(|part| part.as_bool().is_none()) {
            return Err(fail(
                path,
                "each coordinate requires two endpoint-membership booleans",
            ));
        }
    }
    Ok(lo.len())
}

/// Domain ingress has its own bounded parser; full proof evaluation has another
/// work budget that includes these same inputs and every expression operation.
pub(crate) fn parse_bounded_domain(
    domain: &JsonValue,
    limits: &Limits,
) -> Result<Domain, RuleRejection> {
    parse_domain_with_work(domain, &mut Work::new(limits), "domain")
}

fn parse_domain_with_work(
    domain: &JsonValue,
    work: &mut Work,
    path: &str,
) -> Result<Domain, RuleRejection> {
    let dimensions = validate_domain_shape(domain, path)?;
    let cell = required(domain, "cell", path)?;
    let lo_values = array(required(cell, "lo", path)?, path)?;
    let hi_values = array(required(cell, "hi", path)?, path)?;
    let markers = array(required(cell, "closed", path)?, path)?;
    let mut lo = Vec::with_capacity(dimensions);
    let mut hi = Vec::with_capacity(dimensions);
    let mut closed_ends = Vec::with_capacity(dimensions);
    for index in 0..dimensions {
        let lower = work.pair(&lo_values[index], &format!("{path}.cell.lo[{index}]"))?;
        let upper = work.pair(&hi_values[index], &format!("{path}.cell.hi[{index}]"))?;
        let marker = markers[index].as_arr().unwrap();
        let closed = (marker[0].as_bool().unwrap(), marker[1].as_bool().unwrap());
        let order = work.compare(&lower, &upper, path)?;
        if order.is_gt() || (order.is_eq() && !(closed.0 && closed.1)) {
            return Err(fail(path, "the box is reversed or empty"));
        }
        lo.push(lower);
        hi.push(upper);
        closed_ends.push(closed);
    }
    Ok(Domain {
        chart: CHART.into(),
        cell: DomainCell {
            lo,
            hi,
            closed: Some(closed_ends),
        },
    })
}

struct Work {
    bits: usize,
    entries_left: usize,
    remaining: usize,
    edges: usize,
}

impl Work {
    fn new(limits: &Limits) -> Self {
        Self {
            bits: limits.max_bigint_bits.min(COMPILED_LIMITS.max_bigint_bits),
            entries_left: limits
                .max_numeric_entries
                .min(COMPILED_LIMITS.max_numeric_entries),
            remaining: MAX_EXACT_WORK,
            edges: 0,
        }
    }

    fn number(&mut self, path: &str) -> Result<(), RuleRejection> {
        self.entries_left = self
            .entries_left
            .checked_sub(1)
            .ok_or_else(|| limit(path, "numeric entry limit exceeded"))?;
        Ok(())
    }

    fn charge(&mut self, bits: usize, times: usize, path: &str) -> Result<(), RuleRejection> {
        let words = bits.div_ceil(32).max(1);
        let cost = words
            .saturating_mul(words)
            .saturating_mul(words)
            .saturating_mul(16)
            .saturating_mul(times);
        self.remaining = self
            .remaining
            .checked_sub(cost)
            .ok_or_else(|| limit(path, "interval-box exact arithmetic work budget exceeded"))?;
        Ok(())
    }

    fn require_bits(&self, bits: usize, path: &str) -> Result<(), RuleRejection> {
        if bits > self.bits {
            Err(limit(
                path,
                format!(
                    "interval operation may require {bits} integer bits, limit {}",
                    self.bits
                ),
            ))
        } else {
            Ok(())
        }
    }

    fn integer_text(&mut self, text: &str, path: &str) -> Result<BigInt, RuleRejection> {
        self.number(path)?;
        self.charge(text.len().saturating_mul(4), 1, path)?;
        BigInt::parse_strict_with_limit(text, self.bits).map_err(|error| match error {
            ArithError::LimitsExceeded { .. } => arithmetic(error, path),
            _ => RuleRejection::new(RuleId::NumRationalForm, path, error.to_string()),
        })
    }

    fn rational_parts(
        &mut self,
        numerator: &str,
        denominator: &str,
        slash: bool,
        path: &str,
    ) -> Result<Rational, RuleRejection> {
        let numerator = self.integer_text(numerator, path)?;
        let denominator = self.integer_text(denominator, path)?;
        self.charge(numerator.bit_len().max(denominator.bit_len()), 2, path)?;
        if !denominator.is_positive()
            || (slash && denominator.is_one())
            || !numerator
                .gcd(&denominator)
                .map_err(|error| arithmetic(error, path))?
                .is_one()
        {
            return Err(RuleRejection::new(
                RuleId::NumRationalForm,
                path,
                "rational must be reduced, with positive denominator; slash integers omit /1",
            ));
        }
        Rational::new(numerator, denominator).map_err(|error| arithmetic(error, path))
    }

    fn pair(&mut self, value: &JsonValue, path: &str) -> Result<Rational, RuleRejection> {
        let pair = array(value, path)?;
        if pair.len() != 2 {
            return Err(RuleRejection::new(
                RuleId::NumRationalForm,
                path,
                "expected an integer pair",
            ));
        }
        let numerator = pair[0].as_str().ok_or_else(|| {
            RuleRejection::new(RuleId::NumRationalForm, path, "expected an integer string")
        })?;
        let denominator = pair[1].as_str().ok_or_else(|| {
            RuleRejection::new(RuleId::NumRationalForm, path, "expected an integer string")
        })?;
        self.rational_parts(numerator, denominator, false, path)
    }

    fn rational(&mut self, value: &JsonValue, path: &str) -> Result<Rational, RuleRejection> {
        let text = value.as_str().ok_or_else(|| {
            RuleRejection::new(
                RuleId::NumRationalForm,
                path,
                "expected a reduced rational slash string",
            )
        })?;
        match text.split_once('/') {
            Some((numerator, denominator)) => {
                self.rational_parts(numerator, denominator, true, path)
            }
            None => self.rational_parts(text, "1", false, path),
        }
    }

    fn compare(
        &mut self,
        a: &Rational,
        b: &Rational,
        path: &str,
    ) -> Result<std::cmp::Ordering, RuleRejection> {
        self.charge(
            a.num()
                .bit_len()
                .saturating_add(b.den().bit_len())
                .max(b.num().bit_len().saturating_add(a.den().bit_len())),
            2,
            path,
        )?;
        let left = a
            .num()
            .mul_with_limit(b.den(), self.bits)
            .map_err(|e| arithmetic(e, path))?;
        let right = b
            .num()
            .mul_with_limit(a.den(), self.bits)
            .map_err(|e| arithmetic(e, path))?;
        Ok(left.cmp(&right))
    }

    fn enclose(
        &mut self,
        lo: &Rational,
        hi: &Rational,
        precision: u32,
        path: &str,
    ) -> Result<Interval, RuleRejection> {
        let bits = lo
            .num()
            .bit_len()
            .max(hi.num().bit_len())
            .saturating_add(precision as usize);
        self.require_bits(bits, path)?;
        self.charge(
            bits.max(lo.den().bit_len()).max(hi.den().bit_len()),
            4,
            path,
        )?;
        let scaled_lo = lo
            .num()
            .shl_bits_with_limit(precision as usize, self.bits)
            .map_err(|e| arithmetic(e, path))?;
        let scaled_hi = hi
            .num()
            .shl_bits_with_limit(precision as usize, self.bits)
            .map_err(|e| arithmetic(e, path))?;
        let lower = scaled_lo
            .div_floor(lo.den())
            .map_err(|e| arithmetic(e, path))?;
        let upper = scaled_hi
            .div_ceil(hi.den())
            .map_err(|e| arithmetic(e, path))?;
        self.checked(Interval::from_dyadic(lower, upper, precision), path)
    }

    fn checked(
        &self,
        result: Result<Interval, ArithError>,
        path: &str,
    ) -> Result<Interval, RuleRejection> {
        let result = result.map_err(|error| arithmetic(error, path))?;
        result
            .lo_grid()
            .check_limit(self.bits)
            .map_err(|e| arithmetic(e, path))?;
        result
            .hi_grid()
            .check_limit(self.bits)
            .map_err(|e| arithmetic(e, path))?;
        Ok(result)
    }

    fn unary(
        &mut self,
        op: &str,
        value: &Interval,
        exponent: u32,
        path: &str,
    ) -> Result<Interval, RuleRejection> {
        let bits = endpoint_bits(value);
        let scratch_bits = match op {
            "sqrt" => bits.saturating_add(value.prec() as usize),
            "pow" => bits
                .saturating_mul(exponent as usize)
                .max((value.prec() as usize).saturating_add(1)),
            _ => bits,
        };
        self.require_bits(scratch_bits, path)?;
        self.charge(scratch_bits, 2, path)?;
        let result = match op {
            "neg" => Ok(value.negate()),
            "abs" => Ok(value.abs()),
            "sqrt" => value.sqrt(),
            "pow" => value.pow_u32(exponent),
            _ => return Err(scope(path, "unknown unary interval operation")),
        };
        self.checked(result, path)
    }

    fn binary(
        &mut self,
        op: &str,
        lhs: &Interval,
        rhs: &Interval,
        path: &str,
    ) -> Result<Interval, RuleRejection> {
        let a = endpoint_bits(lhs);
        let b = endpoint_bits(rhs);
        let scratch_bits = match op {
            "sum" | "sub" => a.max(b).saturating_add(1),
            "product" => a.saturating_add(b),
            "div" => a
                .saturating_add(b)
                .max(a.saturating_add(lhs.prec() as usize)),
            _ => a.max(b),
        };
        self.require_bits(scratch_bits, path)?;
        self.charge(scratch_bits, if op == "div" { 8 } else { 4 }, path)?;
        let result = match op {
            "sum" => lhs.add(rhs),
            "sub" => lhs.sub(rhs),
            "product" => lhs.mul(rhs),
            "div" => lhs.div(rhs),
            "min" => lhs.min(rhs),
            "max" => lhs.max(rhs),
            _ => return Err(scope(path, "unknown binary interval operation")),
        };
        self.checked(result, path)
    }

    fn index(
        &mut self,
        value: &JsonValue,
        upper: usize,
        path: &str,
    ) -> Result<usize, RuleRejection> {
        self.number(path)?;
        self.charge(32, 1, path)?;
        let index = value
            .as_i64()
            .and_then(|value| usize::try_from(value).ok())
            .filter(|index| *index < upper)
            .ok_or_else(|| fail(path, "index must name an existing earlier node"))?;
        Ok(index)
    }

    fn edge(
        &mut self,
        value: &JsonValue,
        upper: usize,
        path: &str,
    ) -> Result<usize, RuleRejection> {
        self.edges = self
            .edges
            .checked_add(1)
            .filter(|edges| *edges <= MAX_EDGES)
            .ok_or_else(|| limit(path, "expression edge limit exceeded"))?;
        self.index(value, upper, path)
    }
}

fn endpoint_bits(value: &Interval) -> usize {
    value.lo_grid().bit_len().max(value.hi_grid().bit_len())
}

fn variable_names(value: &JsonValue) -> Result<BTreeMap<&str, usize>, RuleRejection> {
    let entries = array(value, "proof.payload.variables")?;
    if entries.is_empty() || entries.len() > MAX_VARIABLES {
        return Err(limit(
            "proof.payload.variables",
            "expected between 1 and 64 variables",
        ));
    }
    let mut variables = BTreeMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let path = format!("proof.payload.variables[{index}]");
        closed(entry, &["name", "unit"], &path)?;
        let name = required(entry, "name", &path)?
            .as_str()
            .ok_or_else(|| fail(&path, "variable name must be a string"))?;
        let bytes = name.as_bytes();
        if bytes.is_empty()
            || bytes.len() > 64
            || !bytes[0].is_ascii_alphabetic()
            || bytes
                .iter()
                .any(|byte| !(byte.is_ascii_alphanumeric() || *byte == b'_'))
        {
            return Err(fail(
                &path,
                "variable name must match [A-Za-z][A-Za-z0-9_]{0,63}",
            ));
        }
        if entry.get("unit").and_then(JsonValue::as_str) != Some("1") {
            return Err(RuleRejection::new(
                RuleId::FieldUnitsMismatch,
                &path,
                "only explicitly dimensionless variables are admitted",
            ));
        }
        if variables.insert(name, index).is_some() {
            return Err(fail(&path, "variable names must be unique"));
        }
    }
    Ok(variables)
}

/// Recompute and validate a candidate's enclosure. This entry point checks the
/// payload and actual DAG, but does not establish a bundle/query binding.
pub fn recompute_enclosure(
    payload: &JsonValue,
    dag: &JsonValue,
    limits: &Limits,
) -> Result<EnclosureSummary, RuleRejection> {
    payload_shape(payload)?;
    let dag_blake3 = check_dag_digest(payload, dag)?;
    let variables = variable_names(required(payload, "variables", "proof.payload.variables")?)?;
    let split = array(
        required(payload, "split_set", "proof.payload.split_set")?,
        "proof.payload.split_set",
    )?;
    if split.len() > MAX_SPLIT_PARAMETERS {
        return Err(scope(
            "proof.payload.split_set",
            "at most six parameters may be split",
        ));
    }
    let mut split_indices = Vec::with_capacity(split.len());
    for name in split {
        let index = name
            .as_str()
            .and_then(|name| variables.get(name))
            .copied()
            .ok_or_else(|| {
                fail(
                    "proof.payload.split_set",
                    "split parameter is not a declared variable",
                )
            })?;
        if split_indices.contains(&index) {
            return Err(fail(
                "proof.payload.split_set",
                "split parameters must be unique",
            ));
        }
        split_indices.push(index);
    }
    let assertion = match payload.get("assertion").and_then(JsonValue::as_str) {
        Some("holds") => "holds",
        Some("fails") => "fails",
        _ => return Err(scope("proof.payload.assertion", "expected holds or fails")),
    };
    let mut work = Work::new(limits);
    work.number("proof.payload.precision")?;
    let precision = required(payload, "precision", "proof.payload.precision")?
        .as_i64()
        .and_then(|value| u32::try_from(value).ok())
        .filter(|precision| *precision >= 1)
        .ok_or_else(|| {
            RuleRejection::new(
                RuleId::NumIntervalDecl,
                "proof.payload.precision",
                "precision must be a positive integer",
            )
        })?;
    work.require_bits(
        (precision as usize).saturating_add(1),
        "proof.payload.precision",
    )?;
    let raw_box = required(payload, "box", "proof.payload.box")?;
    if validate_domain_shape(raw_box, "proof.payload.box")? != variables.len() {
        return Err(fail(
            "proof.payload.box",
            "box must include every declared variable in order",
        ));
    }
    let domain = parse_domain_with_work(raw_box, &mut work, "proof.payload.box")?;
    let claimed = required(payload, "enclosure", "proof.payload.enclosure")?;
    closed(
        claimed,
        &["impl", "precision", "lo_grid", "hi_grid"],
        "proof.payload.enclosure",
    )?;
    work.number("proof.payload.enclosure.precision")?;
    if claimed.get("impl").and_then(JsonValue::as_str) != Some(INTERVAL_IMPL_ID)
        || claimed.get("precision").and_then(JsonValue::as_i64) != Some(i64::from(precision))
    {
        return Err(RuleRejection::new(
            RuleId::NumIntervalDecl,
            "proof.payload.enclosure",
            "enclosure must use frob-cert/dyadic-1 at the payload's declared precision",
        ));
    }
    let mut endpoints = Vec::with_capacity(2);
    for field in ["lo_grid", "hi_grid"] {
        let path = format!("proof.payload.enclosure.{field}");
        let text = required(claimed, field, &path)?.as_str().ok_or_else(|| {
            RuleRejection::new(
                RuleId::NumRationalForm,
                &path,
                "expected an integer grid endpoint",
            )
        })?;
        endpoints.push(work.integer_text(text, &path)?);
    }
    if endpoints[0] > endpoints[1] {
        return Err(fail(
            "proof.payload.enclosure",
            "claimed enclosure is reversed",
        ));
    }
    let mut box_values = Vec::with_capacity(variables.len());
    for (index, (lo, hi)) in domain.cell.lo.iter().zip(&domain.cell.hi).enumerate() {
        box_values.push(work.enclose(lo, hi, precision, &format!("proof.payload.box[{index}]"))?);
    }
    closed(dag, &["nodes", "root"], "proof.equations_dag")?;
    let nodes = array(
        required(dag, "nodes", "proof.equations_dag.nodes")?,
        "proof.equations_dag.nodes",
    )?;
    if nodes.is_empty() || nodes.len() > MAX_NODES {
        return Err(limit(
            "proof.equations_dag.nodes",
            "expected between 1 and 4096 DAG nodes",
        ));
    }
    let root = work.index(
        required(dag, "root", "proof.equations_dag.root")?,
        nodes.len(),
        "proof.equations_dag.root",
    )?;
    let mut values: Vec<Interval> = Vec::with_capacity(nodes.len());
    // Every node is checked, including unreachable ones; references always point
    // backward, making evaluation iterative and cycles impossible.
    for (index, node) in nodes.iter().enumerate() {
        let path = format!("proof.equations_dag.nodes[{index}]");
        work.charge(32, 1, &path)?;
        let op = required(node, "op", &path)?
            .as_str()
            .ok_or_else(|| fail(&path, "operation must be a string"))?;
        let value = match op {
            "const" => {
                closed(node, &["op", "value"], &path)?;
                let value = work.rational(required(node, "value", &path)?, &path)?;
                work.enclose(&value, &value, precision, &path)?
            }
            "var" => {
                closed(node, &["op", "name"], &path)?;
                let variable = required(node, "name", &path)?
                    .as_str()
                    .and_then(|name| variables.get(name))
                    .ok_or_else(|| fail(&path, "variable is absent from the complete box"))?;
                box_values[*variable].clone()
            }
            "sum" | "product" => {
                closed(node, &["op", "args"], &path)?;
                let args = array(required(node, "args", &path)?, &path)?;
                if args.is_empty() {
                    return Err(fail(&path, "sum and product need at least one argument"));
                }
                if args.len() > MAX_EDGES.saturating_sub(work.edges) {
                    return Err(limit(&path, "expression edge limit exceeded"));
                }
                let first = work.edge(&args[0], index, &path)?;
                let mut value = values[first].clone();
                for arg in &args[1..] {
                    let child = work.edge(arg, index, &path)?;
                    value = work.binary(op, &value, &values[child], &path)?;
                }
                value
            }
            "neg" | "abs" | "sqrt" | "pow" => {
                let keys: &[&str] = if op == "pow" {
                    &["op", "arg", "exponent"]
                } else {
                    &["op", "arg"]
                };
                closed(node, keys, &path)?;
                let child = work.edge(required(node, "arg", &path)?, index, &path)?;
                let exponent = if op == "pow" {
                    work.number(&path)?;
                    let exponent = required(node, "exponent", &path)?
                        .as_i64()
                        .and_then(|value| u32::try_from(value).ok())
                        .ok_or_else(|| fail(&path, "exponent must be a nonnegative integer"))?;
                    if exponent > MAX_EXPONENT {
                        return Err(limit(&path, "interval exponent exceeds 32"));
                    }
                    exponent
                } else {
                    0
                };
                work.unary(op, &values[child], exponent, &path)?
            }
            "sub" | "div" | "min" | "max" => {
                closed(node, &["op", "lhs", "rhs"], &path)?;
                let left = work.edge(required(node, "lhs", &path)?, index, &path)?;
                let right = work.edge(required(node, "rhs", &path)?, index, &path)?;
                work.binary(op, &values[left], &values[right], &path)?
            }
            _ => {
                return Err(scope(
                    &path,
                    "operation is outside the bounded algebraic interval grammar",
                ));
            }
        };
        values.push(value);
    }
    let enclosure = values[root].clone();
    if endpoints[0] > *enclosure.lo_grid() || endpoints[1] < *enclosure.hi_grid() {
        return Err(fail(
            "proof.payload.enclosure",
            "claimed enclosure does not contain the independently recomputed enclosure",
        ));
    }
    if (assertion == "holds" && enclosure.hi_grid().is_positive())
        || (assertion == "fails" && !enclosure.lo_grid().is_positive())
    {
        return Err(fail(
            "proof.payload.assertion",
            "holds requires recomputed upper <= 0; fails requires recomputed lower > 0",
        ));
    }
    Ok(EnclosureSummary {
        enclosure,
        assertion,
        variables: variables.len(),
        split_parameters: split.len(),
        nodes: nodes.len(),
        work: MAX_EXACT_WORK - work.remaining,
        dag_blake3,
    })
}

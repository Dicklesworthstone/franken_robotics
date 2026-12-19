//! Independent enclosure of one dimensionless scalar constraint over a rational box.

use std::collections::BTreeMap;

use super::common::{
    MISSION_QUANTIFIERS, closed as closed_with, ensure, rej, rejected, req_arr, required_named,
    same_canon, str_at,
};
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
pub const QUANTIFIERS: &[&str] = MISSION_QUANTIFIERS;
pub const MAX_VARIABLES: usize = 64;
pub const MAX_SPLIT_PARAMETERS: usize = 6;
pub const MAX_NODES: usize = 4096;
pub const MAX_EDGES: usize = 16_384;
pub const MAX_EXPONENT: u32 = 32;
pub const MAX_EXACT_WORK: usize = 8_000_000;

const UNKNOWN_MSG: &str = "field is outside the single-constraint interval profile";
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
        let iv = JsonValue::Obj(vec![
            (
                "hi_grid".into(),
                JsonValue::Str(self.enclosure.hi_grid().to_string()),
            ),
            ("impl".into(), JsonValue::Str(INTERVAL_IMPL_ID.into())),
            (
                "lo_grid".into(),
                JsonValue::Str(self.enclosure.lo_grid().to_string()),
            ),
            (
                "precision".into(),
                JsonValue::Int(i64::from(self.enclosure.prec())),
            ),
        ]);
        JsonValue::Obj(vec![
            ("assertion".into(), JsonValue::Str(self.assertion.into())),
            ("dag_blake3".into(), JsonValue::Str(self.dag_blake3)),
            ("enclosure".into(), iv),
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
        rejected(rej(
            RuleId::SideEquationsMissing,
            "proof.equations_dag",
            "interval-box requires the actual primitive DAG in a complete bundle",
        ))
        .verdict
    }

    fn check_bundle(&self, bundle: &Bundle, limits: &Limits) -> CheckOutcome {
        match bind_statement(bundle, limits)
            .and_then(|dag| recompute_enclosure(&bundle.proof.payload, dag, limits))
        {
            Ok(summary) => CheckOutcome {
                verdict: CheckVerdict::Accept,
                path: "proof.payload".into(),
                recomputed_values: Some(summary.into_json()),
            },
            Err(e) => rejected(e),
        }
    }
}

fn fail(path: &str, msg: impl Into<String>) -> RuleRejection {
    rej(RuleId::IntervalBoxCheckFailed, path, msg)
}
fn limit(path: &str, msg: impl Into<String>) -> RuleRejection {
    rej(RuleId::LimitsExceeded, path, msg)
}
fn scope(path: &str, msg: impl Into<String>) -> RuleRejection {
    rej(RuleId::KindOutOfScope, path, msg)
}
fn closed(value: &JsonValue, keys: &[&str], path: &str) -> Result<(), RuleRejection> {
    closed_with(value, keys, path, UNKNOWN_MSG)
}
fn arithmetic(e: ArithError, path: &str) -> RuleRejection {
    match e {
        ArithError::LimitsExceeded { .. } => limit(path, e.to_string()),
        _ => fail(path, e.to_string()),
    }
}

fn payload_shape(payload: &JsonValue) -> Result<(), RuleRejection> {
    closed(payload, PAYLOAD_KEYS, "proof.payload")?;
    ensure!(str_at(payload, "schema") == Some(PAYLOAD_SCHEMA) => SchemaUnknown,
        "proof.payload.schema", "expected the interval-box payload schema");
    ensure!(str_at(payload, "profile") == Some(PROFILE) && str_at(payload, "comparator") == Some("<=") =>
        KindOutOfScope, "proof.payload", "only the single dimensionless constraint expression <= 0 is supported");
    Ok(())
}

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
    ensure!(str_at(query, "schema") == Some("frob.mission.query/1") => QueryMismatch,
        "query.bytes.schema", "expected a mission query for one explicitly declared scalar constraint");
    let quantifiers = req_arr(
        required_named(query, "quantifiers", "query.quantifiers")?,
        "query.quantifiers",
    )?;
    ensure!(
        quantifiers.iter().map(JsonValue::as_str).eq(QUANTIFIERS.iter().copied().map(Some))
            && req_arr(required_named(query, "assumptions", "query.assumptions")?, "query.assumptions")?.is_empty()
        => KindOutOfScope, "query.bytes",
        "the single-constraint query requires the exact mission prefix and no extra assumptions"
    );
    let policy = required_named(query, "policy_class", "query.policy_class")?;
    closed(policy, &["kind", "randomization"], "query.policy_class")?;
    ensure!(str_at(policy, "kind") == Some("static-single-constraint") && str_at(policy, "randomization") == Some("none") =>
        KindOutOfScope, "query.policy_class", "only the explicit static single-constraint policy is checked");
    let statement = required_named(query, "statement", "query.bytes.statement")?;
    closed(statement, STATEMENT_KEYS, "query.bytes.statement")?;
    for key in STATEMENT_KEYS.iter().copied().filter(|k| *k != "dag") {
        let actual = required_named(payload, key, &format!("proof.payload.{key}"))?;
        let expected = required_named(statement, key, &format!("query.bytes.statement.{key}"))?;
        ensure!(same_canon(actual, expected) => QueryMismatch, format!("proof.payload.{key}"),
            "payload differs from the complete scalar-constraint query");
    }
    ensure!(same_canon(dag, required_named(statement, "dag", "query.bytes.statement.dag")?) =>
        QueryMismatch, "proof.equations_dag", "the actual primitive DAG differs from the complete query");
    validate_domain_shape(domain, "domain")?;
    for (actual, path) in [
        (
            required_named(payload, "box", "proof.payload.box")?,
            "proof.payload.box",
        ),
        (
            required_named(query, "domain", "query.domain")?,
            "query.domain",
        ),
    ] {
        validate_domain_shape(actual, path)?;
        ensure!(same_canon(actual, domain) => QueryDomain, path,
            "every coordinate and endpoint membership must match the complete declared box");
    }
    check_dag_digest(payload, dag)?;
    Ok(())
}

fn check_dag_digest(payload: &JsonValue, dag: &JsonValue) -> Result<String, RuleRejection> {
    let digest = blake3::hash_hex(serialize_canonical(dag).as_bytes());
    ensure!(str_at(payload, "dag_blake3") == Some(digest.as_str()) => HashEquationsDigest,
        "proof.payload.dag_blake3", "digest must equal plain BLAKE3 of the actual canonical JSON primitive DAG");
    Ok(digest)
}

fn bind_statement<'a>(bundle: &'a Bundle, limits: &Limits) -> Result<&'a JsonValue, RuleRejection> {
    let expected_claim = match str_at(&bundle.proof.payload, "assertion") {
        Some("holds") => "family-inclusion",
        Some("fails") => "family-exclusion",
        _ => return Err(scope("proof.payload.assertion", "expected holds or fails")),
    };
    ensure!(
        bundle.claim.kind == expected_claim
            && bundle.claim.horizon == "static"
            && bundle.claim.quantifiers.iter().map(String::as_str).eq(QUANTIFIERS.iter().copied())
            && bundle.claim.cost_bounds.is_none()
            && bundle.claim.unresolved_mass.is_none()
            && bundle.lineage.alpha_spend.is_empty()
            && bundle.assumptions.is_empty()
        => KindOutOfScope, "claim",
        "this profile proves only the declared static scalar inequality, with no additional assertions or assumptions"
    );
    ensure!(
        bundle.proof.side_conditions.is_empty()
            && bundle.proof.required_side_conditions.is_empty()
            && bundle.proof.primitive_equations.len() == 1
            && bundle.proof.primitive_equations[0] == PRIMITIVE_EQUATION
        => SideConditionRejected, "proof.primitive_equations",
        "the sole primitive assertion must be expression <= 0; auxiliary conditions are not admitted"
    );
    ensure!(
        bundle.definitions.units == "SI"
            && bundle.definitions.frame == FRAME
            && bundle.definitions.clocks.is_empty()
            && bundle.definitions.ports_ordered.is_empty()
        => FieldType, "definitions",
        "expected dimensionless scalar parameter space with no clocks or physical ports"
    );
    let dag = bundle.proof.equations_dag.as_ref().ok_or_else(|| {
        rej(
            RuleId::SideEquationsMissing,
            "proof.equations_dag",
            "the actual primitive expression DAG must travel in the bundle",
        )
    })?;
    let query = parse_canonical(bundle.query.bytes.as_bytes(), limits)
        .map_err(|e| rej(RuleId::QueryMismatch, "query.bytes", e.to_string()))?;
    bind_raw_statement(
        &query,
        &bundle.proof.payload,
        dag,
        required_named(&query, "domain", "query.domain")?,
    )?;
    ensure!(
        str_at(&query, "model") == Some(bundle.plant.model.as_str())
            && req_arr(required_named(&query, "assumptions", "query.assumptions")?, "query.assumptions")?.is_empty()
        => QueryMismatch, "query.bytes", "the explicit model and empty assumption list must match the query"
    );
    Ok(dag)
}

pub(crate) fn validate_domain_shape(
    domain: &JsonValue,
    path: &str,
) -> Result<usize, RuleRejection> {
    closed(domain, &["chart", "cell"], path)?;
    ensure!(str_at(domain, "chart") == Some(CHART) => KindOutOfScope, path,
        "expected the dimensionless parameter box chart");
    let cell = required_named(domain, "cell", path)?;
    closed(cell, &["lo", "hi", "closed"], &format!("{path}.cell"))?;
    let lo = req_arr(required_named(cell, "lo", path)?, path)?;
    let hi = req_arr(required_named(cell, "hi", path)?, path)?;
    let markers = req_arr(required_named(cell, "closed", path)?, path)?;
    ensure!(!lo.is_empty() && lo.len() <= MAX_VARIABLES => LimitsExceeded, path,
        "box must have between 1 and 64 coordinates");
    ensure!(lo.len() == hi.len() && lo.len() == markers.len() => IntervalBoxCheckFailed, path,
        "box endpoints and membership arrays have different dimensions");
    for (idx, (lower, upper)) in lo.iter().zip(hi).enumerate() {
        for v in [lower, upper] {
            let p = req_arr(v, path)?;
            ensure!(p.len() == 2 && p.iter().all(|part| part.as_str().is_some()) => NumRationalForm,
                format!("{path}.cell[{idx}]"),
                "each coordinate is a reduced integer pair, including in a one-dimensional box");
        }
        let m = req_arr(&markers[idx], path)?;
        ensure!(m.len() == 2 && m.iter().all(|part| part.as_bool().is_some()) => IntervalBoxCheckFailed,
            path, "each coordinate requires two endpoint-membership booleans");
    }
    Ok(lo.len())
}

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
    let dims = validate_domain_shape(domain, path)?;
    let cell = required_named(domain, "cell", path)?;
    let lo_v = req_arr(required_named(cell, "lo", path)?, path)?;
    let hi_v = req_arr(required_named(cell, "hi", path)?, path)?;
    let markers = req_arr(required_named(cell, "closed", path)?, path)?;
    let (mut lo, mut hi, mut ends) = (
        Vec::with_capacity(dims),
        Vec::with_capacity(dims),
        Vec::with_capacity(dims),
    );
    for i in 0..dims {
        let l = work.pair(&lo_v[i], &format!("{path}.cell.lo[{i}]"))?;
        let u = work.pair(&hi_v[i], &format!("{path}.cell.hi[{i}]"))?;
        let m = markers[i].as_arr().unwrap();
        let cl = (m[0].as_bool().unwrap(), m[1].as_bool().unwrap());
        let ord = work.compare(&l, &u, path)?;
        ensure!(!(ord.is_gt() || (ord.is_eq() && !(cl.0 && cl.1))) => IntervalBoxCheckFailed,
            path, "the box is reversed or empty");
        lo.push(l);
        hi.push(u);
        ends.push(cl);
    }
    Ok(Domain {
        chart: CHART.into(),
        cell: DomainCell {
            lo,
            hi,
            closed: Some(ends),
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
        let w = bits.div_ceil(32).max(1);
        let cost = w
            .saturating_mul(w)
            .saturating_mul(w)
            .saturating_mul(16)
            .saturating_mul(times);
        self.remaining = self
            .remaining
            .checked_sub(cost)
            .ok_or_else(|| limit(path, "interval-box exact arithmetic work budget exceeded"))?;
        Ok(())
    }

    fn require_bits(&self, bits: usize, path: &str) -> Result<(), RuleRejection> {
        ensure!(bits <= self.bits => LimitsExceeded, path,
            format!("interval operation may require {bits} integer bits, limit {}", self.bits));
        Ok(())
    }

    fn integer_text(&mut self, text: &str, path: &str) -> Result<BigInt, RuleRejection> {
        self.number(path)?;
        self.charge(text.len().saturating_mul(4), 1, path)?;
        BigInt::parse_strict_with_limit(text, self.bits).map_err(|e| match e {
            ArithError::LimitsExceeded { .. } => arithmetic(e, path),
            _ => rej(RuleId::NumRationalForm, path, e.to_string()),
        })
    }

    fn rational_parts(
        &mut self,
        num: &str,
        den: &str,
        slash: bool,
        path: &str,
    ) -> Result<Rational, RuleRejection> {
        let (n, d) = (self.integer_text(num, path)?, self.integer_text(den, path)?);
        self.charge(n.bit_len().max(d.bit_len()), 2, path)?;
        ensure!(d.is_positive() && !(slash && d.is_one()) && n.gcd(&d).map_err(|e| arithmetic(e, path))?.is_one() =>
            NumRationalForm, path, "rational must be reduced, with positive denominator; slash integers omit /1");
        Rational::new(n, d).map_err(|e| arithmetic(e, path))
    }

    fn pair(&mut self, value: &JsonValue, path: &str) -> Result<Rational, RuleRejection> {
        let p = req_arr(value, path)?;
        ensure!(p.len() == 2 => NumRationalForm, path, "expected an integer pair");
        let n = p[0]
            .as_str()
            .ok_or_else(|| rej(RuleId::NumRationalForm, path, "expected an integer string"))?;
        let d = p[1]
            .as_str()
            .ok_or_else(|| rej(RuleId::NumRationalForm, path, "expected an integer string"))?;
        self.rational_parts(n, d, false, path)
    }

    fn rational(&mut self, value: &JsonValue, path: &str) -> Result<Rational, RuleRejection> {
        let text = value.as_str().ok_or_else(|| {
            rej(
                RuleId::NumRationalForm,
                path,
                "expected a reduced rational slash string",
            )
        })?;
        match text.split_once('/') {
            Some((n, d)) => self.rational_parts(n, d, true, path),
            None => self.rational_parts(text, "1", false, path),
        }
    }

    fn compare(
        &mut self,
        a: &Rational,
        b: &Rational,
        path: &str,
    ) -> Result<std::cmp::Ordering, RuleRejection> {
        let bits = a
            .num()
            .bit_len()
            .saturating_add(b.den().bit_len())
            .max(b.num().bit_len().saturating_add(a.den().bit_len()));
        self.charge(bits, 2, path)?;
        let l = a
            .num()
            .mul_with_limit(b.den(), self.bits)
            .map_err(|e| arithmetic(e, path))?;
        let r = b
            .num()
            .mul_with_limit(a.den(), self.bits)
            .map_err(|e| arithmetic(e, path))?;
        Ok(l.cmp(&r))
    }

    fn enclose(
        &mut self,
        lo: &Rational,
        hi: &Rational,
        prec: u32,
        path: &str,
    ) -> Result<Interval, RuleRejection> {
        let bits = lo
            .num()
            .bit_len()
            .max(hi.num().bit_len())
            .saturating_add(prec as usize);
        self.require_bits(bits, path)?;
        self.charge(
            bits.max(lo.den().bit_len()).max(hi.den().bit_len()),
            4,
            path,
        )?;
        let slo = lo
            .num()
            .shl_bits_with_limit(prec as usize, self.bits)
            .map_err(|e| arithmetic(e, path))?;
        let shi = hi
            .num()
            .shl_bits_with_limit(prec as usize, self.bits)
            .map_err(|e| arithmetic(e, path))?;
        let l = slo.div_floor(lo.den()).map_err(|e| arithmetic(e, path))?;
        let u = shi.div_ceil(hi.den()).map_err(|e| arithmetic(e, path))?;
        self.checked(Interval::from_dyadic(l, u, prec), path)
    }

    fn checked(
        &self,
        res: Result<Interval, ArithError>,
        path: &str,
    ) -> Result<Interval, RuleRejection> {
        let iv = res.map_err(|e| arithmetic(e, path))?;
        iv.lo_grid()
            .check_limit(self.bits)
            .map_err(|e| arithmetic(e, path))?;
        iv.hi_grid()
            .check_limit(self.bits)
            .map_err(|e| arithmetic(e, path))?;
        Ok(iv)
    }

    fn unary(
        &mut self,
        op: &str,
        v: &Interval,
        exp: u32,
        path: &str,
    ) -> Result<Interval, RuleRejection> {
        let bits = endpoint_bits(v);
        let scratch = match op {
            "sqrt" => bits.saturating_add(v.prec() as usize),
            "pow" => bits
                .saturating_mul(exp as usize)
                .max((v.prec() as usize).saturating_add(1)),
            _ => bits,
        };
        self.require_bits(scratch, path)?;
        self.charge(scratch, 2, path)?;
        let res = match op {
            "neg" => Ok(v.negate()),
            "abs" => Ok(v.abs()),
            "sqrt" => v.sqrt(),
            "pow" => v.pow_u32(exp),
            _ => return Err(scope(path, "unknown unary interval operation")),
        };
        self.checked(res, path)
    }

    fn binary(
        &mut self,
        op: &str,
        lhs: &Interval,
        rhs: &Interval,
        path: &str,
    ) -> Result<Interval, RuleRejection> {
        let (a, b) = (endpoint_bits(lhs), endpoint_bits(rhs));
        let scratch = match op {
            "sum" | "sub" => a.max(b).saturating_add(1),
            "product" => a.saturating_add(b),
            "div" => a
                .saturating_add(b)
                .max(a.saturating_add(lhs.prec() as usize)),
            _ => a.max(b),
        };
        self.require_bits(scratch, path)?;
        self.charge(scratch, if op == "div" { 8 } else { 4 }, path)?;
        let res = match op {
            "sum" => lhs.add(rhs),
            "sub" => lhs.sub(rhs),
            "product" => lhs.mul(rhs),
            "div" => lhs.div(rhs),
            "min" => lhs.min(rhs),
            "max" => lhs.max(rhs),
            _ => return Err(scope(path, "unknown binary interval operation")),
        };
        self.checked(res, path)
    }

    fn index(&mut self, v: &JsonValue, upper: usize, path: &str) -> Result<usize, RuleRejection> {
        self.number(path)?;
        self.charge(32, 1, path)?;
        v.as_i64()
            .and_then(|x| usize::try_from(x).ok())
            .filter(|i| *i < upper)
            .ok_or_else(|| fail(path, "index must name an existing earlier node"))
    }

    fn edge(&mut self, v: &JsonValue, upper: usize, path: &str) -> Result<usize, RuleRejection> {
        self.edges = self
            .edges
            .checked_add(1)
            .filter(|e| *e <= MAX_EDGES)
            .ok_or_else(|| limit(path, "expression edge limit exceeded"))?;
        self.index(v, upper, path)
    }
}

fn endpoint_bits(v: &Interval) -> usize {
    v.lo_grid().bit_len().max(v.hi_grid().bit_len())
}

fn variable_names(value: &JsonValue) -> Result<BTreeMap<&str, usize>, RuleRejection> {
    let entries = req_arr(value, "proof.payload.variables")?;
    ensure!(!entries.is_empty() && entries.len() <= MAX_VARIABLES => LimitsExceeded,
        "proof.payload.variables", "expected between 1 and 64 variables");
    let mut vars = BTreeMap::new();
    for (i, entry) in entries.iter().enumerate() {
        let p = format!("proof.payload.variables[{i}]");
        closed(entry, &["name", "unit"], &p)?;
        let name = required_named(entry, "name", &p)?
            .as_str()
            .ok_or_else(|| fail(&p, "variable name must be a string"))?;
        let b = name.as_bytes();
        ensure!(!b.is_empty() && b.len() <= 64 && b[0].is_ascii_alphabetic()
            && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_') =>
            IntervalBoxCheckFailed, &p, "variable name must match [A-Za-z][A-Za-z0-9_]{0,63}");
        ensure!(str_at(entry, "unit") == Some("1") => FieldUnitsMismatch, &p,
            "only explicitly dimensionless variables are admitted");
        ensure!(vars.insert(name, i).is_none() => IntervalBoxCheckFailed, &p, "variable names must be unique");
    }
    Ok(vars)
}

pub fn recompute_enclosure(
    payload: &JsonValue,
    dag: &JsonValue,
    limits: &Limits,
) -> Result<EnclosureSummary, RuleRejection> {
    payload_shape(payload)?;
    let dag_blake3 = check_dag_digest(payload, dag)?;
    let vars = variable_names(required_named(
        payload,
        "variables",
        "proof.payload.variables",
    )?)?;
    let split = req_arr(
        required_named(payload, "split_set", "proof.payload.split_set")?,
        "proof.payload.split_set",
    )?;
    ensure!(split.len() <= MAX_SPLIT_PARAMETERS => KindOutOfScope, "proof.payload.split_set",
        "at most six parameters may be split");
    let mut split_idx = Vec::with_capacity(split.len());
    for name in split {
        let idx = name
            .as_str()
            .and_then(|n| vars.get(n))
            .copied()
            .ok_or_else(|| {
                fail(
                    "proof.payload.split_set",
                    "split parameter is not a declared variable",
                )
            })?;
        ensure!(!split_idx.contains(&idx) => IntervalBoxCheckFailed, "proof.payload.split_set",
            "split parameters must be unique");
        split_idx.push(idx);
    }
    let assertion = match str_at(payload, "assertion") {
        Some("holds") => "holds",
        Some("fails") => "fails",
        _ => return Err(scope("proof.payload.assertion", "expected holds or fails")),
    };
    let mut work = Work::new(limits);
    work.number("proof.payload.precision")?;
    let prec = required_named(payload, "precision", "proof.payload.precision")?
        .as_i64()
        .and_then(|v| u32::try_from(v).ok())
        .filter(|p| *p >= 1)
        .ok_or_else(|| {
            rej(
                RuleId::NumIntervalDecl,
                "proof.payload.precision",
                "precision must be a positive integer",
            )
        })?;
    work.require_bits((prec as usize).saturating_add(1), "proof.payload.precision")?;
    let raw_box = required_named(payload, "box", "proof.payload.box")?;
    ensure!(validate_domain_shape(raw_box, "proof.payload.box")? == vars.len() => IntervalBoxCheckFailed,
        "proof.payload.box", "box must include every declared variable in order");
    let domain = parse_domain_with_work(raw_box, &mut work, "proof.payload.box")?;
    let claimed = required_named(payload, "enclosure", "proof.payload.enclosure")?;
    closed(
        claimed,
        &["impl", "precision", "lo_grid", "hi_grid"],
        "proof.payload.enclosure",
    )?;
    work.number("proof.payload.enclosure.precision")?;
    ensure!(str_at(claimed, "impl") == Some(INTERVAL_IMPL_ID) && claimed.get("precision").and_then(JsonValue::as_i64) == Some(i64::from(prec)) =>
        NumIntervalDecl, "proof.payload.enclosure",
        "enclosure must use frob-cert/dyadic-1 at the payload's declared precision");
    let mut ends = Vec::with_capacity(2);
    for field in ["lo_grid", "hi_grid"] {
        let p = format!("proof.payload.enclosure.{field}");
        let t = required_named(claimed, field, &p)?
            .as_str()
            .ok_or_else(|| {
                rej(
                    RuleId::NumRationalForm,
                    &p,
                    "expected an integer grid endpoint",
                )
            })?;
        ends.push(work.integer_text(t, &p)?);
    }
    ensure!(ends[0] <= ends[1] => IntervalBoxCheckFailed, "proof.payload.enclosure", "claimed enclosure is reversed");
    let mut box_vals = Vec::with_capacity(vars.len());
    for (i, (lo, hi)) in domain.cell.lo.iter().zip(&domain.cell.hi).enumerate() {
        box_vals.push(work.enclose(lo, hi, prec, &format!("proof.payload.box[{i}]"))?);
    }
    closed(dag, &["nodes", "root"], "proof.equations_dag")?;
    let nodes = req_arr(
        required_named(dag, "nodes", "proof.equations_dag.nodes")?,
        "proof.equations_dag.nodes",
    )?;
    ensure!(!nodes.is_empty() && nodes.len() <= MAX_NODES => LimitsExceeded, "proof.equations_dag.nodes",
        "expected between 1 and 4096 DAG nodes");
    let root = work.index(
        required_named(dag, "root", "proof.equations_dag.root")?,
        nodes.len(),
        "proof.equations_dag.root",
    )?;
    let mut values: Vec<Interval> = Vec::with_capacity(nodes.len());
    for (idx, node) in nodes.iter().enumerate() {
        let p = format!("proof.equations_dag.nodes[{idx}]");
        work.charge(32, 1, &p)?;
        let op = required_named(node, "op", &p)?
            .as_str()
            .ok_or_else(|| fail(&p, "operation must be a string"))?;
        let val = match op {
            "const" => {
                closed(node, &["op", "value"], &p)?;
                let v = work.rational(required_named(node, "value", &p)?, &p)?;
                work.enclose(&v, &v, prec, &p)?
            }
            "var" => {
                closed(node, &["op", "name"], &p)?;
                let var = required_named(node, "name", &p)?
                    .as_str()
                    .and_then(|n| vars.get(n))
                    .ok_or_else(|| fail(&p, "variable is absent from the complete box"))?;
                box_vals[*var].clone()
            }
            "sum" | "product" => {
                closed(node, &["op", "args"], &p)?;
                let args = req_arr(required_named(node, "args", &p)?, &p)?;
                ensure!(!args.is_empty() => IntervalBoxCheckFailed, &p, "sum and product need at least one argument");
                ensure!(args.len() <= MAX_EDGES.saturating_sub(work.edges) => LimitsExceeded, &p, "expression edge limit exceeded");
                let first = work.edge(&args[0], idx, &p)?;
                let mut v = values[first].clone();
                for arg in &args[1..] {
                    let c = work.edge(arg, idx, &p)?;
                    v = work.binary(op, &v, &values[c], &p)?;
                }
                v
            }
            "neg" | "abs" | "sqrt" | "pow" => {
                let keys: &[&str] = if op == "pow" {
                    &["op", "arg", "exponent"]
                } else {
                    &["op", "arg"]
                };
                closed(node, keys, &p)?;
                let child = work.edge(required_named(node, "arg", &p)?, idx, &p)?;
                let exp = if op == "pow" {
                    work.number(&p)?;
                    let e = required_named(node, "exponent", &p)?
                        .as_i64()
                        .and_then(|x| u32::try_from(x).ok())
                        .ok_or_else(|| fail(&p, "exponent must be a nonnegative integer"))?;
                    ensure!(e <= MAX_EXPONENT => LimitsExceeded, &p, "interval exponent exceeds 32");
                    e
                } else {
                    0
                };
                work.unary(op, &values[child], exp, &p)?
            }
            "sub" | "div" | "min" | "max" => {
                closed(node, &["op", "lhs", "rhs"], &p)?;
                let l = work.edge(required_named(node, "lhs", &p)?, idx, &p)?;
                let r = work.edge(required_named(node, "rhs", &p)?, idx, &p)?;
                work.binary(op, &values[l], &values[r], &p)?
            }
            _ => {
                return Err(scope(
                    &p,
                    "operation is outside the bounded algebraic interval grammar",
                ));
            }
        };
        values.push(val);
    }
    let enclosure = values[root].clone();
    ensure!(ends[0] <= *enclosure.lo_grid() && ends[1] >= *enclosure.hi_grid() => IntervalBoxCheckFailed,
        "proof.payload.enclosure", "claimed enclosure does not contain the independently recomputed enclosure");
    ensure!(!((assertion == "holds" && enclosure.hi_grid().is_positive()) || (assertion == "fails" && !enclosure.lo_grid().is_positive())) =>
        IntervalBoxCheckFailed, "proof.payload.assertion",
        "holds requires recomputed upper <= 0; fails requires recomputed lower > 0");
    Ok(EnclosureSummary {
        enclosure,
        assertion,
        variables: vars.len(),
        split_parameters: split.len(),
        nodes: nodes.len(),
        work: MAX_EXACT_WORK - work.remaining,
        dag_blake3,
    })
}

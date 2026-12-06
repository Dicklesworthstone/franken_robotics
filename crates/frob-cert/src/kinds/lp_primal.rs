//! Independent exact static-stance witness checker (BD-132).
//!
//! This version proves one fixed design under a rectangular two-component load
//! set. It checks all four corner allocations and the explicitly declared
//! adjustable multilinear law. It does not certify a family of geometries,
//! passive or affine controllers, dynamics, optimality, or unlisted constraints.
//! Rationals in the payload are reduced slash strings; every computed value is
//! checked against both the caller's limit and the compiled limit.

use crate::bigint::{ArithError, BigInt};
use crate::json::{JsonValue, parse_canonical, serialize_canonical};
use crate::kinds::registry::{CheckOutcome, CheckVerdict, Checker};
use crate::kinds::rules::RuleId;
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;
use crate::schema::{Bundle, Polarity, RuleRejection};

pub const PAYLOAD_SCHEMA: &str = "frob.cert.payload.lp-primal/1";
pub const DOMAIN_CHART: &str = "fixed stance design";
pub const FRAME: &str = "footprint centre, +z up";
pub const CONVEXITY: &str = "affine-command-constraints-on-load-box";
/// Bounds exact arithmetic work independently of the JSON file-size limit.
pub const MAX_PORTS: usize = 64;
/// Conservative limb-work budget charged before parsing and exact operations.
pub const MAX_EXACT_WORK: usize = 8_000_000;
pub const QUANTIFIERS: &[&str] = &[
    "exists_causal_policy_per_design",
    "forall_admitted_worlds",
    "forall_admitted_executions",
];
pub const PRIMITIVE_EQUATIONS: &[&str] = &[
    "sum f = W",
    "sum x·f = P_x",
    "sum y·f = P_y",
    "force_floor <= f <= capacity",
];

const STATEMENT_KEYS: &[&str] = &[
    "schema",
    "ports_ordered",
    "coordinates_m",
    "capacities_newton",
    "force_floors_newton",
    "weight_newton",
    "load_box",
];

pub(crate) struct LpPrimalChecker;
pub(crate) static CHECKER: LpPrimalChecker = LpPrimalChecker;

impl Checker for LpPrimalChecker {
    fn kind(&self) -> &'static str {
        "lp-primal"
    }

    fn version(&self) -> u32 {
        1
    }

    fn check(&self, payload: &JsonValue) -> CheckVerdict {
        match recompute_stance(payload, &COMPILED_LIMITS) {
            Ok(_) => CheckVerdict::Accept,
            Err(error) => rejected(error).verdict,
        }
    }

    fn check_bundle(&self, bundle: &Bundle, limits: &Limits) -> CheckOutcome {
        match bind_statement(bundle, limits)
            .and_then(|()| recompute_stance(&bundle.proof.payload, limits))
        {
            Ok(values) => CheckOutcome {
                verdict: CheckVerdict::Accept,
                path: "proof.payload".into(),
                recomputed_values: Some(values),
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

fn closed(value: &JsonValue, keys: &[&str], path: &str) -> Result<(), RuleRejection> {
    let entries = value
        .as_obj()
        .ok_or_else(|| RuleRejection::new(RuleId::SchemaFieldType, path, "expected an object"))?;
    for (i, (key, _)) in entries.iter().enumerate() {
        if !keys.contains(&key.as_str()) {
            return Err(RuleRejection::new(
                RuleId::SchemaUnknownField,
                format!("{path}.{key}"),
                "field is outside the fixed-stance profile",
            ));
        }
        if entries[..i].iter().any(|(previous, _)| previous == key) {
            return Err(RuleRejection::new(
                RuleId::JsonDuplicateKey,
                path,
                "duplicate field",
            ));
        }
    }
    Ok(())
}

fn required<'a>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a JsonValue, RuleRejection> {
    value.get(key).ok_or_else(|| {
        RuleRejection::new(RuleId::SchemaMissingField, path, "missing required field")
    })
}

fn array<'a>(value: &'a JsonValue, path: &str) -> Result<&'a [JsonValue], RuleRejection> {
    value
        .as_arr()
        .ok_or_else(|| RuleRejection::new(RuleId::SchemaFieldType, path, "expected an array"))
}

fn strings_equal(value: &JsonValue, expected: &[&str]) -> bool {
    value.as_arr().is_some_and(|items| {
        items.len() == expected.len()
            && items
                .iter()
                .zip(expected)
                .all(|(item, expected)| item.as_str() == Some(*expected))
    })
}

fn bind_statement(bundle: &Bundle, limits: &Limits) -> Result<(), RuleRejection> {
    if bundle.claim.kind != "family-inclusion"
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
            "lp-primal fixed stance requires static inclusion with the causal-policy prefix and no cost, mass or alpha-spending claim",
        ));
    }
    if bundle.domain.chart != DOMAIN_CHART
        || bundle.domain.cell.lo != [Rational::zero()]
        || bundle.domain.cell.hi != [Rational::zero()]
        || bundle.domain.cell.closed.as_deref() != Some(&[(true, true)])
    {
        return Err(RuleRejection::new(
            RuleId::KindOutOfScope,
            "domain",
            "this profile certifies exactly one fixed stance design, indexed by the closed singleton zero",
        ));
    }
    if !bundle.proof.side_conditions.is_empty()
        || !bundle.proof.required_side_conditions.is_empty()
        || !bundle
            .proof
            .primitive_equations
            .iter()
            .map(String::as_str)
            .eq(PRIMITIVE_EQUATIONS.iter().copied())
    {
        return Err(RuleRejection::new(
            RuleId::SideConditionRejected,
            "proof.primitive_equations",
            "expected exactly the fixed-stance balance, moments and complete force-bound relations",
        ));
    }
    if bundle.definitions.units != "SI"
        || bundle.definitions.frame != FRAME
        || !bundle.definitions.clocks.is_empty()
    {
        return Err(RuleRejection::new(
            RuleId::FieldType,
            "definitions",
            "fixed stance uses SI, the footprint-centre +z-up frame and no dynamic clocks",
        ));
    }
    if bundle.assumptions.len() != 1
        || bundle.assumptions[0].id != "authority"
        || bundle.assumptions[0]
            .value
            .as_ref()
            .and_then(JsonValue::as_str)
            != Some("independent-normal-force")
        || bundle.assumptions[0].survives != Polarity::Grow
        || bundle.assumptions[0].blake3.is_some()
        || bundle.assumptions[0].class.is_some()
    {
        return Err(RuleRejection::new(
            RuleId::LpPrimalAuthority,
            "assumptions",
            "only the explicit independent-normal-force authority assumption is admitted",
        ));
    }
    let query = parse_canonical(bundle.query.bytes.as_bytes(), limits).map_err(|error| {
        RuleRejection::new(RuleId::QueryMismatch, "query.bytes", error.to_string())
    })?;
    closed(
        &query,
        &[
            "schema",
            "assumptions",
            "domain",
            "model",
            "policy_class",
            "quantifiers",
            "statement",
            "observation_contract",
        ],
        "query.bytes",
    )?;
    if query.get("schema").and_then(JsonValue::as_str) != Some("frob.mission.query/1")
        || query.get("model").and_then(JsonValue::as_str) != Some(bundle.plant.model.as_str())
    {
        return Err(RuleRejection::new(
            RuleId::QueryMismatch,
            "query.bytes",
            "expected the fixed-stance mission query for plant.model",
        ));
    }
    if !query
        .get("quantifiers")
        .is_some_and(|value| strings_equal(value, QUANTIFIERS))
    {
        return Err(RuleRejection::new(
            RuleId::QueryPrefix,
            "query.bytes.quantifiers",
            "fixed stance admits only the exact declared string quantifier prefix",
        ));
    }
    let assumptions = array(
        required(&query, "assumptions", "query.bytes.assumptions")?,
        "query.bytes.assumptions",
    )?;
    if assumptions.len() != 1 {
        return Err(RuleRejection::new(
            RuleId::LpPrimalAuthority,
            "query.bytes.assumptions",
            "exactly the independent-normal-force authority assumption is required",
        ));
    }
    closed(
        &assumptions[0],
        &["id", "value", "survives"],
        "query.bytes.assumptions[0]",
    )?;
    for (key, expected) in [
        ("id", "authority"),
        ("value", "independent-normal-force"),
        ("survives", "grow"),
    ] {
        if assumptions[0].get(key).and_then(JsonValue::as_str) != Some(expected) {
            return Err(RuleRejection::new(
                RuleId::LpPrimalAuthority,
                format!("query.bytes.assumptions[0].{key}"),
                "query authority assumption does not match the implemented force model",
            ));
        }
    }
    let domain = required(&query, "domain", "query.bytes.domain")?;
    closed(domain, &["chart", "cell"], "query.bytes.domain")?;
    let cell = required(domain, "cell", "query.bytes.domain.cell")?;
    closed(cell, &["lo", "hi", "closed"], "query.bytes.domain.cell")?;
    if domain.get("chart").and_then(JsonValue::as_str) != Some(DOMAIN_CHART)
        || !cell
            .get("lo")
            .is_some_and(|value| strings_equal(value, &["0", "1"]))
        || !cell
            .get("hi")
            .is_some_and(|value| strings_equal(value, &["0", "1"]))
        || !cell
            .get("closed")
            .and_then(JsonValue::as_arr)
            .is_some_and(|ends| ends == [JsonValue::Bool(true), JsonValue::Bool(true)])
    {
        return Err(RuleRejection::new(
            RuleId::KindOutOfScope,
            "query.bytes.domain",
            "query must name the closed singleton zero in the fixed stance design chart",
        ));
    }
    let statement = required(&query, "statement", "query.bytes.statement")?;
    closed(statement, STATEMENT_KEYS, "query.bytes.statement")?;
    // Bind the mathematical inputs before evaluating any witness arithmetic.
    for key in STATEMENT_KEYS {
        let expected = required(statement, key, &format!("query.bytes.statement.{key}"))?;
        let actual = required(&bundle.proof.payload, key, &format!("proof.payload.{key}"))?;
        if serialize_canonical(expected) != serialize_canonical(actual) {
            let rule = if *key == "ports_ordered" {
                RuleId::FieldPortOrder
            } else {
                RuleId::LpPrimalBoundsQuery
            };
            return Err(RuleRejection::new(
                rule,
                format!("proof.payload.{key}"),
                "payload mathematical input differs from the query",
            ));
        }
    }
    let ports = required(
        &bundle.proof.payload,
        "ports_ordered",
        "proof.payload.ports_ordered",
    )?;
    if !ports.as_arr().is_some_and(|items| {
        items.len() == bundle.definitions.ports_ordered.len()
            && items
                .iter()
                .zip(&bundle.definitions.ports_ordered)
                .all(|(item, name)| item.as_str() == Some(name.as_str()))
    }) {
        return Err(RuleRejection::new(
            RuleId::FieldPortOrder,
            "proof.payload.ports_ordered",
            "force ports differ from definitions.ports_ordered",
        ));
    }
    let policy = required(&query, "policy_class", "query.bytes.policy_class")?;
    closed(
        policy,
        &["authority", "kind", "law", "randomization"],
        "query.bytes.policy_class",
    )?;
    if policy.get("authority").and_then(JsonValue::as_str) != Some("independent-normal-force")
        || bundle.proof.payload.get("authority") != policy.get("authority")
    {
        return Err(RuleRejection::new(
            RuleId::LpPrimalAuthority,
            "proof.payload.authority",
            "payload and query must declare independent normal-force authority",
        ));
    }
    if policy.get("kind").and_then(JsonValue::as_str) != Some("causal")
        || policy.get("randomization").and_then(JsonValue::as_str) != Some("none")
        || policy.get("law").and_then(JsonValue::as_str) != Some("adjustable")
        || policy.get("law") != bundle.proof.payload.get("law_class")
    {
        return Err(RuleRejection::new(
            RuleId::LawClassKind,
            "query.bytes.policy_class",
            "only a deterministic causal adjustable law is admitted",
        ));
    }
    let observation = required(
        &query,
        "observation_contract",
        "query.bytes.observation_contract",
    )?;
    closed(
        observation,
        &["clock", "observed_before_decision"],
        "query.bytes.observation_contract",
    )?;
    if observation.get("clock").and_then(JsonValue::as_str) != Some("static")
        || !observation
            .get("observed_before_decision")
            .is_some_and(|v| strings_equal(v, &["P_x", "P_y"]))
        || observation.get("observed_before_decision")
            != bundle.proof.payload.get("observed_before_decision")
    {
        return Err(RuleRejection::new(
            RuleId::LawArgumentsArrive,
            "query.bytes.observation_contract",
            "both load moments must be observed before the static allocation decision",
        ));
    }
    Ok(())
}

fn arithmetic(error: ArithError, path: &str) -> RuleRejection {
    RuleRejection::new(
        RuleId::parse(error.rule()).unwrap_or(RuleId::NumRationalForm),
        path,
        error.to_string(),
    )
}

fn checked(
    value: Result<Rational, ArithError>,
    limits: &Limits,
    path: &str,
) -> Result<Rational, RuleRejection> {
    let value = value.map_err(|error| arithmetic(error, path))?;
    let bits = limits.max_bigint_bits.min(COMPILED_LIMITS.max_bigint_bits);
    value
        .num()
        .check_limit(bits)
        .map_err(|error| arithmetic(error, path))?;
    value
        .den()
        .check_limit(bits)
        .map_err(|error| arithmetic(error, path))?;
    Ok(value)
}

struct Budget<'a> {
    limits: &'a Limits,
    entries: usize,
    remaining_work: usize,
}

impl Budget<'_> {
    fn charge(&mut self, words: usize, path: &str) -> Result<(), RuleRejection> {
        let words = words.max(1);
        let cost = words
            .saturating_mul(words)
            .saturating_mul(words)
            .saturating_mul(16);
        self.remaining_work = self.remaining_work.checked_sub(cost).ok_or_else(|| {
            RuleRejection::new(
                RuleId::LimitsExceeded,
                path,
                "lp-primal exact arithmetic work budget exceeded",
            )
        })?;
        Ok(())
    }

    fn operands(&mut self, a: &Rational, b: &Rational, path: &str) -> Result<(), RuleRejection> {
        let a_bits = a.num().bit_len().max(a.den().bit_len());
        let b_bits = b.num().bit_len().max(b.den().bit_len());
        self.charge(a_bits.saturating_add(b_bits).div_ceil(32), path)
    }

    fn add(&mut self, a: &Rational, b: &Rational, path: &str) -> Result<Rational, RuleRejection> {
        self.operands(a, b, path)?;
        let bits = self
            .limits
            .max_bigint_bits
            .min(COMPILED_LIMITS.max_bigint_bits);
        // Limit the intermediate numerator before reduction as well as the
        // final result. Reduction must not conceal an oversized arithmetic step.
        let compute = || -> Result<Rational, ArithError> {
            let gcd = a.den().gcd(b.den())?;
            let (a_den, _) = a.den().div_rem_trunc(&gcd)?;
            let (b_den, _) = b.den().div_rem_trunc(&gcd)?;
            let left = a.num().mul_with_limit(&b_den, bits)?;
            let right = b.num().mul_with_limit(&a_den, bits)?;
            let numerator = left.add_with_limit(&right, bits)?;
            let denominator = a_den.mul_with_limit(b.den(), bits)?;
            Rational::new(numerator, denominator)
        };
        checked(compute(), self.limits, path)
    }

    fn sub(&mut self, a: &Rational, b: &Rational, path: &str) -> Result<Rational, RuleRejection> {
        self.add(a, &b.negate(), path)
    }

    fn mul(&mut self, a: &Rational, b: &Rational, path: &str) -> Result<Rational, RuleRejection> {
        self.operands(a, b, path)?;
        let bits = self
            .limits
            .max_bigint_bits
            .min(COMPILED_LIMITS.max_bigint_bits);
        let compute = || -> Result<Rational, ArithError> {
            let left_gcd = a.num().gcd(b.den())?;
            let right_gcd = b.num().gcd(a.den())?;
            let (a_num, _) = a.num().div_rem_trunc(&left_gcd)?;
            let (b_den, _) = b.den().div_rem_trunc(&left_gcd)?;
            let (b_num, _) = b.num().div_rem_trunc(&right_gcd)?;
            let (a_den, _) = a.den().div_rem_trunc(&right_gcd)?;
            Rational::new(
                a_num.mul_with_limit(&b_num, bits)?,
                a_den.mul_with_limit(&b_den, bits)?,
            )
        };
        checked(compute(), self.limits, path)
    }

    fn rational(&mut self, value: &JsonValue, path: &str) -> Result<Rational, RuleRejection> {
        self.entries = self.entries.checked_add(1).ok_or_else(|| {
            RuleRejection::new(RuleId::LimitsExceeded, path, "entry count overflow")
        })?;
        if self.entries
            > self
                .limits
                .max_numeric_entries
                .min(COMPILED_LIMITS.max_numeric_entries)
        {
            return Err(RuleRejection::new(
                RuleId::LimitsExceeded,
                path,
                "too many rational entries",
            ));
        }
        // Refuse oversized decimal text before arbitrary-precision parsing.
        let bits = self
            .limits
            .max_bigint_bits
            .min(COMPILED_LIMITS.max_bigint_bits);
        let decimal_digits = bits.saturating_mul(30_103) / 100_000 + 2;
        if value
            .as_str()
            .is_some_and(|s| s.len() > decimal_digits.saturating_mul(2) + 2)
        {
            return Err(RuleRejection::new(
                RuleId::LimitsExceeded,
                path,
                "rational text exceeds the integer-bit budget",
            ));
        }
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
            BigInt::parse_strict_with_limit(text, bits).map_err(|error| match error {
                ArithError::LimitsExceeded { .. } => arithmetic(error, path),
                _ => RuleRejection::new(RuleId::NumRationalForm, path, error.to_string()),
            })
        };
        let numerator = parse_integer(numerator)?;
        let denominator = parse_integer(denominator)?;
        if !denominator.is_positive()
            || (fractional && denominator.is_one())
            || !numerator
                .gcd(&denominator)
                .map_err(|error| arithmetic(error, path))?
                .is_one()
        {
            return Err(RuleRejection::new(
                RuleId::NumRationalForm,
                path,
                "rational must be reduced with a positive denominator, and whole numbers must omit /1",
            ));
        }
        checked(Rational::new(numerator, denominator), self.limits, path)
    }

    fn vector(
        &mut self,
        value: &JsonValue,
        size: usize,
        path: &str,
    ) -> Result<Vec<Rational>, RuleRejection> {
        let entries = array(value, path)?;
        if entries.len() != size {
            return Err(RuleRejection::new(
                RuleId::FieldType,
                path,
                format!("expected {size} rational coordinates"),
            ));
        }
        entries
            .iter()
            .enumerate()
            .map(|(i, value)| self.rational(value, &format!("{path}[{i}]")))
            .collect()
    }

    fn typed_vector(
        &mut self,
        value: &JsonValue,
        quantity: &str,
        size: usize,
        path: &str,
    ) -> Result<Vec<Rational>, RuleRejection> {
        closed(
            value,
            &["frame", "origin", "quantity", "sign", "unit", "value"],
            path,
        )?;
        for (key, expected) in [
            ("frame", FRAME),
            ("origin", "footprint centre"),
            ("quantity", quantity),
            ("sign", "+z up right-hand"),
            ("unit", "N*m"),
        ] {
            if value.get(key).and_then(JsonValue::as_str) != Some(expected) {
                return Err(RuleRejection::new(
                    RuleId::FieldType,
                    format!("{path}.{key}"),
                    format!("expected {expected:?}"),
                ));
            }
        }
        self.vector(
            required(value, "value", &format!("{path}.value"))?,
            size,
            &format!("{path}.value"),
        )
    }
}

/// Check all four vertices of one fixed stance and report the recomputed values.
///
/// The law uses the convex weights of the two-dimensional load rectangle. Every
/// balance equation is affine in forces and load, and the closed force bounds are
/// convex, so their validity at all four corners establishes the entire load box.
pub fn recompute_stance(payload: &JsonValue, limits: &Limits) -> Result<JsonValue, RuleRejection> {
    closed(
        payload,
        &[
            "schema",
            "ports_ordered",
            "coordinates_m",
            "capacities_newton",
            "force_floors_newton",
            "weight_newton",
            "load_box",
            "authority",
            "law_class",
            "observed_before_decision",
            "law",
            "vertices",
        ],
        "proof.payload",
    )?;
    if payload.get("schema").and_then(JsonValue::as_str) != Some(PAYLOAD_SCHEMA) {
        return Err(RuleRejection::new(
            RuleId::SchemaUnknown,
            "proof.payload.schema",
            "expected the lp-primal v1 payload schema",
        ));
    }
    let ports = array(
        required(payload, "ports_ordered", "proof.payload.ports_ordered")?,
        "proof.payload.ports_ordered",
    )?;
    let n = ports.len();
    if n == 0 || n > MAX_PORTS {
        return Err(RuleRejection::new(
            RuleId::LimitsExceeded,
            "proof.payload.ports_ordered",
            "fixed stance requires one to 64 ports",
        ));
    }
    for (i, port) in ports.iter().enumerate() {
        let name = port.as_str().ok_or_else(|| {
            RuleRejection::new(
                RuleId::FieldPortOrder,
                "proof.payload.ports_ordered",
                "port names must be strings",
            )
        })?;
        if name.trim().is_empty()
            || name.len() > 256
            || ports[..i].iter().any(|other| other.as_str() == Some(name))
        {
            return Err(RuleRejection::new(
                RuleId::FieldPortOrder,
                format!("proof.payload.ports_ordered[{i}]"),
                "port names must be unique, nonempty and at most 256 bytes",
            ));
        }
    }
    if payload.get("authority").and_then(JsonValue::as_str) != Some("independent-normal-force") {
        return Err(RuleRejection::new(
            RuleId::LpPrimalAuthority,
            "proof.payload.authority",
            "only independent normal forces are admitted",
        ));
    }
    let law = payload.get("law").ok_or_else(|| {
        RuleRejection::new(
            RuleId::LawPresent,
            "proof.payload.law",
            "a load-box inclusion requires an explicit law",
        )
    })?;
    closed(
        law,
        &["kind", "arguments", "box", "convexity"],
        "proof.payload.law",
    )?;
    if payload.get("law_class").and_then(JsonValue::as_str) != Some("adjustable")
        || law.get("kind").and_then(JsonValue::as_str) != Some("multilinear-vertex")
    {
        return Err(RuleRejection::new(
            RuleId::LawClassKind,
            "proof.payload.law",
            "only adjustable multilinear-vertex laws are implemented",
        ));
    }
    if !law
        .get("arguments")
        .is_some_and(|v| strings_equal(v, &["P_x", "P_y"]))
        || !payload
            .get("observed_before_decision")
            .is_some_and(|v| strings_equal(v, &["P_x", "P_y"]))
    {
        return Err(RuleRejection::new(
            RuleId::LawArgumentsArrive,
            "proof.payload.law.arguments",
            "the law must use exactly the two observed load moments",
        ));
    }
    if law.get("convexity").and_then(JsonValue::as_str) != Some(CONVEXITY) {
        return Err(RuleRejection::new(
            RuleId::LawConvexityNamed,
            "proof.payload.law.convexity",
            "the affine-constraint convexity argument must be named",
        ));
    }
    let load_box = required(payload, "load_box", "proof.payload.load_box")?;
    closed(load_box, &["P_x", "P_y"], "proof.payload.load_box")?;
    if law.get("box").map(serialize_canonical) != Some(serialize_canonical(load_box)) {
        return Err(RuleRejection::new(
            RuleId::LawMultilinear,
            "proof.payload.law.box",
            "law box must equal the declared load hull",
        ));
    }
    let mut budget = Budget {
        limits,
        entries: 0,
        remaining_work: MAX_EXACT_WORK,
    };
    let px = budget.vector(
        required(load_box, "P_x", "proof.payload.load_box.P_x")?,
        2,
        "proof.payload.load_box.P_x",
    )?;
    let py = budget.vector(
        required(load_box, "P_y", "proof.payload.load_box.P_y")?,
        2,
        "proof.payload.load_box.P_y",
    )?;
    // The law repeats its domain explicitly; its four rational entries still
    // count toward the payload budget even though equality was checked above.
    let law_box = required(law, "box", "proof.payload.law.box")?;
    for name in ["P_x", "P_y"] {
        let path = format!("proof.payload.law.box.{name}");
        let _ = budget.vector(required(law_box, name, &path)?, 2, &path)?;
    }
    for (name, ends) in [("P_x", &px), ("P_y", &py)] {
        if !budget
            .sub(&ends[1], &ends[0], "proof.payload.load_box")?
            .is_positive()
        {
            return Err(RuleRejection::new(
                RuleId::LawMultilinear,
                format!("proof.payload.load_box.{name}"),
                "each load range must have positive width",
            ));
        }
    }
    let coords = array(
        required(payload, "coordinates_m", "proof.payload.coordinates_m")?,
        "proof.payload.coordinates_m",
    )?;
    if coords.len() != n {
        return Err(RuleRejection::new(
            RuleId::FieldPortOrder,
            "proof.payload.coordinates_m",
            "coordinate count differs from port count",
        ));
    }
    let coordinates = coords
        .iter()
        .enumerate()
        .map(|(i, value)| budget.vector(value, 2, &format!("proof.payload.coordinates_m[{i}]")))
        .collect::<Result<Vec<_>, _>>()?;
    let capacities = budget.vector(
        required(
            payload,
            "capacities_newton",
            "proof.payload.capacities_newton",
        )?,
        n,
        "proof.payload.capacities_newton",
    )?;
    let floors = budget.vector(
        required(
            payload,
            "force_floors_newton",
            "proof.payload.force_floors_newton",
        )?,
        n,
        "proof.payload.force_floors_newton",
    )?;
    for i in 0..n {
        if floors[i].is_negative()
            || budget
                .sub(
                    &capacities[i],
                    &floors[i],
                    "proof.payload.force_floors_newton",
                )?
                .is_negative()
        {
            return Err(RuleRejection::new(
                RuleId::LpPrimalForceBounds,
                format!("proof.payload.force_floors_newton[{i}]"),
                "require 0 <= force floor <= capacity",
            ));
        }
    }
    let weight = budget.rational(
        required(payload, "weight_newton", "proof.payload.weight_newton")?,
        "proof.payload.weight_newton",
    )?;
    if !weight.is_positive() {
        return Err(RuleRejection::new(
            RuleId::LpPrimalBalance,
            "proof.payload.weight_newton",
            "weight must be strictly positive",
        ));
    }
    let vertices = array(
        required(payload, "vertices", "proof.payload.vertices")?,
        "proof.payload.vertices",
    )?;
    if vertices.len() != 4 {
        return Err(RuleRejection::new(
            RuleId::LawMultilinear,
            "proof.payload.vertices",
            "exactly four distinct load-box vertices are required",
        ));
    }
    let mut seen = [false; 4];
    let mut values = Vec::with_capacity(4);
    for (index, vertex) in vertices.iter().enumerate() {
        let path = format!("proof.payload.vertices[{index}]");
        closed(vertex, &["first_moment", "forces_newton", "torque"], &path)?;
        let moment = budget.typed_vector(
            required(vertex, "first_moment", &format!("{path}.first_moment"))?,
            "first-moment",
            2,
            &format!("{path}.first_moment"),
        )?;
        let x = px.iter().position(|end| end == &moment[0]);
        let y = py.iter().position(|end| end == &moment[1]);
        let corner = match (x, y) {
            (Some(x), Some(y)) => 2 * x + y,
            _ => {
                return Err(RuleRejection::new(
                    RuleId::LawMultilinear,
                    format!("{path}.first_moment"),
                    "load is not a corner of the declared rectangle",
                ));
            }
        };
        if seen[corner] {
            return Err(RuleRejection::new(
                RuleId::LawMultilinear,
                format!("{path}.first_moment"),
                "duplicate corner leaves part of the load hull unproved",
            ));
        }
        seen[corner] = true;
        let torque = budget.typed_vector(
            required(vertex, "torque", &format!("{path}.torque"))?,
            "torque",
            3,
            &format!("{path}.torque"),
        )?;
        let support_torque = [moment[1].clone(), moment[0].negate(), Rational::zero()];
        if torque.as_slice() != support_torque.as_slice() {
            return Err(RuleRejection::new(
                RuleId::FieldType,
                format!("{path}.torque"),
                "support torque must equal (P_y, -P_x, 0), not the first-moment pair",
            ));
        }
        let forces = budget.vector(
            required(vertex, "forces_newton", &format!("{path}.forces_newton"))?,
            n,
            &format!("{path}.forces_newton"),
        )?;
        let mut sums = [Rational::zero(), Rational::zero(), Rational::zero()];
        for i in 0..n {
            let force_path = format!("{path}.forces_newton[{i}]");
            if budget
                .sub(&forces[i], &floors[i], &force_path)?
                .is_negative()
                || budget
                    .sub(&capacities[i], &forces[i], &force_path)?
                    .is_negative()
            {
                return Err(RuleRejection::new(
                    RuleId::LpPrimalForceBounds,
                    force_path,
                    "force lies outside its declared floor and capacity",
                ));
            }
            sums[0] = budget.add(&sums[0], &forces[i], &path)?;
            for axis in 0..2 {
                let contribution = budget.mul(&coordinates[i][axis], &forces[i], &path)?;
                sums[axis + 1] = budget.add(&sums[axis + 1], &contribution, &path)?;
            }
        }
        for (actual, expected, rule) in [
            (&sums[0], &weight, RuleId::LpPrimalBalance),
            (&sums[1], &moment[0], RuleId::LpPrimalMomentX),
            (&sums[2], &moment[1], RuleId::LpPrimalMomentY),
        ] {
            if actual != expected {
                return Err(RuleRejection::new(
                    rule,
                    &path,
                    format!("recomputed {actual}, expected {expected}"),
                ));
            }
        }
        values.push(JsonValue::Obj(vec![
            (
                "sum_force_newton".into(),
                JsonValue::Str(sums[0].to_slash_string()),
            ),
            (
                "first_moment_x_newton_meter".into(),
                JsonValue::Str(sums[1].to_slash_string()),
            ),
            (
                "first_moment_y_newton_meter".into(),
                JsonValue::Str(sums[2].to_slash_string()),
            ),
            (
                "support_torque_newton_meter".into(),
                JsonValue::Arr(
                    support_torque
                        .iter()
                        .map(|value| JsonValue::Str(value.to_slash_string()))
                        .collect(),
                ),
            ),
        ]));
    }
    Ok(JsonValue::Obj(vec![(
        "vertices".into(),
        JsonValue::Arr(values),
    )]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intermediate_integer_limit_is_checked_before_rational_reduction() {
        let limits = Limits {
            max_bigint_bits: 4,
            ..COMPILED_LIMITS
        };
        let mut budget = Budget {
            limits: &limits,
            entries: 0,
            remaining_work: MAX_EXACT_WORK,
        };
        let value = Rational::from_i64_pair(9, 10).unwrap();
        // The reduced sum 9/5 fits in four bits, but the addition first forms
        // 18/10. That intermediate numerator exceeds the caller's bound.
        assert_eq!(
            value.add(&value).unwrap(),
            Rational::from_i64_pair(9, 5).unwrap()
        );
        assert_eq!(
            budget.add(&value, &value, "test").unwrap_err().rule,
            RuleId::LimitsExceeded
        );
    }
}

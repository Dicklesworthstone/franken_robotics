//! Independent, bounded polynomial identity checking over exact rationals (BD-027).
//!
//! The plain profile checks unconditional equality. T-11 selects a separate
//! closed payload for screw brackets. Neither accepts relations or cofactors.

mod herve;

use std::collections::BTreeMap;

use crate::bigint::ArithError;
use crate::json::{JsonValue, parse_canonical, serialize_canonical};
use crate::kinds::registry::{CheckOutcome, CheckVerdict, Checker};
use crate::kinds::rules::RuleId;
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;
use crate::schema::{Bundle, RuleRejection};

pub const PAYLOAD_SCHEMA: &str = "frob.cert.payload.poly-identity/1";
pub const PRIMITIVE_EQUATION: &str = "lhs = rhs over Q";
pub const MAX_VARIABLES: usize = 64;
pub const MAX_NODES: usize = 4096;
pub const MAX_EDGES: usize = 16_384;
pub const MAX_DEGREE: u32 = 256;
pub const MAX_TERMS: usize = 16_384;
pub const MAX_STORED_TERMS: usize = 65_536;
pub const MAX_WORK: usize = 1_000_000;

type Polynomial = BTreeMap<Vec<u16>, Rational>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentitySummary {
    pub variables: usize,
    pub normal_form_terms: usize,
    pub work: usize,
}

pub(crate) struct PolyIdentityChecker;
pub(crate) static CHECKER: PolyIdentityChecker = PolyIdentityChecker;

impl Checker for PolyIdentityChecker {
    fn kind(&self) -> &'static str {
        "poly-identity"
    }
    fn version(&self) -> u32 {
        1
    }

    fn check(&self, payload: &JsonValue) -> CheckVerdict {
        if herve::selected(payload) {
            return match herve::verify(payload, &COMPILED_LIMITS) {
                Ok(_) => CheckVerdict::Accept,
                Err(error) => rejected(error).verdict,
            };
        }
        match verify_identity(payload, &COMPILED_LIMITS) {
            Ok(_) => CheckVerdict::Accept,
            Err(error) => rejected(error).verdict,
        }
    }

    fn check_bundle(&self, bundle: &Bundle, limits: &Limits) -> CheckOutcome {
        if let Err(error) = bind_statement(bundle, limits) {
            return rejected(error);
        }
        if herve::selected(&bundle.proof.payload) {
            return match herve::verify(&bundle.proof.payload, limits) {
                Ok(values) => CheckOutcome {
                    verdict: CheckVerdict::Accept,
                    path: "proof.payload".to_string(),
                    recomputed_values: Some(values),
                },
                Err(error) => rejected(error),
            };
        }
        match verify_identity(&bundle.proof.payload, limits) {
            Ok(summary) => CheckOutcome {
                verdict: CheckVerdict::Accept,
                path: "proof.payload".to_string(),
                recomputed_values: Some(JsonValue::Obj(vec![
                    (
                        "normal_form_terms".to_string(),
                        JsonValue::Int(summary.normal_form_terms as i64),
                    ),
                    ("residual_terms".to_string(), JsonValue::Int(0)),
                    (
                        "variables".to_string(),
                        JsonValue::Int(summary.variables as i64),
                    ),
                    ("work".to_string(), JsonValue::Int(summary.work as i64)),
                ])),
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
    RuleRejection::new(RuleId::PolyIdentityCheckFailed, path, message)
}

fn limit(path: &str, message: &str) -> RuleRejection {
    RuleRejection::new(RuleId::LimitsExceeded, path, message)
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
                "field is outside the plain polynomial identity profile",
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
        RuleRejection::new(RuleId::SchemaMissingField, path, format!("missing {key}"))
    })
}

fn bind_statement(bundle: &Bundle, limits: &Limits) -> Result<(), RuleRejection> {
    if bundle.claim.kind != "kernel-identity"
        || !bundle.claim.quantifiers.is_empty()
        || bundle.claim.horizon != "none"
        || bundle.claim.cost_bounds.is_some()
        || bundle.claim.unresolved_mass.is_some()
        || !bundle.assumptions.is_empty()
        || !bundle.lineage.alpha_spend.is_empty()
        || !bundle.proof.side_conditions.is_empty()
        || !bundle.proof.required_side_conditions.is_empty()
    {
        return Err(RuleRejection::new(
            RuleId::KindOutOfScope,
            "claim",
            "poly-identity v1 supports unconditional kernel-identity with horizon 'none' only",
        ));
    }
    if bundle.proof.primitive_equations.len() != 1
        || bundle.proof.primitive_equations[0] != PRIMITIVE_EQUATION
    {
        return Err(RuleRejection::new(
            RuleId::SideConditionRejected,
            "proof.primitive_equations",
            "expected the single primitive equation 'lhs = rhs over Q'",
        ));
    }
    let query = parse_canonical(bundle.query.bytes.as_bytes(), limits).map_err(|error| {
        RuleRejection::new(RuleId::QueryMismatch, "query.bytes", error.to_string())
    })?;
    closed(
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
    if query.get("schema").and_then(JsonValue::as_str) != Some("frob.kernel.query/1")
        || query.get("model").and_then(JsonValue::as_str) != Some(bundle.plant.model.as_str())
    {
        return Err(RuleRejection::new(
            RuleId::QueryMismatch,
            "query.bytes",
            "expected a frob.kernel.query/1 statement for the declared plant.model",
        ));
    }
    let statement = required(&query, "statement", "query.bytes.statement")?;
    if herve::selected(&bundle.proof.payload) {
        return herve::bind(statement, &bundle.proof.payload);
    }
    closed(
        statement,
        &["schema", "variables", "lhs", "rhs"],
        "query.bytes.statement",
    )?;
    if statement.get("schema").and_then(JsonValue::as_str) != Some(PAYLOAD_SCHEMA) {
        return Err(RuleRejection::new(
            RuleId::QueryMismatch,
            "query.bytes.statement.schema",
            "expected the poly-identity payload schema",
        ));
    }
    for key in ["variables", "lhs", "rhs"] {
        let value = required(&bundle.proof.payload, key, &format!("proof.payload.{key}"))?;
        let stated = required(statement, key, &format!("query.bytes.statement.{key}"))?;
        if serialize_canonical(value) != serialize_canonical(stated) {
            return Err(RuleRejection::new(
                RuleId::QueryMismatch,
                format!("proof.payload.{key}"),
                "expression does not match the complete embedded polynomial statement",
            ));
        }
    }
    Ok(())
}

enum Node {
    Constant(Rational),
    Variable(usize),
    Sum(Vec<usize>),
    Product(Vec<usize>),
    Negate(usize),
    Power(usize, u32),
}

struct Dag {
    nodes: Vec<Node>,
    root: usize,
}

struct Budget<'a> {
    limits: &'a Limits,
    nodes: usize,
    edges: usize,
    input_numbers: usize,
    stored_terms: usize,
    work: usize,
    work_limit: usize,
}

/// Work units scale with the larger numerator/denominator length in 64-bit words.
fn coefficient_words(value: &Rational) -> usize {
    value
        .num()
        .bit_len()
        .max(value.den().bit_len())
        .div_ceil(64)
        .max(1)
}

fn copy_work(poly: &Polynomial) -> usize {
    // At most MAX_TERMS bounded coefficients, so this sum cannot overflow.
    poly.values().map(coefficient_words).sum::<usize>() + 1
}

impl<'a> Budget<'a> {
    fn new(limits: &'a Limits, work_limit: usize) -> Self {
        Self {
            limits,
            nodes: 0,
            edges: 0,
            input_numbers: 0,
            stored_terms: 0,
            work: 0,
            work_limit: work_limit.min(MAX_WORK),
        }
    }

    fn charge(&mut self, amount: usize, path: &str) -> Result<(), RuleRejection> {
        if amount > self.work_limit.saturating_sub(self.work) {
            return Err(limit(path, "polynomial arithmetic work budget exhausted"));
        }
        self.work += amount;
        Ok(())
    }

    fn number(&mut self, path: &str) -> Result<(), RuleRejection> {
        self.input_numbers += 1;
        if self.input_numbers
            > self
                .limits
                .max_numeric_entries
                .min(COMPILED_LIMITS.max_numeric_entries)
        {
            return Err(limit(path, "polynomial numeric-entry limit exceeded"));
        }
        Ok(())
    }

    fn coefficient(
        &self,
        value: Result<Rational, ArithError>,
        path: &str,
    ) -> Result<Rational, RuleRejection> {
        let convert = |error: ArithError| {
            RuleRejection::new(
                RuleId::parse(error.rule()).unwrap_or(RuleId::NumRationalForm),
                path,
                error.to_string(),
            )
        };
        let value = value.map_err(convert)?;
        let bits = self
            .limits
            .max_bigint_bits
            .min(COMPILED_LIMITS.max_bigint_bits);
        value.num().check_limit(bits).map_err(convert)?;
        value.den().check_limit(bits).map_err(convert)?;
        Ok(value)
    }

    fn literal(&mut self, value: &JsonValue, path: &str) -> Result<Rational, RuleRejection> {
        // Charge before parsing/gcd, using four bits per decimal digit as an upper estimate.
        let digits = value
            .as_str()
            .map_or(1, |text| text.split('/').map(str::len).max().unwrap_or(1));
        let words = digits.saturating_mul(4).div_ceil(64).max(1);
        let work = words
            .checked_mul(words)
            .ok_or_else(|| limit(path, "constant parsing work overflow"))?;
        self.charge(work, path)?;
        self.coefficient(value.parse_rational_slash(), path)
    }

    fn arithmetic_surcharge(
        &mut self,
        left: &Rational,
        right: &Rational,
        path: &str,
    ) -> Result<(), RuleRejection> {
        let words = coefficient_words(left).max(coefficient_words(right));
        // The base visit/pair charge already paid one unit for this operation.
        self.charge(words * words - 1, path)
    }
}

fn index(value: &JsonValue, upper: usize, path: &str) -> Result<usize, RuleRejection> {
    let number = value
        .as_i64()
        .ok_or_else(|| fail(path, "node index must be an integer"))?;
    let number =
        usize::try_from(number).map_err(|_| fail(path, "node index must be nonnegative"))?;
    if number >= upper {
        return Err(fail(
            path,
            "node index is out of bounds or does not precede its parent",
        ));
    }
    Ok(number)
}

fn child(
    value: &JsonValue,
    parent: usize,
    budget: &mut Budget<'_>,
    path: &str,
) -> Result<usize, RuleRejection> {
    budget.edges += 1;
    if budget.edges > MAX_EDGES {
        return Err(limit(path, "polynomial edge limit exceeded"));
    }
    budget.number(path)?;
    budget.charge(1, path)?;
    index(value, parent, path)
}

fn parse_dag(
    value: &JsonValue,
    variables: &BTreeMap<&str, usize>,
    budget: &mut Budget<'_>,
    path: &str,
) -> Result<Dag, RuleRejection> {
    closed(value, &["nodes", "root"], path)?;
    let nodes = required(value, "nodes", path)?
        .as_arr()
        .ok_or_else(|| fail(path, "nodes must be an array"))?;
    if nodes.is_empty() {
        return Err(fail(path, "expression DAG must be nonempty"));
    }
    if nodes.len() > MAX_NODES.saturating_sub(budget.nodes) {
        return Err(limit(path, "polynomial node limit exceeded"));
    }
    budget.nodes += nodes.len();
    budget.number(path)?;
    let root = index(required(value, "root", path)?, nodes.len(), path)?;
    let mut parsed = Vec::with_capacity(nodes.len());
    // Validate every node, including nodes not reachable from the selected root.
    for (i, value) in nodes.iter().enumerate() {
        let node_path = format!("{path}.nodes[{i}]");
        let path = node_path.as_str();
        budget.charge(1, path)?;
        let op = required(value, "op", path)?
            .as_str()
            .ok_or_else(|| fail(path, "op must be a string"))?;
        let node = match op {
            "const" => {
                closed(value, &["op", "value"], path)?;
                budget.number(path)?;
                Node::Constant(budget.literal(required(value, "value", path)?, path)?)
            }
            "var" => {
                closed(value, &["op", "name"], path)?;
                let name = required(value, "name", path)?
                    .as_str()
                    .ok_or_else(|| fail(path, "variable name must be a string"))?;
                Node::Variable(*variables.get(name).ok_or_else(|| {
                    fail(path, "variable is absent from the declared variable list")
                })?)
            }
            "sum" | "product" => {
                closed(value, &["op", "args"], path)?;
                let args = required(value, "args", path)?
                    .as_arr()
                    .ok_or_else(|| fail(path, "args must be an array"))?;
                if args.is_empty() {
                    return Err(fail(path, "sum and product require at least one argument"));
                }
                if args.len() > MAX_EDGES.saturating_sub(budget.edges) {
                    return Err(limit(path, "polynomial edge limit exceeded"));
                }
                let children = args
                    .iter()
                    .map(|arg| child(arg, i, budget, path))
                    .collect::<Result<Vec<_>, _>>()?;
                if op == "sum" {
                    Node::Sum(children)
                } else {
                    Node::Product(children)
                }
            }
            "neg" => {
                closed(value, &["op", "arg"], path)?;
                Node::Negate(child(required(value, "arg", path)?, i, budget, path)?)
            }
            "pow" => {
                closed(value, &["op", "arg", "exponent"], path)?;
                let arg = child(required(value, "arg", path)?, i, budget, path)?;
                budget.number(path)?;
                let exponent = required(value, "exponent", path)?
                    .as_i64()
                    .ok_or_else(|| fail(path, "exponent must be a nonnegative integer"))?;
                let exponent = u32::try_from(exponent)
                    .map_err(|_| fail(path, "exponent must be a nonnegative 32-bit integer"))?;
                if exponent > MAX_DEGREE {
                    return Err(limit(path, "polynomial exponent limit exceeded"));
                }
                Node::Power(arg, exponent)
            }
            _ => return Err(fail(path, "unsupported polynomial operation")),
        };
        parsed.push(node);
    }
    Ok(Dag {
        nodes: parsed,
        root,
    })
}

fn insert(
    poly: &mut Polynomial,
    powers: Vec<u16>,
    coefficient: Rational,
    path: &str,
) -> Result<(), RuleRejection> {
    if coefficient.is_zero() {
        poly.remove(&powers);
    } else {
        if !poly.contains_key(&powers) && poly.len() >= MAX_TERMS {
            return Err(limit(path, "polynomial normal-form term limit exceeded"));
        }
        poly.insert(powers, coefficient);
    }
    Ok(())
}

fn copy(
    poly: &Polynomial,
    budget: &mut Budget<'_>,
    path: &str,
) -> Result<Polynomial, RuleRejection> {
    budget.charge(copy_work(poly), path)?;
    Ok(poly.clone())
}

fn add(
    left: &Polynomial,
    right: &Polynomial,
    budget: &mut Budget<'_>,
    path: &str,
) -> Result<Polynomial, RuleRejection> {
    budget.charge(copy_work(left) + copy_work(right), path)?;
    let mut result = left.clone();
    for (powers, coefficient) in right {
        let value = match result.get(powers) {
            Some(previous) => {
                budget.arithmetic_surcharge(previous, coefficient, path)?;
                budget.coefficient(previous.add(coefficient), path)?
            }
            None => coefficient.clone(),
        };
        insert(&mut result, powers.clone(), value, path)?;
    }
    Ok(result)
}

fn multiply(
    left: &Polynomial,
    right: &Polynomial,
    budget: &mut Budget<'_>,
    path: &str,
) -> Result<Polynomial, RuleRejection> {
    // Charge before any pair work, including pairs that later cancel. The +1
    // also charges empty/zero products instead of permitting a free-work shortcut.
    let pairs = left
        .len()
        .checked_mul(right.len())
        .and_then(|n| n.checked_mul(2))
        .and_then(|n| n.checked_add(1))
        .ok_or_else(|| limit(path, "polynomial multiplication work overflow"))?;
    budget.charge(pairs, path)?;
    let mut result = Polynomial::new();
    for (a, x) in left {
        for (b, y) in right {
            let mut degree = 0_u32;
            let mut powers = Vec::with_capacity(a.len());
            for (&a, &b) in a.iter().zip(b) {
                let power = u32::from(a) + u32::from(b);
                degree += power;
                if degree > MAX_DEGREE {
                    return Err(limit(path, "polynomial total degree limit exceeded"));
                }
                powers.push(power as u16);
            }
            budget.arithmetic_surcharge(x, y, path)?;
            let mut coefficient = budget.coefficient(x.mul(y), path)?;
            if let Some(previous) = result.get(&powers) {
                budget.arithmetic_surcharge(previous, &coefficient, path)?;
                coefficient = budget.coefficient(previous.add(&coefficient), path)?;
            }
            insert(&mut result, powers, coefficient, path)?;
        }
    }
    Ok(result)
}

fn one(variables: usize, budget: &Budget<'_>, path: &str) -> Result<Polynomial, RuleRejection> {
    Ok(BTreeMap::from([(
        vec![0; variables],
        budget.coefficient(Ok(Rational::one()), path)?,
    )]))
}

fn normalize(
    dag: &Dag,
    variables: usize,
    budget: &mut Budget<'_>,
    path: &str,
) -> Result<Polynomial, RuleRejection> {
    let mut values: Vec<Polynomial> = Vec::with_capacity(dag.nodes.len());
    for (i, node) in dag.nodes.iter().enumerate() {
        let node_path = format!("{path}.nodes[{i}]");
        let path = node_path.as_str();
        budget.charge(1, path)?;
        let value = match node {
            Node::Constant(value) => {
                budget.charge(coefficient_words(value), path)?;
                let mut poly = Polynomial::new();
                insert(&mut poly, vec![0; variables], value.clone(), path)?;
                poly
            }
            Node::Variable(variable) => {
                let mut powers = vec![0; variables];
                powers[*variable] = 1;
                BTreeMap::from([(powers, budget.coefficient(Ok(Rational::one()), path)?)])
            }
            Node::Sum(args) => {
                let mut result = Polynomial::new();
                for &arg in args {
                    result = add(&result, &values[arg], budget, path)?;
                }
                result
            }
            Node::Product(args) => {
                let mut result = one(variables, budget, path)?;
                for &arg in args {
                    result = multiply(&result, &values[arg], budget, path)?;
                }
                result
            }
            Node::Negate(arg) => {
                budget.charge(copy_work(&values[*arg]), path)?;
                values[*arg]
                    .iter()
                    .map(|(powers, value)| (powers.clone(), value.negate()))
                    .collect()
            }
            Node::Power(arg, exponent) => {
                let mut result = one(variables, budget, path)?;
                let mut base = copy(&values[*arg], budget, path)?;
                let mut exponent = *exponent;
                while exponent > 0 {
                    if exponent & 1 != 0 {
                        result = multiply(&result, &base, budget, path)?;
                    }
                    exponent >>= 1;
                    if exponent != 0 {
                        base = multiply(&base, &base, budget, path)?;
                    }
                }
                result
            }
        };
        if value.len() > MAX_STORED_TERMS.saturating_sub(budget.stored_terms) {
            return Err(limit(
                path,
                "cumulative polynomial term-storage limit exceeded",
            ));
        }
        budget.stored_terms += value.len();
        values.push(value);
    }
    // Move the root out instead of cloning its potentially large normal form.
    Ok(std::mem::take(&mut values[dag.root]))
}

/// Check plain polynomial equality by independently expanding both expression DAGs.
pub fn verify_identity(
    payload: &JsonValue,
    limits: &Limits,
) -> Result<IdentitySummary, RuleRejection> {
    verify_with_work_limit(payload, limits, MAX_WORK)
}

fn verify_with_work_limit(
    payload: &JsonValue,
    limits: &Limits,
    work_limit: usize,
) -> Result<IdentitySummary, RuleRejection> {
    if payload.get("relations").is_some() || payload.get("cofactors").is_some() {
        return Err(RuleRejection::new(
            RuleId::KindOutOfScope,
            "proof.payload",
            "relations and cofactors are outside the plain polynomial identity profile",
        ));
    }
    closed(payload, &["variables", "lhs", "rhs"], "proof.payload")?;
    let variables = required(payload, "variables", "proof.payload.variables")?
        .as_arr()
        .ok_or_else(|| fail("proof.payload.variables", "variables must be an array"))?;
    if variables.len() > MAX_VARIABLES {
        return Err(limit(
            "proof.payload.variables",
            "polynomial variable limit exceeded",
        ));
    }
    let mut names = BTreeMap::new();
    for (i, variable) in variables.iter().enumerate() {
        let name = variable
            .as_str()
            .ok_or_else(|| fail("proof.payload.variables", "variable names must be strings"))?;
        if name.trim().is_empty() || names.insert(name, i).is_some() {
            return Err(fail(
                "proof.payload.variables",
                "variable names must be nonempty and unique",
            ));
        }
    }
    let mut budget = Budget::new(limits, work_limit);
    let lhs = parse_dag(
        required(payload, "lhs", "proof.payload.lhs")?,
        &names,
        &mut budget,
        "proof.payload.lhs",
    )?;
    let rhs = parse_dag(
        required(payload, "rhs", "proof.payload.rhs")?,
        &names,
        &mut budget,
        "proof.payload.rhs",
    )?;
    let lhs = normalize(&lhs, variables.len(), &mut budget, "proof.payload.lhs")?;
    let rhs = normalize(&rhs, variables.len(), &mut budget, "proof.payload.rhs")?;
    budget.charge(copy_work(&lhs) + copy_work(&rhs), "proof.payload")?;
    if lhs != rhs {
        for powers in lhs.keys().chain(rhs.keys()) {
            let left = lhs.get(powers);
            let right = rhs.get(powers);
            if left != right {
                let left = left.cloned().unwrap_or_else(Rational::zero);
                let right = right.cloned().unwrap_or_else(Rational::zero);
                budget.arithmetic_surcharge(&left, &right, "proof.payload")?;
                let residual = budget.coefficient(left.sub(&right), "proof.payload")?;
                return Err(fail(
                    "proof.payload",
                    format!(
                        "nonzero residual coefficient {residual} at exponent vector {powers:?}"
                    ),
                ));
            }
        }
        return Err(fail("proof.payload", "polynomial normal forms differ"));
    }
    Ok(IdentitySummary {
        variables: variables.len(),
        normal_form_terms: lhs.len(),
        work: budget.work,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_products_and_cancellation_still_consume_work() {
        let number = |value: &str| {
            JsonValue::Obj(vec![
                ("op".into(), JsonValue::Str("const".into())),
                ("value".into(), JsonValue::Str(value.into())),
            ])
        };
        let binary = |op: &str, args: Vec<i64>| {
            JsonValue::Obj(vec![
                ("op".into(), JsonValue::Str(op.into())),
                (
                    "args".into(),
                    JsonValue::Arr(args.into_iter().map(JsonValue::Int).collect()),
                ),
            ])
        };
        let dag = JsonValue::Obj(vec![
            (
                "nodes".into(),
                JsonValue::Arr(vec![
                    number("1"),
                    number("-1"),
                    binary("sum", vec![0, 1]),
                    binary("product", vec![2, 0]),
                ]),
            ),
            ("root".into(), JsonValue::Int(3)),
        ]);
        let payload = JsonValue::Obj(vec![
            ("variables".into(), JsonValue::Arr(vec![])),
            ("lhs".into(), dag.clone()),
            ("rhs".into(), dag),
        ]);
        let valid = verify_identity(&payload, &COMPILED_LIMITS).unwrap();
        assert!(valid.work > 20);
        let error = verify_with_work_limit(&payload, &COMPILED_LIMITS, 20).unwrap_err();
        assert_eq!(error.rule, RuleId::LimitsExceeded);
        assert!(error.message.contains("work"));
    }
}

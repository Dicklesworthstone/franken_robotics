//! Independent, bounded polynomial identity checking over exact rationals (BD-027).

mod herve;

use std::collections::BTreeMap;

use super::common::{
    closed as closed_with, ensure, rej, rejected, required_named, same_canon, str_at,
};
use crate::bigint::ArithError;
use crate::json::{JsonValue, parse_canonical};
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

const UNKNOWN_MSG: &str = "field is outside the plain polynomial identity profile";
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
        let res = if herve::selected(payload) {
            herve::verify(payload, &COMPILED_LIMITS).map(|_| ())
        } else {
            verify_identity(payload, &COMPILED_LIMITS).map(|_| ())
        };
        match res {
            Ok(()) => CheckVerdict::Accept,
            Err(e) => rejected(e).verdict,
        }
    }

    fn check_bundle(&self, bundle: &Bundle, limits: &Limits) -> CheckOutcome {
        if let Err(e) = bind_statement(bundle, limits) {
            return rejected(e);
        }
        let values = if herve::selected(&bundle.proof.payload) {
            herve::verify(&bundle.proof.payload, limits)
        } else {
            verify_identity(&bundle.proof.payload, limits).map(|s| {
                JsonValue::Obj(vec![
                    (
                        "normal_form_terms".into(),
                        JsonValue::Int(s.normal_form_terms as i64),
                    ),
                    ("residual_terms".into(), JsonValue::Int(0)),
                    ("variables".into(), JsonValue::Int(s.variables as i64)),
                    ("work".into(), JsonValue::Int(s.work as i64)),
                ])
            })
        };
        match values {
            Ok(v) => CheckOutcome {
                verdict: CheckVerdict::Accept,
                path: "proof.payload".into(),
                recomputed_values: Some(v),
            },
            Err(e) => rejected(e),
        }
    }
}

fn fail(path: &str, msg: impl Into<String>) -> RuleRejection {
    rej(RuleId::PolyIdentityCheckFailed, path, msg)
}
fn limit(path: &str, msg: &str) -> RuleRejection {
    rej(RuleId::LimitsExceeded, path, msg)
}
fn closed(value: &JsonValue, keys: &[&str], path: &str) -> Result<(), RuleRejection> {
    closed_with(value, keys, path, UNKNOWN_MSG)
}

fn bind_statement(bundle: &Bundle, limits: &Limits) -> Result<(), RuleRejection> {
    ensure!(
        bundle.claim.kind == "kernel-identity"
            && bundle.claim.quantifiers.is_empty()
            && bundle.claim.horizon == "none"
            && bundle.claim.cost_bounds.is_none()
            && bundle.claim.unresolved_mass.is_none()
            && bundle.assumptions.is_empty()
            && bundle.lineage.alpha_spend.is_empty()
            && bundle.proof.side_conditions.is_empty()
            && bundle.proof.required_side_conditions.is_empty()
        => KindOutOfScope, "claim",
        "poly-identity v1 supports unconditional kernel-identity with horizon 'none' only"
    );
    ensure!(bundle.proof.primitive_equations.len() == 1 && bundle.proof.primitive_equations[0] == PRIMITIVE_EQUATION =>
        SideConditionRejected, "proof.primitive_equations",
        "expected the single primitive equation 'lhs = rhs over Q'");
    let query = parse_canonical(bundle.query.bytes.as_bytes(), limits)
        .map_err(|e| rej(RuleId::QueryMismatch, "query.bytes", e.to_string()))?;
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
    ensure!(str_at(&query, "schema") == Some("frob.kernel.query/1") && str_at(&query, "model") == Some(bundle.plant.model.as_str()) =>
        QueryMismatch, "query.bytes", "expected a frob.kernel.query/1 statement for the declared plant.model");
    let statement = required_named(&query, "statement", "query.bytes.statement")?;
    if herve::selected(&bundle.proof.payload) {
        return herve::bind(statement, &bundle.proof.payload);
    }
    closed(
        statement,
        &["schema", "variables", "lhs", "rhs"],
        "query.bytes.statement",
    )?;
    ensure!(str_at(statement, "schema") == Some(PAYLOAD_SCHEMA) => QueryMismatch,
        "query.bytes.statement.schema", "expected the poly-identity payload schema");
    for key in ["variables", "lhs", "rhs"] {
        let value = required_named(&bundle.proof.payload, key, &format!("proof.payload.{key}"))?;
        let stated = required_named(statement, key, &format!("query.bytes.statement.{key}"))?;
        ensure!(same_canon(value, stated) => QueryMismatch, format!("proof.payload.{key}"),
            "expression does not match the complete embedded polynomial statement");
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

fn coefficient_words(v: &Rational) -> usize {
    v.num().bit_len().max(v.den().bit_len()).div_ceil(64).max(1)
}

fn copy_work(poly: &Polynomial) -> usize {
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
        ensure!(amount <= self.work_limit.saturating_sub(self.work) => LimitsExceeded, path,
            "polynomial arithmetic work budget exhausted");
        self.work += amount;
        Ok(())
    }

    fn number(&mut self, path: &str) -> Result<(), RuleRejection> {
        self.input_numbers += 1;
        ensure!(self.input_numbers <= self.limits.max_numeric_entries.min(COMPILED_LIMITS.max_numeric_entries) =>
            LimitsExceeded, path, "polynomial numeric-entry limit exceeded");
        Ok(())
    }

    fn coefficient(
        &self,
        value: Result<Rational, ArithError>,
        path: &str,
    ) -> Result<Rational, RuleRejection> {
        let conv = |e: ArithError| {
            rej(
                RuleId::parse(e.rule()).unwrap_or(RuleId::NumRationalForm),
                path,
                e.to_string(),
            )
        };
        let v = value.map_err(conv)?;
        let bits = self
            .limits
            .max_bigint_bits
            .min(COMPILED_LIMITS.max_bigint_bits);
        v.num().check_limit(bits).map_err(conv)?;
        v.den().check_limit(bits).map_err(conv)?;
        Ok(v)
    }

    fn literal(&mut self, value: &JsonValue, path: &str) -> Result<Rational, RuleRejection> {
        let digits = value
            .as_str()
            .map_or(1, |t| t.split('/').map(str::len).max().unwrap_or(1));
        let words = digits.saturating_mul(4).div_ceil(64).max(1);
        let work = words
            .checked_mul(words)
            .ok_or_else(|| limit(path, "constant parsing work overflow"))?;
        self.charge(work, path)?;
        self.coefficient(value.parse_rational_slash(), path)
    }

    fn surcharge(&mut self, l: &Rational, r: &Rational, path: &str) -> Result<(), RuleRejection> {
        let w = coefficient_words(l).max(coefficient_words(r));
        self.charge(w * w - 1, path)
    }
}

fn index(value: &JsonValue, upper: usize, path: &str) -> Result<usize, RuleRejection> {
    let n = value
        .as_i64()
        .ok_or_else(|| fail(path, "node index must be an integer"))?;
    let n = usize::try_from(n).map_err(|_| fail(path, "node index must be nonnegative"))?;
    ensure!(n < upper => PolyIdentityCheckFailed, path,
        "node index is out of bounds or does not precede its parent");
    Ok(n)
}

fn child(
    value: &JsonValue,
    parent: usize,
    budget: &mut Budget<'_>,
    path: &str,
) -> Result<usize, RuleRejection> {
    budget.edges += 1;
    ensure!(budget.edges <= MAX_EDGES => LimitsExceeded, path, "polynomial edge limit exceeded");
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
    let nodes = required_named(value, "nodes", path)?
        .as_arr()
        .ok_or_else(|| fail(path, "nodes must be an array"))?;
    ensure!(!nodes.is_empty() => PolyIdentityCheckFailed, path, "expression DAG must be nonempty");
    ensure!(nodes.len() <= MAX_NODES.saturating_sub(budget.nodes) => LimitsExceeded, path,
        "polynomial node limit exceeded");
    budget.nodes += nodes.len();
    budget.number(path)?;
    let root = index(required_named(value, "root", path)?, nodes.len(), path)?;
    let mut parsed = Vec::with_capacity(nodes.len());
    for (i, v) in nodes.iter().enumerate() {
        let np = format!("{path}.nodes[{i}]");
        let p = np.as_str();
        budget.charge(1, p)?;
        let op = required_named(v, "op", p)?
            .as_str()
            .ok_or_else(|| fail(p, "op must be a string"))?;
        let node = match op {
            "const" => {
                closed(v, &["op", "value"], p)?;
                budget.number(p)?;
                Node::Constant(budget.literal(required_named(v, "value", p)?, p)?)
            }
            "var" => {
                closed(v, &["op", "name"], p)?;
                let name = required_named(v, "name", p)?
                    .as_str()
                    .ok_or_else(|| fail(p, "variable name must be a string"))?;
                Node::Variable(
                    *variables.get(name).ok_or_else(|| {
                        fail(p, "variable is absent from the declared variable list")
                    })?,
                )
            }
            "sum" | "product" => {
                closed(v, &["op", "args"], p)?;
                let args = required_named(v, "args", p)?
                    .as_arr()
                    .ok_or_else(|| fail(p, "args must be an array"))?;
                ensure!(!args.is_empty() => PolyIdentityCheckFailed, p, "sum and product require at least one argument");
                ensure!(args.len() <= MAX_EDGES.saturating_sub(budget.edges) => LimitsExceeded, p, "polynomial edge limit exceeded");
                let children = args
                    .iter()
                    .map(|a| child(a, i, budget, p))
                    .collect::<Result<Vec<_>, _>>()?;
                if op == "sum" {
                    Node::Sum(children)
                } else {
                    Node::Product(children)
                }
            }
            "neg" => {
                closed(v, &["op", "arg"], p)?;
                Node::Negate(child(required_named(v, "arg", p)?, i, budget, p)?)
            }
            "pow" => {
                closed(v, &["op", "arg", "exponent"], p)?;
                let arg = child(required_named(v, "arg", p)?, i, budget, p)?;
                budget.number(p)?;
                let e = required_named(v, "exponent", p)?
                    .as_i64()
                    .ok_or_else(|| fail(p, "exponent must be a nonnegative integer"))?;
                let e = u32::try_from(e)
                    .map_err(|_| fail(p, "exponent must be a nonnegative 32-bit integer"))?;
                ensure!(e <= MAX_DEGREE => LimitsExceeded, p, "polynomial exponent limit exceeded");
                Node::Power(arg, e)
            }
            _ => return Err(fail(p, "unsupported polynomial operation")),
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
    coeff: Rational,
    path: &str,
) -> Result<(), RuleRejection> {
    if coeff.is_zero() {
        poly.remove(&powers);
    } else {
        ensure!(poly.contains_key(&powers) || poly.len() < MAX_TERMS => LimitsExceeded, path,
            "polynomial normal-form term limit exceeded");
        poly.insert(powers, coeff);
    }
    Ok(())
}

fn add(
    left: &Polynomial,
    right: &Polynomial,
    budget: &mut Budget<'_>,
    path: &str,
) -> Result<Polynomial, RuleRejection> {
    budget.charge(copy_work(left) + copy_work(right), path)?;
    let mut result = left.clone();
    for (powers, coeff) in right {
        let val = match result.get(powers) {
            Some(prev) => {
                budget.surcharge(prev, coeff, path)?;
                budget.coefficient(prev.add(coeff), path)?
            }
            None => coeff.clone(),
        };
        insert(&mut result, powers.clone(), val, path)?;
    }
    Ok(result)
}

fn multiply(
    left: &Polynomial,
    right: &Polynomial,
    budget: &mut Budget<'_>,
    path: &str,
) -> Result<Polynomial, RuleRejection> {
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
            let (mut deg, mut powers) = (0_u32, Vec::with_capacity(a.len()));
            for (&ai, &bi) in a.iter().zip(b) {
                let p = u32::from(ai) + u32::from(bi);
                deg += p;
                ensure!(deg <= MAX_DEGREE => LimitsExceeded, path, "polynomial total degree limit exceeded");
                powers.push(p as u16);
            }
            budget.surcharge(x, y, path)?;
            let mut coeff = budget.coefficient(x.mul(y), path)?;
            if let Some(prev) = result.get(&powers) {
                budget.surcharge(prev, &coeff, path)?;
                coeff = budget.coefficient(prev.add(&coeff), path)?;
            }
            insert(&mut result, powers, coeff, path)?;
        }
    }
    Ok(result)
}

fn one(vars: usize, budget: &Budget<'_>, path: &str) -> Result<Polynomial, RuleRejection> {
    Ok(BTreeMap::from([(
        vec![0; vars],
        budget.coefficient(Ok(Rational::one()), path)?,
    )]))
}

fn normalize(
    dag: &Dag,
    vars: usize,
    budget: &mut Budget<'_>,
    path: &str,
) -> Result<Polynomial, RuleRejection> {
    let mut values: Vec<Polynomial> = Vec::with_capacity(dag.nodes.len());
    for (i, node) in dag.nodes.iter().enumerate() {
        let np = format!("{path}.nodes[{i}]");
        let p = np.as_str();
        budget.charge(1, p)?;
        let val = match node {
            Node::Constant(v) => {
                budget.charge(coefficient_words(v), p)?;
                let mut poly = Polynomial::new();
                insert(&mut poly, vec![0; vars], v.clone(), p)?;
                poly
            }
            Node::Variable(var) => {
                let mut powers = vec![0; vars];
                powers[*var] = 1;
                BTreeMap::from([(powers, budget.coefficient(Ok(Rational::one()), p)?)])
            }
            Node::Sum(args) => {
                let mut res = Polynomial::new();
                for &arg in args {
                    res = add(&res, &values[arg], budget, p)?;
                }
                res
            }
            Node::Product(args) => {
                let mut res = one(vars, budget, p)?;
                for &arg in args {
                    res = multiply(&res, &values[arg], budget, p)?;
                }
                res
            }
            Node::Negate(arg) => {
                budget.charge(copy_work(&values[*arg]), p)?;
                values[*arg]
                    .iter()
                    .map(|(pw, v)| (pw.clone(), v.negate()))
                    .collect()
            }
            Node::Power(arg, exp) => {
                let mut res = one(vars, budget, p)?;
                budget.charge(copy_work(&values[*arg]), p)?;
                let (mut base, mut e) = (values[*arg].clone(), *exp);
                while e > 0 {
                    if e & 1 != 0 {
                        res = multiply(&res, &base, budget, p)?;
                    }
                    e >>= 1;
                    if e != 0 {
                        base = multiply(&base, &base, budget, p)?;
                    }
                }
                res
            }
        };
        ensure!(val.len() <= MAX_STORED_TERMS.saturating_sub(budget.stored_terms) => LimitsExceeded,
            p, "cumulative polynomial term-storage limit exceeded");
        budget.stored_terms += val.len();
        values.push(val);
    }
    Ok(std::mem::take(&mut values[dag.root]))
}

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
    ensure!(payload.get("relations").is_none() && payload.get("cofactors").is_none() =>
        KindOutOfScope, "proof.payload",
        "relations and cofactors are outside the plain polynomial identity profile");
    closed(payload, &["variables", "lhs", "rhs"], "proof.payload")?;
    let vars = required_named(payload, "variables", "proof.payload.variables")?
        .as_arr()
        .ok_or_else(|| fail("proof.payload.variables", "variables must be an array"))?;
    ensure!(vars.len() <= MAX_VARIABLES => LimitsExceeded, "proof.payload.variables",
        "polynomial variable limit exceeded");
    let mut names = BTreeMap::new();
    for (i, v) in vars.iter().enumerate() {
        let name = v
            .as_str()
            .ok_or_else(|| fail("proof.payload.variables", "variable names must be strings"))?;
        ensure!(!name.trim().is_empty() && names.insert(name, i).is_none() => PolyIdentityCheckFailed,
            "proof.payload.variables", "variable names must be nonempty and unique");
    }
    let mut budget = Budget::new(limits, work_limit);
    let lhs = parse_dag(
        required_named(payload, "lhs", "proof.payload.lhs")?,
        &names,
        &mut budget,
        "proof.payload.lhs",
    )?;
    let rhs = parse_dag(
        required_named(payload, "rhs", "proof.payload.rhs")?,
        &names,
        &mut budget,
        "proof.payload.rhs",
    )?;
    let lhs = normalize(&lhs, vars.len(), &mut budget, "proof.payload.lhs")?;
    let rhs = normalize(&rhs, vars.len(), &mut budget, "proof.payload.rhs")?;
    budget.charge(copy_work(&lhs) + copy_work(&rhs), "proof.payload")?;
    if lhs != rhs {
        for powers in lhs.keys().chain(rhs.keys()) {
            let (l, r) = (lhs.get(powers), rhs.get(powers));
            if l != r {
                let (l, r) = (
                    l.cloned().unwrap_or_else(Rational::zero),
                    r.cloned().unwrap_or_else(Rational::zero),
                );
                budget.surcharge(&l, &r, "proof.payload")?;
                let res = budget.coefficient(l.sub(&r), "proof.payload")?;
                return Err(fail(
                    "proof.payload",
                    format!("nonzero residual coefficient {res} at exponent vector {powers:?}"),
                ));
            }
        }
        return Err(fail("proof.payload", "polynomial normal forms differ"));
    }
    Ok(IdentitySummary {
        variables: vars.len(),
        normal_form_terms: lhs.len(),
        work: budget.work,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zero_products_and_cancellation_still_consume_work() {
        let num = |v: &str| {
            JsonValue::Obj(vec![
                ("op".into(), JsonValue::Str("const".into())),
                ("value".into(), JsonValue::Str(v.into())),
            ])
        };
        let bin = |op: &str, a: Vec<i64>| {
            JsonValue::Obj(vec![
                ("op".into(), JsonValue::Str(op.into())),
                (
                    "args".into(),
                    JsonValue::Arr(a.into_iter().map(JsonValue::Int).collect()),
                ),
            ])
        };
        let dag = JsonValue::Obj(vec![
            (
                "nodes".into(),
                JsonValue::Arr(vec![
                    num("1"),
                    num("-1"),
                    bin("sum", vec![0, 1]),
                    bin("product", vec![2, 0]),
                ]),
            ),
            ("root".into(), JsonValue::Int(3)),
        ]);
        let payload = JsonValue::Obj(vec![
            ("variables".into(), JsonValue::Arr(vec![])),
            ("lhs".into(), dag.clone()),
            ("rhs".into(), dag),
        ]);
        assert!(verify_identity(&payload, &COMPILED_LIMITS).unwrap().work > 20);
        let err = verify_with_work_limit(&payload, &COMPILED_LIMITS, 20).unwrap_err();
        assert_eq!(err.rule, RuleId::LimitsExceeded);
        assert!(err.message.contains("work"));
    }
}

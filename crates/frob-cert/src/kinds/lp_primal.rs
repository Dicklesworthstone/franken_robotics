//! Independent exact static-stance witness checker (BD-132).

use super::common::{
    MISSION_QUANTIFIERS, closed as closed_with, ensure, err, is_fixed_singleton_cell,
    is_fixed_singleton_domain, rational_slash_json, rej, rejected, req_arr, required, same_canon,
    str_at, strings_eq,
};
use super::lp_farkas::ExactWork;
use crate::json::{JsonValue, parse_canonical};
use crate::kinds::registry::{CheckOutcome, CheckVerdict, Checker};
use crate::kinds::rules::RuleId;
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;
use crate::schema::{Bundle, Polarity, RuleRejection};

pub const PAYLOAD_SCHEMA: &str = "frob.cert.payload.lp-primal/1";
pub const DOMAIN_CHART: &str = "fixed stance design";
pub const FRAME: &str = "footprint centre, +z up";
pub const CONVEXITY: &str = "affine-command-constraints-on-load-box";
pub const MAX_PORTS: usize = 64;
pub const MAX_EXACT_WORK: usize = 8_000_000;
pub const QUANTIFIERS: &[&str] = MISSION_QUANTIFIERS;
pub const PRIMITIVE_EQUATIONS: &[&str] = &[
    "sum f = W",
    "sum x·f = P_x",
    "sum y·f = P_y",
    "force_floor <= f <= capacity",
];

const UNKNOWN_MSG: &str = "field is outside the fixed-stance profile";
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
            Err(e) => rejected(e).verdict,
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
            Err(e) => rejected(e),
        }
    }
}

fn closed(value: &JsonValue, keys: &[&str], path: &str) -> Result<(), RuleRejection> {
    closed_with(value, keys, path, UNKNOWN_MSG)
}

fn bind_statement(bundle: &Bundle, limits: &Limits) -> Result<(), RuleRejection> {
    ensure!(
        bundle.claim.kind == "family-inclusion"
            && bundle.claim.horizon == "static"
            && bundle.claim.quantifiers.iter().map(String::as_str).eq(QUANTIFIERS.iter().copied())
            && bundle.claim.cost_bounds.is_none()
            && bundle.claim.unresolved_mass.is_none()
            && bundle.lineage.alpha_spend.is_empty()
        => KindOutOfScope, "claim",
        "lp-primal fixed stance requires static inclusion with the causal-policy prefix and no cost, mass or alpha-spending claim"
    );
    ensure!(is_fixed_singleton_domain(&bundle.domain, DOMAIN_CHART) => KindOutOfScope, "domain",
        "this profile certifies exactly one fixed stance design, indexed by the closed singleton zero");
    ensure!(
        bundle.proof.side_conditions.is_empty()
            && bundle.proof.required_side_conditions.is_empty()
            && bundle.proof.primitive_equations.iter().map(String::as_str).eq(PRIMITIVE_EQUATIONS.iter().copied())
        => SideConditionRejected, "proof.primitive_equations",
        "expected exactly the fixed-stance balance, moments and complete force-bound relations"
    );
    ensure!(bundle.definitions.units == "SI" && bundle.definitions.frame == FRAME && bundle.definitions.clocks.is_empty() =>
        FieldType, "definitions", "fixed stance uses SI, the footprint-centre +z-up frame and no dynamic clocks");
    ensure!(
        bundle.assumptions.len() == 1
            && bundle.assumptions[0].id == "authority"
            && bundle.assumptions[0].value.as_ref().and_then(JsonValue::as_str) == Some("independent-normal-force")
            && bundle.assumptions[0].survives == Polarity::Grow
            && bundle.assumptions[0].blake3.is_none()
            && bundle.assumptions[0].class.is_none()
        => LpPrimalAuthority, "assumptions",
        "only the explicit independent-normal-force authority assumption is admitted"
    );
    let query = parse_canonical(bundle.query.bytes.as_bytes(), limits)
        .map_err(|e| rej(RuleId::QueryMismatch, "query.bytes", e.to_string()))?;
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
    ensure!(str_at(&query, "schema") == Some("frob.mission.query/1") && str_at(&query, "model") == Some(bundle.plant.model.as_str()) =>
        QueryMismatch, "query.bytes", "expected the fixed-stance mission query for plant.model");
    ensure!(query.get("quantifiers").is_some_and(|v| strings_eq(v, QUANTIFIERS)) => QueryPrefix,
        "query.bytes.quantifiers", "fixed stance admits only the exact declared string quantifier prefix");
    let assumptions = req_arr(
        required(&query, "assumptions", "query.bytes.assumptions")?,
        "query.bytes.assumptions",
    )?;
    ensure!(assumptions.len() == 1 => LpPrimalAuthority, "query.bytes.assumptions",
        "exactly the independent-normal-force authority assumption is required");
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
        ensure!(str_at(&assumptions[0], key) == Some(expected) => LpPrimalAuthority,
            format!("query.bytes.assumptions[0].{key}"),
            "query authority assumption does not match the implemented force model");
    }
    let domain = required(&query, "domain", "query.bytes.domain")?;
    closed(domain, &["chart", "cell"], "query.bytes.domain")?;
    let cell = required(domain, "cell", "query.bytes.domain.cell")?;
    closed(cell, &["lo", "hi", "closed"], "query.bytes.domain.cell")?;
    ensure!(str_at(domain, "chart") == Some(DOMAIN_CHART) && is_fixed_singleton_cell(cell) =>
        KindOutOfScope, "query.bytes.domain", "query must name the closed singleton zero in the fixed stance design chart");
    let statement = required(&query, "statement", "query.bytes.statement")?;
    closed(statement, STATEMENT_KEYS, "query.bytes.statement")?;
    for key in STATEMENT_KEYS {
        let exp = required(statement, key, &format!("query.bytes.statement.{key}"))?;
        let act = required(&bundle.proof.payload, key, &format!("proof.payload.{key}"))?;
        if !same_canon(exp, act) {
            let rule = if *key == "ports_ordered" {
                RuleId::FieldPortOrder
            } else {
                RuleId::LpPrimalBoundsQuery
            };
            return err(
                rule,
                format!("proof.payload.{key}"),
                "payload mathematical input differs from the query",
            );
        }
    }
    let ports = required(
        &bundle.proof.payload,
        "ports_ordered",
        "proof.payload.ports_ordered",
    )?;
    ensure!(
        ports.as_arr().is_some_and(|items| items.len() == bundle.definitions.ports_ordered.len()
            && items.iter().zip(&bundle.definitions.ports_ordered).all(|(a, b)| a.as_str() == Some(b.as_str())))
        => FieldPortOrder, "proof.payload.ports_ordered", "force ports differ from definitions.ports_ordered"
    );
    let policy = required(&query, "policy_class", "query.bytes.policy_class")?;
    closed(
        policy,
        &["authority", "kind", "law", "randomization"],
        "query.bytes.policy_class",
    )?;
    ensure!(str_at(policy, "authority") == Some("independent-normal-force") && bundle.proof.payload.get("authority") == policy.get("authority") =>
        LpPrimalAuthority, "proof.payload.authority", "payload and query must declare independent normal-force authority");
    ensure!(
        str_at(policy, "kind") == Some("causal")
            && str_at(policy, "randomization") == Some("none")
            && str_at(policy, "law") == Some("adjustable")
            && policy.get("law") == bundle.proof.payload.get("law_class")
        => LawClassKind, "query.bytes.policy_class", "only a deterministic causal adjustable law is admitted"
    );
    let obs = required(
        &query,
        "observation_contract",
        "query.bytes.observation_contract",
    )?;
    closed(
        obs,
        &["clock", "observed_before_decision"],
        "query.bytes.observation_contract",
    )?;
    ensure!(
        str_at(obs, "clock") == Some("static")
            && obs.get("observed_before_decision").is_some_and(|v| strings_eq(v, &["P_x", "P_y"]))
            && obs.get("observed_before_decision") == bundle.proof.payload.get("observed_before_decision")
        => LawArgumentsArrive, "query.bytes.observation_contract",
        "both load moments must be observed before the static allocation decision"
    );
    Ok(())
}

struct Budget {
    work: ExactWork,
    bits: usize,
    entries: usize,
    max_entries: usize,
}

impl Budget {
    fn new(limits: &Limits) -> Self {
        Self {
            work: ExactWork::new(limits),
            bits: limits.max_bigint_bits.min(COMPILED_LIMITS.max_bigint_bits),
            entries: 0,
            max_entries: limits
                .max_numeric_entries
                .min(COMPILED_LIMITS.max_numeric_entries),
        }
    }
    fn add(&mut self, a: &Rational, b: &Rational, p: &str) -> Result<Rational, RuleRejection> {
        self.work.add(a, b, p)
    }
    fn sub(&mut self, a: &Rational, b: &Rational, p: &str) -> Result<Rational, RuleRejection> {
        self.work.sub(a, b, p)
    }
    fn mul(&mut self, a: &Rational, b: &Rational, p: &str) -> Result<Rational, RuleRejection> {
        self.work.mul(a, b, p)
    }

    fn rational(&mut self, value: &JsonValue, path: &str) -> Result<Rational, RuleRejection> {
        self.entries = self
            .entries
            .checked_add(1)
            .ok_or_else(|| rej(RuleId::LimitsExceeded, path, "entry count overflow"))?;
        ensure!(self.entries <= self.max_entries => LimitsExceeded, path, "too many rational entries");
        let digits = self.bits.saturating_mul(30_103) / 100_000 + 2;
        ensure!(!value.as_str().is_some_and(|s| s.len() > digits.saturating_mul(2) + 2) =>
            LimitsExceeded, path, "rational text exceeds the integer-bit budget");
        self.work.parse(value, path)
    }

    fn vector(
        &mut self,
        value: &JsonValue,
        size: usize,
        path: &str,
    ) -> Result<Vec<Rational>, RuleRejection> {
        let entries = req_arr(value, path)?;
        ensure!(entries.len() == size => FieldType, path, format!("expected {size} rational coordinates"));
        entries
            .iter()
            .enumerate()
            .map(|(i, v)| self.rational(v, &format!("{path}[{i}]")))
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
            ensure!(str_at(value, key) == Some(expected) => FieldType, format!("{path}.{key}"),
                format!("expected {expected:?}"));
        }
        self.vector(
            required(value, "value", &format!("{path}.value"))?,
            size,
            &format!("{path}.value"),
        )
    }
}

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
    ensure!(str_at(payload, "schema") == Some(PAYLOAD_SCHEMA) => SchemaUnknown,
        "proof.payload.schema", "expected the lp-primal v1 payload schema");
    let ports = req_arr(
        required(payload, "ports_ordered", "proof.payload.ports_ordered")?,
        "proof.payload.ports_ordered",
    )?;
    let n = ports.len();
    ensure!(n > 0 && n <= MAX_PORTS => LimitsExceeded, "proof.payload.ports_ordered",
        "fixed stance requires one to 64 ports");
    for (i, port) in ports.iter().enumerate() {
        let name = port.as_str().ok_or_else(|| {
            rej(
                RuleId::FieldPortOrder,
                "proof.payload.ports_ordered",
                "port names must be strings",
            )
        })?;
        ensure!(!name.trim().is_empty() && name.len() <= 256 && !ports[..i].iter().any(|o| o.as_str() == Some(name)) =>
            FieldPortOrder, format!("proof.payload.ports_ordered[{i}]"),
            "port names must be unique, nonempty and at most 256 bytes");
    }
    ensure!(str_at(payload, "authority") == Some("independent-normal-force") => LpPrimalAuthority,
        "proof.payload.authority", "only independent normal forces are admitted");
    let law = payload.get("law").ok_or_else(|| {
        rej(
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
    ensure!(str_at(payload, "law_class") == Some("adjustable") && str_at(law, "kind") == Some("multilinear-vertex") =>
        LawClassKind, "proof.payload.law", "only adjustable multilinear-vertex laws are implemented");
    ensure!(
        law.get("arguments").is_some_and(|v| strings_eq(v, &["P_x", "P_y"]))
            && payload.get("observed_before_decision").is_some_and(|v| strings_eq(v, &["P_x", "P_y"]))
        => LawArgumentsArrive, "proof.payload.law.arguments",
        "the law must use exactly the two observed load moments"
    );
    ensure!(str_at(law, "convexity") == Some(CONVEXITY) => LawConvexityNamed,
        "proof.payload.law.convexity", "the affine-constraint convexity argument must be named");
    let load_box = required(payload, "load_box", "proof.payload.load_box")?;
    closed(load_box, &["P_x", "P_y"], "proof.payload.load_box")?;
    ensure!(law.get("box").is_some_and(|b| same_canon(b, load_box)) => LawMultilinear,
        "proof.payload.law.box", "law box must equal the declared load hull");
    let mut budget = Budget::new(limits);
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
    let law_box = required(law, "box", "proof.payload.law.box")?;
    for name in ["P_x", "P_y"] {
        let p = format!("proof.payload.law.box.{name}");
        let _ = budget.vector(required(law_box, name, &p)?, 2, &p)?;
    }
    for (name, ends) in [("P_x", &px), ("P_y", &py)] {
        ensure!(budget.sub(&ends[1], &ends[0], "proof.payload.load_box")?.is_positive() => LawMultilinear,
            format!("proof.payload.load_box.{name}"), "each load range must have positive width");
    }
    let coords = req_arr(
        required(payload, "coordinates_m", "proof.payload.coordinates_m")?,
        "proof.payload.coordinates_m",
    )?;
    ensure!(coords.len() == n => FieldPortOrder, "proof.payload.coordinates_m", "coordinate count differs from port count");
    let coordinates = coords
        .iter()
        .enumerate()
        .map(|(i, v)| budget.vector(v, 2, &format!("proof.payload.coordinates_m[{i}]")))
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
        ensure!(!floors[i].is_negative() && !budget.sub(&capacities[i], &floors[i], "proof.payload.force_floors_newton")?.is_negative() =>
            LpPrimalForceBounds, format!("proof.payload.force_floors_newton[{i}]"), "require 0 <= force floor <= capacity");
    }
    let weight = budget.rational(
        required(payload, "weight_newton", "proof.payload.weight_newton")?,
        "proof.payload.weight_newton",
    )?;
    ensure!(weight.is_positive() => LpPrimalBalance, "proof.payload.weight_newton", "weight must be strictly positive");
    let vertices = req_arr(
        required(payload, "vertices", "proof.payload.vertices")?,
        "proof.payload.vertices",
    )?;
    ensure!(vertices.len() == 4 => LawMultilinear, "proof.payload.vertices",
        "exactly four distinct load-box vertices are required");
    let (mut seen, mut values) = ([false; 4], Vec::with_capacity(4));
    for (idx, vertex) in vertices.iter().enumerate() {
        let path = format!("proof.payload.vertices[{idx}]");
        closed(vertex, &["first_moment", "forces_newton", "torque"], &path)?;
        let moment = budget.typed_vector(
            required(vertex, "first_moment", &format!("{path}.first_moment"))?,
            "first-moment",
            2,
            &format!("{path}.first_moment"),
        )?;
        let corner = match (
            px.iter().position(|e| e == &moment[0]),
            py.iter().position(|e| e == &moment[1]),
        ) {
            (Some(x), Some(y)) => 2 * x + y,
            _ => {
                return err(
                    RuleId::LawMultilinear,
                    format!("{path}.first_moment"),
                    "load is not a corner of the declared rectangle",
                );
            }
        };
        ensure!(!seen[corner] => LawMultilinear, format!("{path}.first_moment"),
            "duplicate corner leaves part of the load hull unproved");
        seen[corner] = true;
        let torque = budget.typed_vector(
            required(vertex, "torque", &format!("{path}.torque"))?,
            "torque",
            3,
            &format!("{path}.torque"),
        )?;
        let support_torque = [moment[1].clone(), moment[0].negate(), Rational::zero()];
        ensure!(torque.as_slice() == support_torque.as_slice() => FieldType, format!("{path}.torque"),
            "support torque must equal (P_y, -P_x, 0), not the first-moment pair");
        let forces = budget.vector(
            required(vertex, "forces_newton", &format!("{path}.forces_newton"))?,
            n,
            &format!("{path}.forces_newton"),
        )?;
        let mut sums = [Rational::zero(), Rational::zero(), Rational::zero()];
        for i in 0..n {
            let fp = format!("{path}.forces_newton[{i}]");
            ensure!(!budget.sub(&forces[i], &floors[i], &fp)?.is_negative() && !budget.sub(&capacities[i], &forces[i], &fp)?.is_negative() =>
                LpPrimalForceBounds, fp, "force lies outside its declared floor and capacity");
            sums[0] = budget.add(&sums[0], &forces[i], &path)?;
            for axis in 0..2 {
                let contrib = budget.mul(&coordinates[i][axis], &forces[i], &path)?;
                sums[axis + 1] = budget.add(&sums[axis + 1], &contrib, &path)?;
            }
        }
        for (actual, expected, rule) in [
            (&sums[0], &weight, RuleId::LpPrimalBalance),
            (&sums[1], &moment[0], RuleId::LpPrimalMomentX),
            (&sums[2], &moment[1], RuleId::LpPrimalMomentY),
        ] {
            if actual != expected {
                return err(
                    rule,
                    &path,
                    format!("recomputed {actual}, expected {expected}"),
                );
            }
        }
        values.push(JsonValue::Obj(vec![
            ("sum_force_newton".into(), rational_slash_json(&sums[0])),
            (
                "first_moment_x_newton_meter".into(),
                rational_slash_json(&sums[1]),
            ),
            (
                "first_moment_y_newton_meter".into(),
                rational_slash_json(&sums[2]),
            ),
            (
                "support_torque_newton_meter".into(),
                JsonValue::Arr(support_torque.iter().map(rational_slash_json).collect()),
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
        let mut budget = Budget::new(&limits);
        let value = Rational::from_i64_pair(9, 10).unwrap();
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

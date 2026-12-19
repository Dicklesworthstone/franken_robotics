//! Independent exact separation of a fixed bounded linear system (BD-132).

use std::collections::BTreeSet;

use super::common::{
    MISSION_QUANTIFIERS, closed, ensure, is_fixed_singleton_cell, is_fixed_singleton_domain,
    rational_slash_json, rej, rejected, req_key_arr, required, same_canon, str_at, strings_eq,
};
use crate::bigint::{ArithError, BigInt};
use crate::json::{JsonValue, parse_canonical};
use crate::kinds::registry::{CheckOutcome, CheckVerdict, Checker};
use crate::kinds::rules::RuleId;
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;
use crate::schema::{Bundle, Polarity, RuleRejection};

pub const PAYLOAD_SCHEMA: &str = "frob.cert.payload.lp-farkas/1";
pub const AUTHORITY: &str = "independent-normal-force";
pub const DOMAIN_CHART: &str = "fixed box linear system";
pub const FRAME: &str = "scaled linear equations in force units";
pub const QUANTIFIERS: &[&str] = MISSION_QUANTIFIERS;
pub const PRIMITIVE_EQUATIONS: &[&str] =
    &["A*f = w", "force_floors_newton <= f <= capacities_newton"];
pub const MAX_DIMENSION: usize = 64;
pub const MAX_EXACT_WORK: usize = 8_000_000;

const UNKNOWN_MSG: &str = "field is not part of this lp-farkas profile";
const STATEMENT_KEYS: &[&str] = &[
    "schema",
    "ports_ordered",
    "matrix",
    "rhs_newton",
    "capacities_newton",
    "force_floors_newton",
];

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
            return rejected(rej(
                RuleId::KindOutOfScope,
                "proof.payload.profile",
                "a tagged interval profile requires the complete bound domain",
            ))
            .verdict;
        }
        match recompute_separation(payload, &COMPILED_LIMITS) {
            Ok(_) => CheckVerdict::Accept,
            Err(e) => rejected(e).verdict,
        }
    }

    fn check_bundle(&self, bundle: &Bundle, limits: &Limits) -> CheckOutcome {
        if let Some(profile) = bundle.proof.payload.get("profile") {
            if profile.as_str() != Some(super::lp_farkas_interval::PROFILE) {
                return rejected(rej(
                    RuleId::KindOutOfScope,
                    "proof.payload.profile",
                    "unknown lp-farkas profile",
                ));
            }
            return super::lp_farkas_interval::check_bundle(bundle, limits);
        }
        let res = bind_profile(
            bundle,
            limits,
            STATEMENT_KEYS,
            PRIMITIVE_EQUATIONS,
            bind_fixed_domain,
        )
        .and_then(|_| recompute_separation(&bundle.proof.payload, limits));
        match res {
            Ok(v) => CheckOutcome {
                verdict: CheckVerdict::Accept,
                path: "proof.payload".into(),
                recomputed_values: Some(JsonValue::Obj(vec![
                    (
                        "z".into(),
                        JsonValue::Arr(v.z.iter().map(rational_slash_json).collect()),
                    ),
                    ("beta".into(), rational_slash_json(&v.beta)),
                    ("y_tw".into(), rational_slash_json(&v.y_tw)),
                    ("gap".into(), rational_slash_json(&v.gap)),
                ])),
            },
            Err(e) => rejected(e),
        }
    }
}

pub(super) fn closed_object(
    value: &JsonValue,
    keys: &[&str],
    path: &str,
) -> Result<(), RuleRejection> {
    closed(value, keys, path, UNKNOWN_MSG)
}

pub(super) fn bind_profile(
    bundle: &Bundle,
    limits: &Limits,
    statement_keys: &[&str],
    primitive_equations: &[&str],
    validate_domain: impl FnOnce(&Bundle, &JsonValue) -> Result<(), RuleRejection>,
) -> Result<JsonValue, RuleRejection> {
    ensure!(
        bundle.claim.kind == "family-exclusion"
            && bundle.claim.horizon == "static"
            && bundle.claim.quantifiers.iter().map(String::as_str).eq(QUANTIFIERS.iter().copied())
            && bundle.claim.cost_bounds.is_none()
            && bundle.claim.unresolved_mass.is_none()
            && bundle.lineage.alpha_spend.is_empty()
        => KindOutOfScope, "claim",
        "lp-farkas v1 requires static family-exclusion with the mission quantifiers and no cost, unresolved mass or alpha spending"
    );
    ensure!(
        bundle.proof.side_conditions.is_empty()
            && bundle.proof.required_side_conditions.is_empty()
            && bundle.proof.primitive_equations.iter().map(String::as_str).eq(primitive_equations.iter().copied())
        => SideConditionRejected, "proof.primitive_equations",
        "only the profile's linear equalities and independent force box are checked; auxiliary conditions are not admitted"
    );
    let query = parse_canonical(bundle.query.bytes.as_bytes(), limits).map_err(|e| {
        rej(
            RuleId::QueryMismatch,
            "query.bytes",
            format!("query must be canonical: {e}"),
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
    ensure!(
        str_at(&query, "schema") == Some("frob.mission.query/1")
            && str_at(&query, "model") == Some(bundle.plant.model.as_str())
            && query.get("quantifiers").is_some_and(|v| strings_eq(v, QUANTIFIERS))
        => QueryMismatch, "query.bytes", "expected the declared plant model and static mission quantifiers"
    );
    bind_raw_statement_fields(
        required(&query, "statement", "query.bytes.statement")?,
        &bundle.proof.payload,
        statement_keys,
    )?;
    validate_domain(bundle, required(&query, "domain", "query.bytes.domain")?)?;
    let policy = required(&query, "policy_class", "query.bytes.policy_class")?;
    closed_object(
        policy,
        &["authority", "kind", "randomization"],
        "query.bytes.policy_class",
    )?;
    let auth_ok = str_at(&bundle.proof.payload, "authority") == Some(AUTHORITY)
        && str_at(policy, "authority") == Some(AUTHORITY)
        && str_at(policy, "kind") == Some("independent-box")
        && str_at(policy, "randomization") == Some("none");
    let assump_ok = bundle.assumptions.len() == 1 && {
        let a = &bundle.assumptions[0];
        a.id == "authority"
            && a.value.as_ref().and_then(JsonValue::as_str) == Some(AUTHORITY)
            && a.survives == Polarity::Grow
            && a.blake3.is_none()
            && a.class.is_none()
    };
    let qa = req_key_arr(&query, "assumptions", "query.bytes.assumptions")?;
    let q_auth_ok = if qa.len() == 1 {
        closed_object(
            &qa[0],
            &["id", "value", "survives"],
            "query.bytes.assumptions[0]",
        )?;
        str_at(&qa[0], "id") == Some("authority")
            && str_at(&qa[0], "value") == Some(AUTHORITY)
            && str_at(&qa[0], "survives") == Some("grow")
    } else {
        false
    };
    ensure!(auth_ok && assump_ok && q_auth_ok => LpFarkasAuthority, "proof.payload.authority",
        "the query, policy and sole authority assumption must declare independent-normal-force with survives=grow");
    let ports = req_key_arr(
        &bundle.proof.payload,
        "ports_ordered",
        "proof.payload.ports_ordered",
    )?;
    ensure!(
        bundle.definitions.units == "SI"
            && bundle.definitions.frame == FRAME
            && bundle.definitions.clocks.is_empty()
            && ports.len() == bundle.definitions.ports_ordered.len()
            && ports.iter().zip(&bundle.definitions.ports_ordered).all(|(a, e)| a.as_str() == Some(e.as_str()))
        => LpFarkasBoundsQuery, "definitions",
        "fixed SI force equations require their declared frame, no clocks and the identical ordered ports"
    );
    Ok(query)
}

pub(super) fn bind_raw_statement_fields(
    statement: &JsonValue,
    payload: &JsonValue,
    statement_keys: &[&str],
) -> Result<(), RuleRejection> {
    closed_object(statement, statement_keys, "query.bytes.statement")?;
    ensure!(str_at(statement, "schema") == Some(PAYLOAD_SCHEMA) => LpFarkasBoundsQuery,
        "query.bytes.statement.schema", "query statement must name the lp-farkas schema");
    for key in statement_keys {
        let ok = matches!((statement.get(key), payload.get(key)), (Some(e), Some(a)) if same_canon(e, a));
        ensure!(ok => LpFarkasBoundsQuery, format!("proof.payload.{key}"),
            "linear system, force bounds and port ordering must exactly match the embedded query");
    }
    Ok(())
}

fn bind_fixed_domain(bundle: &Bundle, domain: &JsonValue) -> Result<(), RuleRejection> {
    closed_object(domain, &["chart", "cell"], "query.bytes.domain")?;
    let cell = required(domain, "cell", "query.bytes.domain.cell")?;
    closed_object(cell, &["lo", "hi", "closed"], "query.bytes.domain.cell")?;
    ensure!(
        str_at(domain, "chart") == Some(DOMAIN_CHART)
            && is_fixed_singleton_cell(cell)
            && is_fixed_singleton_domain(&bundle.domain, DOMAIN_CHART)
        => KindOutOfScope, "domain",
        "lp-farkas v1 covers only the fixed closed singleton; parameterized or open cells require another profile"
    );
    Ok(())
}

fn arith_err(e: ArithError, path: &str) -> RuleRejection {
    rej(
        RuleId::parse(e.rule()).unwrap_or(RuleId::NumRationalForm),
        path,
        e.to_string(),
    )
}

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
        let w = words.max(1);
        let cost = w.saturating_mul(w).saturating_mul(w).saturating_mul(16);
        self.remaining = self.remaining.checked_sub(cost).ok_or_else(|| {
            rej(
                RuleId::LimitsExceeded,
                path,
                "lp-farkas exact arithmetic work budget exceeded",
            )
        })?;
        Ok(())
    }

    fn operands(&mut self, a: &Rational, b: &Rational, path: &str) -> Result<(), RuleRejection> {
        let ab = a.num().bit_len().max(a.den().bit_len());
        let bb = b.num().bit_len().max(b.den().bit_len());
        self.charge(ab.saturating_add(bb).div_ceil(32), path)
    }

    fn checked(
        &self,
        value: Result<Rational, ArithError>,
        path: &str,
    ) -> Result<Rational, RuleRejection> {
        let value = value.map_err(|e| arith_err(e, path))?;
        value
            .num()
            .check_limit(self.bits)
            .map_err(|e| arith_err(e, path))?;
        value
            .den()
            .check_limit(self.bits)
            .map_err(|e| arith_err(e, path))?;
        Ok(value)
    }

    pub(super) fn parse(
        &mut self,
        value: &JsonValue,
        path: &str,
    ) -> Result<Rational, RuleRejection> {
        let text = value.as_str().ok_or_else(|| {
            rej(
                RuleId::NumRationalForm,
                path,
                "expected a strict rational slash string",
            )
        })?;
        self.charge(text.len().saturating_mul(4).div_ceil(32), path)?;
        let (num_s, den_s, frac) = match text.split_once('/') {
            Some((n, d)) => (n, d, true),
            None => (text, "1", false),
        };
        let parse_int = |s| {
            BigInt::parse_strict_with_limit(s, self.bits).map_err(|e| match e {
                ArithError::LimitsExceeded { .. } => arith_err(e, path),
                _ => rej(RuleId::NumRationalForm, path, e.to_string()),
            })
        };
        let (num, den) = (parse_int(num_s)?, parse_int(den_s)?);
        ensure!(den.is_positive() && !(frac && den.is_one()) && num.gcd(&den).map_err(|e| arith_err(e, path))?.is_one() =>
            NumRationalForm, path,
            "rational must be reduced with a positive denominator, and whole numbers must omit /1");
        self.checked(Rational::new(num, den), path)
    }

    pub(super) fn add(
        &mut self,
        a: &Rational,
        b: &Rational,
        path: &str,
    ) -> Result<Rational, RuleRejection> {
        self.operands(a, b, path)?;
        let res = (|| -> Result<Rational, ArithError> {
            let g = a.den().gcd(b.den())?;
            let ((ad, _), (bd, _)) = (a.den().div_rem_trunc(&g)?, b.den().div_rem_trunc(&g)?);
            let (l, r) = (
                a.num().mul_with_limit(&bd, self.bits)?,
                b.num().mul_with_limit(&ad, self.bits)?,
            );
            Rational::new(
                l.add_with_limit(&r, self.bits)?,
                ad.mul_with_limit(b.den(), self.bits)?,
            )
        })();
        self.checked(res, path)
    }

    pub(super) fn mul(
        &mut self,
        a: &Rational,
        b: &Rational,
        path: &str,
    ) -> Result<Rational, RuleRejection> {
        self.operands(a, b, path)?;
        let res = (|| -> Result<Rational, ArithError> {
            let (lg, rg) = (a.num().gcd(b.den())?, b.num().gcd(a.den())?);
            let ((an, _), (bd, _)) = (a.num().div_rem_trunc(&lg)?, b.den().div_rem_trunc(&lg)?);
            let ((bn, _), (ad, _)) = (b.num().div_rem_trunc(&rg)?, a.den().div_rem_trunc(&rg)?);
            Rational::new(
                an.mul_with_limit(&bn, self.bits)?,
                ad.mul_with_limit(&bd, self.bits)?,
            )
        })();
        self.checked(res, path)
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
            .map(|(i, v)| self.parse(v, &format!("{path}[{i}]")))
            .collect()
    }
}

pub(super) fn validate_ports(
    ports: &[JsonValue],
    indexed_empty_path: bool,
) -> Result<(), RuleRejection> {
    let mut seen = BTreeSet::new();
    for (i, port) in ports.iter().enumerate() {
        let name = port.as_str().filter(|s| !s.is_empty()).ok_or_else(|| {
            let p = if indexed_empty_path {
                format!("proof.payload.ports_ordered[{i}]")
            } else {
                "proof.payload.ports_ordered".into()
            };
            rej(RuleId::SchemaFieldType, p, "ports must be nonempty strings")
        })?;
        ensure!(seen.insert(name) => SchemaFieldType, "proof.payload.ports_ordered", "ports must be unique");
    }
    Ok(())
}

pub(super) fn parse_matrix_and_support(
    rows: &[JsonValue],
    n: usize,
    multipliers: &[Rational],
    capacities: &[Rational],
    floors: &[Rational],
    work: &mut ExactWork,
) -> Result<(Vec<Rational>, Rational), RuleRejection> {
    let mut matrix = Vec::with_capacity(rows.len());
    for (i, row) in rows.iter().enumerate() {
        let path = format!("proof.payload.matrix[{i}]");
        let vals = row.as_arr().filter(|r| r.len() == n).ok_or_else(|| {
            rej(
                RuleId::SchemaFieldType,
                &path,
                "matrix column count must match the ports",
            )
        })?;
        matrix.push(work.vector(vals, &path)?);
    }
    for i in 0..n {
        let path = format!("proof.payload.force_floors_newton[{i}]");
        ensure!(!floors[i].is_negative() && !capacities[i].is_negative() && !work.sub(&floors[i], &capacities[i], &path)?.is_positive() =>
            LpFarkasBoundsQuery, path, "force box requires 0 <= floor <= capacity");
    }
    let mut z = vec![Rational::zero(); n];
    for (row, mult) in matrix.iter().zip(multipliers) {
        for (col, coeff) in row.iter().enumerate() {
            let term = work.mul(coeff, mult, "proof.payload.matrix")?;
            z[col] = work.add(&z[col], &term, "proof.payload.matrix")?;
        }
    }
    let mut beta = Rational::zero();
    for i in 0..n {
        let bound = if z[i].is_negative() {
            &floors[i]
        } else {
            &capacities[i]
        };
        let term = work.mul(&z[i], bound, "proof.payload.capacities_newton")?;
        beta = work.add(&beta, &term, "proof.payload.capacities_newton")?;
    }
    Ok((z, beta))
}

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
    ensure!(required(payload, "schema", "proof.payload.schema")?.as_str() == Some(PAYLOAD_SCHEMA) =>
        SchemaUnknown, "proof.payload.schema", "unknown lp-farkas payload schema");
    ensure!(required(payload, "authority", "proof.payload.authority")?.as_str() == Some(AUTHORITY) =>
        LpFarkasAuthority, "proof.payload.authority", "only independent-normal-force is admitted");
    let ports = req_key_arr(payload, "ports_ordered", "proof.payload.ports_ordered")?;
    let rows = req_key_arr(payload, "matrix", "proof.payload.matrix")?;
    let (m, n) = (rows.len(), ports.len());
    ensure!(n <= MAX_DIMENSION && m <= MAX_DIMENSION => LimitsExceeded, "proof.payload.matrix",
        "at most 64 rows and 64 ports are admitted");
    ensure!(n > 0 && m > 0 => SchemaFieldType, "proof.payload.matrix",
        "the fixed system must have at least one row and one port");
    ensure!(m * n + 2 * m + 2 * n <= limits.max_numeric_entries.min(COMPILED_LIMITS.max_numeric_entries) =>
        LimitsExceeded, "proof.payload", "too many rational entries");
    validate_ports(ports, true)?;
    let mut work = ExactWork::new(limits);
    let mut vecs = Vec::with_capacity(4);
    for (key, expected) in [
        ("rhs_newton", m),
        ("capacities_newton", n),
        ("force_floors_newton", n),
        ("multipliers", m),
    ] {
        let path = format!("proof.payload.{key}");
        let vals = req_key_arr(payload, key, &path)?;
        ensure!(vals.len() == expected => SchemaFieldType, path, "vector length does not match system dimensions");
        vecs.push(work.vector(vals, &path)?);
    }
    let (rhs, capacities, floors, multipliers) = (&vecs[0], &vecs[1], &vecs[2], &vecs[3]);
    let (z, beta) = parse_matrix_and_support(rows, n, multipliers, capacities, floors, &mut work)?;
    let mut y_tw = Rational::zero();
    for (mult, target) in multipliers.iter().zip(rhs) {
        let term = work.mul(mult, target, "proof.payload.rhs_newton")?;
        y_tw = work.add(&y_tw, &term, "proof.payload.rhs_newton")?;
    }
    let gap = work.sub(&y_tw, &beta, "proof.payload.multipliers")?;
    ensure!(gap.is_positive() => LpFarkasSeparation, "proof.payload.multipliers",
        format!("strict separation requires y_tw > beta; recomputed y_tw={y_tw}, beta={beta}, gap={gap}"));
    Ok(Separation { z, beta, y_tw, gap })
}

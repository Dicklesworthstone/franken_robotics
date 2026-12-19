//! Exact affine-RHS interval exclusion with a single, constant box-separating dual.

use super::common::{ensure, rational_slash_json, rej, rejected, req_key_arr, required, str_at};
use super::lp_farkas::{
    AUTHORITY, ExactWork, MAX_DIMENSION, PAYLOAD_SCHEMA, bind_profile, bind_raw_statement_fields,
    closed_object, parse_matrix_and_support, validate_ports,
};
use crate::json::JsonValue;
use crate::kinds::registry::{CheckOutcome, CheckVerdict};
use crate::kinds::rules::RuleId;
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;
use crate::schema::{Bundle, Domain, DomainCell, RuleRejection};

pub const PROFILE: &str = "affine-rhs-interval";
pub const DOMAIN_CHART: &str = "affine box linear system";
pub const PRIMITIVE_EQUATIONS: &[&str] = &[
    "A*f = rhs_offset + rhs_slope*parameter",
    "force_floors_newton <= f <= capacities_newton",
];
const STATEMENT_KEYS: &[&str] = &[
    "schema",
    "profile",
    "parameter",
    "ports_ordered",
    "matrix",
    "rhs_affine",
    "capacities_newton",
    "force_floors_newton",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntervalEndpoint {
    pub parameter: Rational,
    pub y_tw: Rational,
    pub gap: Rational,
    pub closed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntervalSeparation {
    pub z: Vec<Rational>,
    pub beta: Rational,
    pub endpoints: [IntervalEndpoint; 2],
}

impl IntervalSeparation {
    fn into_json(self) -> JsonValue {
        let ends = self.endpoints.iter().map(|e| {
            JsonValue::Obj(vec![
                ("parameter".into(), rational_slash_json(&e.parameter)),
                ("y_tw".into(), rational_slash_json(&e.y_tw)),
                ("gap".into(), rational_slash_json(&e.gap)),
                ("closed".into(), JsonValue::Bool(e.closed)),
            ])
        });
        JsonValue::Obj(vec![
            (
                "z".into(),
                JsonValue::Arr(self.z.iter().map(rational_slash_json).collect()),
            ),
            ("beta".into(), rational_slash_json(&self.beta)),
            ("endpoints".into(), JsonValue::Arr(ends.collect())),
        ])
    }
}

pub(crate) fn check_bundle(bundle: &Bundle, limits: &Limits) -> CheckOutcome {
    let res = bind_profile(
        bundle,
        limits,
        STATEMENT_KEYS,
        PRIMITIVE_EQUATIONS,
        bind_domain,
    )
    .and_then(|q| {
        recompute_interval(
            &bundle.proof.payload,
            required(&q, "domain", "query.bytes.domain")?,
            limits,
        )
    });
    match res {
        Ok(v) => CheckOutcome {
            verdict: CheckVerdict::Accept,
            path: "proof.payload".into(),
            recomputed_values: Some(v.into_json()),
        },
        Err(e) => rejected(e),
    }
}

pub(crate) fn bind_raw_statement(
    query: &JsonValue,
    payload: &JsonValue,
) -> Result<(), RuleRejection> {
    bind_raw_statement_fields(
        required(query, "statement", "query.bytes.statement")?,
        payload,
        STATEMENT_KEYS,
    )
}

pub(crate) fn validate_domain_shape(domain: &JsonValue, path: &str) -> Result<(), RuleRejection> {
    closed_object(domain, &["chart", "cell"], path)?;
    ensure!(str_at(domain, "chart") == Some(DOMAIN_CHART) => KindOutOfScope, path,
        "affine-RHS exclusion requires the affine box linear system chart");
    let cell_path = format!("{path}.cell");
    let cell = required(domain, "cell", &cell_path)?;
    closed_object(cell, &["lo", "hi", "closed"], &cell_path)?;
    for key in ["lo", "hi"] {
        let ep = format!("{cell_path}.{key}");
        let pair = req_key_arr(cell, key, &ep)?;
        ensure!(pair.len() == 2 && pair.iter().all(|v| v.as_str().is_some()) => KindOutOfScope, &ep,
            "expected one canonical rational pair [numerator, denominator]");
    }
    let cl = req_key_arr(cell, "closed", &format!("{cell_path}.closed"))?;
    ensure!(cl.len() == 2 && cl.iter().all(|v| v.as_bool().is_some()) => KindOutOfScope,
        format!("{cell_path}.closed"), "expected [lower_closed, upper_closed] booleans");
    Ok(())
}

fn pair_matches(value: &JsonValue, number: &Rational) -> bool {
    let (n, d) = number.to_pair_strings();
    value.as_arr().is_some_and(|p| {
        p.len() == 2 && p[0].as_str() == Some(n.as_str()) && p[1].as_str() == Some(d.as_str())
    })
}

fn bind_domain(bundle: &Bundle, domain: &JsonValue) -> Result<(), RuleRejection> {
    validate_domain_shape(domain, "query.bytes.domain")?;
    let cell = required(domain, "cell", "query.bytes.domain.cell")?;
    let cl = req_key_arr(cell, "closed", "query.bytes.domain.cell.closed")?;
    ensure!(
        bundle.domain.chart == DOMAIN_CHART
            && bundle.domain.cell.lo.len() == 1
            && bundle.domain.cell.hi.len() == 1
            && pair_matches(required(cell, "lo", "query.bytes.domain.cell.lo")?, &bundle.domain.cell.lo[0])
            && pair_matches(required(cell, "hi", "query.bytes.domain.cell.hi")?, &bundle.domain.cell.hi[0])
            && bundle.domain.cell.closed.as_deref() == Some(&[(cl[0].as_bool().unwrap_or(false), cl[1].as_bool().unwrap_or(false))])
        => LpFarkasBoundsQuery, "query.bytes.domain",
        "the complete rational interval and endpoint closure must match the claimed domain"
    );
    Ok(())
}

fn parse_pair(
    value: &JsonValue,
    work: &mut ExactWork,
    path: &str,
) -> Result<Rational, RuleRejection> {
    let bad = || {
        rej(
            RuleId::NumRationalForm,
            path,
            "expected a reduced integer pair with positive denominator",
        )
    };
    let pair = value.as_arr().filter(|p| p.len() == 2).ok_or_else(bad)?;
    let (num, den) = (
        pair[0].as_str().ok_or_else(bad)?,
        pair[1].as_str().ok_or_else(bad)?,
    );
    if num.contains('/') || den.contains('/') {
        return Err(bad());
    }
    let scalar = if den == "1" {
        num.to_string()
    } else {
        format!("{num}/{den}")
    };
    work.parse(&JsonValue::Str(scalar), path)
}

fn parse_domain(
    domain: &JsonValue,
    work: &mut ExactWork,
) -> Result<([Rational; 2], [bool; 2]), RuleRejection> {
    validate_domain_shape(domain, "domain")?;
    let cell = required(domain, "cell", "domain.cell")?;
    let endpoints = [
        parse_pair(
            required(cell, "lo", "domain.cell.lo")?,
            work,
            "domain.cell.lo",
        )?,
        parse_pair(
            required(cell, "hi", "domain.cell.hi")?,
            work,
            "domain.cell.hi",
        )?,
    ];
    let cl = req_key_arr(cell, "closed", "domain.cell.closed")?;
    let closed = [
        cl[0].as_bool().unwrap_or(false),
        cl[1].as_bool().unwrap_or(false),
    ];
    let width = work.sub(&endpoints[1], &endpoints[0], "domain.cell")?;
    ensure!(!(width.is_negative() || (width.is_zero() && !(closed[0] && closed[1]))) => KindOutOfScope,
        "domain.cell", "the interval is reversed or empty");
    Ok((endpoints, closed))
}

pub(crate) fn parse_bounded_domain(
    domain: &JsonValue,
    limits: &Limits,
) -> Result<Domain, RuleRejection> {
    let ([lo, hi], closed) = parse_domain(domain, &mut ExactWork::new(limits))?;
    Ok(Domain {
        chart: DOMAIN_CHART.into(),
        cell: DomainCell {
            lo: vec![lo],
            hi: vec![hi],
            closed: Some(vec![(closed[0], closed[1])]),
        },
    })
}

fn validate_parameter(payload: &JsonValue) -> Result<(), RuleRejection> {
    let param = required(payload, "parameter", "proof.payload.parameter")?;
    closed_object(param, &["name", "unit"], "proof.payload.parameter")?;
    let name = required(param, "name", "proof.payload.parameter.name")?
        .as_str()
        .unwrap_or("");
    ensure!(!name.is_empty() && name.len() <= 64 && name.as_bytes()[0].is_ascii_alphabetic()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') =>
        KindOutOfScope, "proof.payload.parameter.name", "parameter name must be a bounded ASCII identifier");
    ensure!(matches!(str_at(param, "unit"), Some("1" | "1/m")) => KindOutOfScope,
        "proof.payload.parameter.unit", "only SI dimensionless or inverse-metre parameters are admitted");
    Ok(())
}

pub fn recompute_interval(
    payload: &JsonValue,
    domain: &JsonValue,
    limits: &Limits,
) -> Result<IntervalSeparation, RuleRejection> {
    closed_object(
        payload,
        &[
            "schema",
            "profile",
            "parameter",
            "ports_ordered",
            "matrix",
            "rhs_affine",
            "capacities_newton",
            "force_floors_newton",
            "authority",
            "multipliers",
        ],
        "proof.payload",
    )?;
    ensure!(required(payload, "schema", "proof.payload.schema")?.as_str() == Some(PAYLOAD_SCHEMA) =>
        SchemaUnknown, "proof.payload.schema", "unknown lp-farkas payload schema");
    ensure!(required(payload, "profile", "proof.payload.profile")?.as_str() == Some(PROFILE) =>
        KindOutOfScope, "proof.payload.profile", "unsupported lp-farkas interval profile");
    ensure!(required(payload, "authority", "proof.payload.authority")?.as_str() == Some(AUTHORITY) =>
        LpFarkasAuthority, "proof.payload.authority", "only independent-normal-force is admitted");
    validate_parameter(payload)?;
    let ports = req_key_arr(payload, "ports_ordered", "proof.payload.ports_ordered")?;
    let rows = req_key_arr(payload, "matrix", "proof.payload.matrix")?;
    let (m, n) = (rows.len(), ports.len());
    ensure!(m <= MAX_DIMENSION && n <= MAX_DIMENSION => LimitsExceeded, "proof.payload.matrix",
        "at most 64 rows and 64 ports are admitted");
    ensure!(m > 0 && n > 0 => SchemaFieldType, "proof.payload.matrix",
        "the system must have at least one row and one port");
    ensure!(m * n + 2 * n + 3 * m + 2 <= limits.max_numeric_entries.min(COMPILED_LIMITS.max_numeric_entries) =>
        LimitsExceeded, "proof.payload", "too many rational entries including domain endpoints");
    validate_ports(ports, false)?;
    let affine = required(payload, "rhs_affine", "proof.payload.rhs_affine")?;
    closed_object(affine, &["offset", "slope"], "proof.payload.rhs_affine")?;
    let mut work = ExactWork::new(limits);
    let (parameters, closed) = parse_domain(domain, &mut work)?;
    let mut vecs = Vec::with_capacity(5);
    for (obj, key, expected, prefix) in [
        (affine, "offset", m, "proof.payload.rhs_affine"),
        (affine, "slope", m, "proof.payload.rhs_affine"),
        (payload, "multipliers", m, "proof.payload"),
        (payload, "capacities_newton", n, "proof.payload"),
        (payload, "force_floors_newton", n, "proof.payload"),
    ] {
        let path = format!("{prefix}.{key}");
        let vals = req_key_arr(obj, key, &path)?;
        ensure!(vals.len() == expected => SchemaFieldType, path, "vector length must match system dimensions");
        vecs.push(work.vector(vals, &path)?);
    }
    let (offset, slope, multipliers, capacities, floors) =
        (&vecs[0], &vecs[1], &vecs[2], &vecs[3], &vecs[4]);
    let (z, beta) = parse_matrix_and_support(rows, n, multipliers, capacities, floors, &mut work)?;
    let mut endpoint = |idx: usize| -> Result<IntervalEndpoint, RuleRejection> {
        let parameter = &parameters[idx];
        let mut y_tw = Rational::zero();
        for r in 0..m {
            let term = work.mul(&slope[r], parameter, "proof.payload.rhs_affine.slope")?;
            let rhs = work.add(&offset[r], &term, "proof.payload.rhs_affine")?;
            let prod = work.mul(&multipliers[r], &rhs, "proof.payload.multipliers")?;
            y_tw = work.add(&y_tw, &prod, "proof.payload.multipliers")?;
        }
        let gap = work.sub(&y_tw, &beta, "proof.payload.multipliers")?;
        Ok(IntervalEndpoint {
            parameter: parameter.clone(),
            y_tw,
            gap,
            closed: closed[idx],
        })
    };
    let endpoints = [endpoint(0)?, endpoint(1)?];
    ensure!(
        !endpoints.iter().any(|v| v.gap.is_negative() || (v.gap.is_zero() && v.closed))
            && endpoints.iter().any(|v| v.gap.is_positive())
        => LpFarkasSeparation, "proof.payload.multipliers",
        "affine gap must be nonnegative at both ends, positive at every closed end, and positive at least at one end"
    );
    Ok(IntervalSeparation { z, beta, endpoints })
}

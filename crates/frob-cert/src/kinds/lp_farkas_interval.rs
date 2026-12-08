//! Exact affine-RHS interval exclusion with a single, constant box-separating dual.
//!
//! The admitted system is A*f = offset + slope*t with fixed A, force bounds and
//! multipliers. Its support beta is constant, so y*w(t)-beta is structurally
//! affine. Nonnegative endpoint gaps prove positivity in the interval interior
//! when at least one endpoint gap is positive; a zero endpoint is admitted only
//! when it is open. No finite sampling or assumed parameter-dependent dual is used.
//! Domain ingress has a separate bounded parsing pass, and the complete checker
//! meters its own endpoint parsing and all subsequent proof arithmetic together.
//! Both passes honor caller bit limits and an eight-million-unit work ceiling.

use std::collections::BTreeSet;

use super::lp_farkas::{
    AUTHORITY, ExactWork, MAX_DIMENSION, PAYLOAD_SCHEMA, array, bind_profile,
    bind_raw_statement_fields, closed_object, rational_json, rejected, required,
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
        JsonValue::Obj(vec![
            (
                "z".to_string(),
                JsonValue::Arr(self.z.iter().map(rational_json).collect()),
            ),
            ("beta".to_string(), rational_json(&self.beta)),
            (
                "endpoints".to_string(),
                JsonValue::Arr(
                    self.endpoints
                        .iter()
                        .map(|endpoint| {
                            JsonValue::Obj(vec![
                                ("parameter".to_string(), rational_json(&endpoint.parameter)),
                                ("y_tw".to_string(), rational_json(&endpoint.y_tw)),
                                ("gap".to_string(), rational_json(&endpoint.gap)),
                                ("closed".to_string(), JsonValue::Bool(endpoint.closed)),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }
}

pub(crate) fn check_bundle(bundle: &Bundle, limits: &Limits) -> CheckOutcome {
    let result = bind_profile(
        bundle,
        limits,
        STATEMENT_KEYS,
        PRIMITIVE_EQUATIONS,
        bind_domain,
    )
    .and_then(|query| {
        let domain = required(&query, "domain", "query.bytes.domain")?;
        recompute_interval(&bundle.proof.payload, domain, limits)
    });
    match result {
        Ok(values) => CheckOutcome {
            verdict: CheckVerdict::Accept,
            path: "proof.payload".to_string(),
            recomputed_values: Some(values.into_json()),
        },
        Err(error) => rejected(error),
    }
}

/// Bind every mathematical-system field before domain ingress does arithmetic.
/// The full checker subsequently binds claim scope, authority and definitions.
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

fn domain_error(path: &str, message: &str) -> RuleRejection {
    RuleRejection::new(RuleId::KindOutOfScope, path, message)
}

/// Cheap closed-shape validation. No integer parsing or rational operations occur.
pub(crate) fn validate_domain_shape(domain: &JsonValue, path: &str) -> Result<(), RuleRejection> {
    closed_object(domain, &["chart", "cell"], path)?;
    if domain.get("chart").and_then(JsonValue::as_str) != Some(DOMAIN_CHART) {
        return Err(domain_error(
            path,
            "affine-RHS exclusion requires the affine box linear system chart",
        ));
    }
    let cell_path = format!("{path}.cell");
    let cell = required(domain, "cell", &cell_path)?;
    closed_object(cell, &["lo", "hi", "closed"], &cell_path)?;
    for key in ["lo", "hi"] {
        let endpoint_path = format!("{cell_path}.{key}");
        let pair = array(cell, key, &endpoint_path)?;
        if pair.len() != 2 || !pair.iter().all(|value| value.as_str().is_some()) {
            return Err(domain_error(
                &endpoint_path,
                "expected one canonical rational pair [numerator, denominator]",
            ));
        }
    }
    let closure = array(cell, "closed", &format!("{cell_path}.closed"))?;
    if closure.len() != 2 || !closure.iter().all(|value| value.as_bool().is_some()) {
        return Err(domain_error(
            &format!("{cell_path}.closed"),
            "expected [lower_closed, upper_closed] booleans",
        ));
    }
    Ok(())
}

fn pair_matches(value: &JsonValue, number: &Rational) -> bool {
    let (numerator, denominator) = number.to_pair_strings();
    value.as_arr().is_some_and(|pair| {
        pair.len() == 2
            && pair[0].as_str() == Some(numerator.as_str())
            && pair[1].as_str() == Some(denominator.as_str())
    })
}

fn bind_domain(bundle: &Bundle, domain: &JsonValue) -> Result<(), RuleRejection> {
    validate_domain_shape(domain, "query.bytes.domain")?;
    let cell = required(domain, "cell", "query.bytes.domain.cell")?;
    let closed = array(cell, "closed", "query.bytes.domain.cell.closed")?;
    if bundle.domain.chart != DOMAIN_CHART
        || bundle.domain.cell.lo.len() != 1
        || bundle.domain.cell.hi.len() != 1
        || !pair_matches(
            required(cell, "lo", "query.bytes.domain.cell.lo")?,
            &bundle.domain.cell.lo[0],
        )
        || !pair_matches(
            required(cell, "hi", "query.bytes.domain.cell.hi")?,
            &bundle.domain.cell.hi[0],
        )
        || bundle.domain.cell.closed.as_deref()
            != Some(&[(
                closed[0].as_bool().unwrap_or(false),
                closed[1].as_bool().unwrap_or(false),
            )])
    {
        return Err(RuleRejection::new(
            RuleId::LpFarkasBoundsQuery,
            "query.bytes.domain",
            "the complete rational interval and endpoint closure must match the claimed domain",
        ));
    }
    Ok(())
}

fn parse_pair(
    value: &JsonValue,
    work: &mut ExactWork,
    path: &str,
) -> Result<Rational, RuleRejection> {
    let invalid = || {
        RuleRejection::new(
            RuleId::NumRationalForm,
            path,
            "expected a reduced integer pair with positive denominator",
        )
    };
    let pair = value
        .as_arr()
        .filter(|pair| pair.len() == 2)
        .ok_or_else(invalid)?;
    let numerator = pair[0].as_str().ok_or_else(invalid)?;
    let denominator = pair[1].as_str().ok_or_else(invalid)?;
    if numerator.contains('/') || denominator.contains('/') {
        return Err(invalid());
    }
    // Preserve the distinct pair grammar: [p,1] is a valid whole rational,
    // whereas the scalar slash grammar deliberately rejects p/1.
    let scalar = if denominator == "1" {
        numerator.to_string()
    } else {
        format!("{numerator}/{denominator}")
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
    let closure = array(cell, "closed", "domain.cell.closed")?;
    let closed = [
        closure[0].as_bool().unwrap_or(false),
        closure[1].as_bool().unwrap_or(false),
    ];
    let width = work.sub(&endpoints[1], &endpoints[0], "domain.cell")?;
    if width.is_negative() || (width.is_zero() && !(closed[0] && closed[1])) {
        return Err(domain_error(
            "domain.cell",
            "the interval is reversed or empty",
        ));
    }
    Ok((endpoints, closed))
}

/// Bounded domain ingress for schema validation. Call only after the raw query,
/// payload statement and claimed domain have been bound. This prevents generic
/// rational construction from doing unchecked GCD or endpoint comparison work.
pub(crate) fn parse_bounded_domain(
    domain: &JsonValue,
    limits: &Limits,
) -> Result<Domain, RuleRejection> {
    let mut work = ExactWork::new(limits);
    let ([lo, hi], closed) = parse_domain(domain, &mut work)?;
    Ok(Domain {
        chart: DOMAIN_CHART.to_string(),
        cell: DomainCell {
            lo: vec![lo],
            hi: vec![hi],
            closed: Some(vec![(closed[0], closed[1])]),
        },
    })
}

fn validate_parameter(payload: &JsonValue) -> Result<(), RuleRejection> {
    let parameter = required(payload, "parameter", "proof.payload.parameter")?;
    closed_object(parameter, &["name", "unit"], "proof.payload.parameter")?;
    let name = required(parameter, "name", "proof.payload.parameter.name")?
        .as_str()
        .unwrap_or("");
    if name.is_empty()
        || name.len() > 64
        || !name.as_bytes()[0].is_ascii_alphabetic()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err(domain_error(
            "proof.payload.parameter.name",
            "parameter name must be a bounded ASCII identifier",
        ));
    }
    if !matches!(
        parameter.get("unit").and_then(JsonValue::as_str),
        Some("1" | "1/m")
    ) {
        return Err(domain_error(
            "proof.payload.parameter.unit",
            "only SI dimensionless or inverse-metre parameters are admitted",
        ));
    }
    Ok(())
}

/// Independently check the structurally affine RHS on one exact rational interval.
/// Direct callers supply the raw domain; complete bundles additionally bind it to
/// the embedded query before entering this function.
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
    if required(payload, "schema", "proof.payload.schema")?.as_str() != Some(PAYLOAD_SCHEMA) {
        return Err(RuleRejection::new(
            RuleId::SchemaUnknown,
            "proof.payload.schema",
            "unknown lp-farkas payload schema",
        ));
    }
    if required(payload, "profile", "proof.payload.profile")?.as_str() != Some(PROFILE) {
        return Err(domain_error(
            "proof.payload.profile",
            "unsupported lp-farkas interval profile",
        ));
    }
    if required(payload, "authority", "proof.payload.authority")?.as_str() != Some(AUTHORITY) {
        return Err(RuleRejection::new(
            RuleId::LpFarkasAuthority,
            "proof.payload.authority",
            "only independent-normal-force is admitted",
        ));
    }
    validate_parameter(payload)?;
    let ports = array(payload, "ports_ordered", "proof.payload.ports_ordered")?;
    let rows = array(payload, "matrix", "proof.payload.matrix")?;
    let (m, n) = (rows.len(), ports.len());
    if m > MAX_DIMENSION || n > MAX_DIMENSION {
        return Err(RuleRejection::new(
            RuleId::LimitsExceeded,
            "proof.payload.matrix",
            "at most 64 rows and 64 ports are admitted",
        ));
    }
    if m == 0 || n == 0 {
        return Err(RuleRejection::new(
            RuleId::SchemaFieldType,
            "proof.payload.matrix",
            "the system must have at least one row and one port",
        ));
    }
    let entries = m * n + 2 * n + 3 * m + 2;
    if entries
        > limits
            .max_numeric_entries
            .min(COMPILED_LIMITS.max_numeric_entries)
    {
        return Err(RuleRejection::new(
            RuleId::LimitsExceeded,
            "proof.payload",
            "too many rational entries including domain endpoints",
        ));
    }
    let mut names = BTreeSet::new();
    for port in ports {
        let name = port
            .as_str()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| {
                RuleRejection::new(
                    RuleId::SchemaFieldType,
                    "proof.payload.ports_ordered",
                    "ports must be nonempty strings",
                )
            })?;
        if !names.insert(name) {
            return Err(RuleRejection::new(
                RuleId::SchemaFieldType,
                "proof.payload.ports_ordered",
                "ports must be unique",
            ));
        }
    }
    let affine = required(payload, "rhs_affine", "proof.payload.rhs_affine")?;
    closed_object(affine, &["offset", "slope"], "proof.payload.rhs_affine")?;
    let mut work = ExactWork::new(limits);
    let (parameters, closed) = parse_domain(domain, &mut work)?;
    let mut vectors = Vec::with_capacity(5);
    for (object, key, expected, prefix) in [
        (affine, "offset", m, "proof.payload.rhs_affine"),
        (affine, "slope", m, "proof.payload.rhs_affine"),
        (payload, "multipliers", m, "proof.payload"),
        (payload, "capacities_newton", n, "proof.payload"),
        (payload, "force_floors_newton", n, "proof.payload"),
    ] {
        let path = format!("{prefix}.{key}");
        let values = array(object, key, &path)?;
        if values.len() != expected {
            return Err(RuleRejection::new(
                RuleId::SchemaFieldType,
                path,
                "vector length must match system dimensions",
            ));
        }
        vectors.push(work.vector(values, &path)?);
    }
    let (offset, slope, multipliers, capacities, floors) = (
        &vectors[0],
        &vectors[1],
        &vectors[2],
        &vectors[3],
        &vectors[4],
    );
    let mut matrix = Vec::with_capacity(m);
    for (index, row) in rows.iter().enumerate() {
        let path = format!("proof.payload.matrix[{index}]");
        let values = row.as_arr().filter(|row| row.len() == n).ok_or_else(|| {
            RuleRejection::new(
                RuleId::SchemaFieldType,
                &path,
                "matrix column count must match the ports",
            )
        })?;
        matrix.push(work.vector(values, &path)?);
    }
    for i in 0..n {
        if capacities[i].is_negative()
            || floors[i].is_negative()
            || work
                .sub(
                    &floors[i],
                    &capacities[i],
                    "proof.payload.force_floors_newton",
                )?
                .is_positive()
        {
            return Err(RuleRejection::new(
                RuleId::LpFarkasBoundsQuery,
                "proof.payload.force_floors_newton",
                "force box requires 0 <= floor <= capacity",
            ));
        }
    }
    let mut z = vec![Rational::zero(); n];
    for (row, multiplier) in matrix.iter().zip(multipliers) {
        for (column, coefficient) in row.iter().enumerate() {
            let term = work.mul(coefficient, multiplier, "proof.payload.matrix")?;
            z[column] = work.add(&z[column], &term, "proof.payload.matrix")?;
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
    let mut endpoint = |index: usize| -> Result<IntervalEndpoint, RuleRejection> {
        let parameter = &parameters[index];
        let mut y_tw = Rational::zero();
        for row in 0..m {
            let term = work.mul(&slope[row], parameter, "proof.payload.rhs_affine.slope")?;
            let rhs = work.add(&offset[row], &term, "proof.payload.rhs_affine")?;
            let product = work.mul(&multipliers[row], &rhs, "proof.payload.multipliers")?;
            y_tw = work.add(&y_tw, &product, "proof.payload.multipliers")?;
        }
        let gap = work.sub(&y_tw, &beta, "proof.payload.multipliers")?;
        Ok(IntervalEndpoint {
            parameter: parameter.clone(),
            y_tw,
            gap,
            closed: closed[index],
        })
    };
    let endpoints = [endpoint(0)?, endpoint(1)?];
    if endpoints
        .iter()
        .any(|value| value.gap.is_negative() || (value.gap.is_zero() && value.closed))
        || !endpoints.iter().any(|value| value.gap.is_positive())
    {
        return Err(RuleRejection::new(
            RuleId::LpFarkasSeparation,
            "proof.payload.multipliers",
            "affine gap must be nonnegative at both ends, positive at every closed end, and positive at least at one end",
        ));
    }
    Ok(IntervalSeparation { z, beta, endpoints })
}

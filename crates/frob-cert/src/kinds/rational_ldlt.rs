//! Independent exact positive-definiteness checker (BD-027).

use super::common::{
    closed, ensure, rational_slash_json, rej, rejected, req_arr, required, same_canon, str_at,
};
use crate::bigint::ArithError;
use crate::json::{JsonValue, parse_canonical};
use crate::kinds::registry::{CheckOutcome, CheckVerdict, Checker};
use crate::kinds::rules::RuleId;
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;
use crate::schema::{Bundle, RuleRejection};

pub const PAYLOAD_SCHEMA: &str = "frob.cert.payload.rational-ldlt/1";
pub const CLAIM: &str = "symmetric with positive pivots";
pub const MAX_MATRIX_DIMENSION: usize = 64;
pub const PRIMITIVE_EQUATIONS: &[&str] = &[
    "A = transpose(A)",
    "A = L*diag(d)*transpose(L)",
    "diag(L) = 1",
    "d > 0",
];

const UNKNOWN_MSG: &str = "field is not part of the rational-ldlt fixed-instance profile";

pub(crate) struct RationalLdltChecker;
pub(crate) static CHECKER: RationalLdltChecker = RationalLdltChecker;

impl Checker for RationalLdltChecker {
    fn kind(&self) -> &'static str {
        "rational-ldlt"
    }
    fn version(&self) -> u32 {
        1
    }

    fn check(&self, payload: &JsonValue) -> CheckVerdict {
        match recompute_pivots(payload, &COMPILED_LIMITS) {
            Ok(_) => CheckVerdict::Accept,
            Err(e) => rejected(e).verdict,
        }
    }

    fn check_bundle(&self, bundle: &Bundle, limits: &Limits) -> CheckOutcome {
        match bind_statement(bundle, limits)
            .and_then(|()| recompute_pivots(&bundle.proof.payload, limits))
        {
            Ok(pivots) => CheckOutcome {
                verdict: CheckVerdict::Accept,
                path: "proof.payload".into(),
                recomputed_values: Some(JsonValue::Obj(vec![(
                    "pivots".into(),
                    JsonValue::Arr(pivots.iter().map(rational_slash_json).collect()),
                )])),
            },
            Err(e) => rejected(e),
        }
    }
}

fn bind_statement(bundle: &Bundle, limits: &Limits) -> Result<(), RuleRejection> {
    ensure!(
        bundle.claim.kind == "kernel-identity"
            && bundle.claim.quantifiers.is_empty()
            && bundle.claim.horizon == "none"
            && bundle.claim.cost_bounds.is_none()
            && bundle.claim.unresolved_mass.is_none()
            && bundle.lineage.alpha_spend.is_empty()
        => KindOutOfScope, "claim",
        "rational-ldlt v1 requires kernel-identity, no quantifiers, cost, mass or alpha spending, and horizon 'none'"
    );
    ensure!(
        bundle.proof.side_conditions.is_empty()
            && bundle.proof.required_side_conditions.is_empty()
            && bundle.proof.primitive_equations.iter().map(String::as_str).eq(PRIMITIVE_EQUATIONS.iter().copied())
        => SideConditionRejected, "proof.primitive_equations",
        "expected the fixed LDL transpose relations, without auxiliary side-condition proofs"
    );
    let query = parse_canonical(bundle.query.bytes.as_bytes(), limits).map_err(|e| {
        rej(
            RuleId::QueryMismatch,
            "query.bytes",
            format!("query must be canonical: {e}"),
        )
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
        UNKNOWN_MSG,
    )?;
    ensure!(str_at(&query, "schema") == Some("frob.kernel.query/1") && str_at(&query, "model") == Some(bundle.plant.model.as_str()) =>
        QueryMismatch, "query.bytes", "expected a frob.kernel.query/1 statement for the declared plant.model");
    let statement = required(&query, "statement", "query.bytes.statement")?;
    closed(
        statement,
        &["claim", "matrix", "schema"],
        "query.bytes.statement",
        UNKNOWN_MSG,
    )?;
    ensure!(str_at(statement, "schema") == Some(PAYLOAD_SCHEMA) => QueryMismatch,
        "query.bytes.statement.schema", "query statement must name the rational-ldlt payload schema");
    for key in ["claim", "matrix"] {
        let pv = required(&bundle.proof.payload, key, &format!("proof.payload.{key}"))?;
        let sv = required(statement, key, &format!("query.bytes.statement.{key}"))?;
        ensure!(same_canon(pv, sv) => QueryMismatch, format!("proof.payload.{key}"),
            "payload does not match the matrix property in the embedded query");
    }
    Ok(())
}

fn arith_err(e: ArithError, path: &str) -> RuleRejection {
    rej(
        RuleId::parse(e.rule()).unwrap_or(RuleId::NumRationalForm),
        path,
        e.to_string(),
    )
}

fn checked(
    v: Result<Rational, ArithError>,
    limits: &Limits,
    path: &str,
) -> Result<Rational, RuleRejection> {
    let v = v.map_err(|e| arith_err(e, path))?;
    let limit = limits.max_bigint_bits.min(COMPILED_LIMITS.max_bigint_bits);
    v.num().check_limit(limit).map_err(|e| arith_err(e, path))?;
    v.den().check_limit(limit).map_err(|e| arith_err(e, path))?;
    Ok(v)
}

/// Independently recompute the positive pivots. Supplied pivots are annotations only.
pub fn recompute_pivots(
    payload: &JsonValue,
    limits: &Limits,
) -> Result<Vec<Rational>, RuleRejection> {
    closed(
        payload,
        &["claim", "matrix", "pivots"],
        "proof.payload",
        UNKNOWN_MSG,
    )?;
    ensure!(required(payload, "claim", "proof.payload.claim")?.as_str() == Some(CLAIM) =>
        RationalLdltCheckFailed, "proof.payload.claim", "only 'symmetric with positive pivots' is supported");
    let rows = req_arr(
        required(payload, "matrix", "proof.payload.matrix")?,
        "proof.payload.matrix",
    )?;
    let n = rows.len();
    ensure!(n > 0 => RationalLdltCheckFailed, "proof.payload.matrix", "matrix must be nonempty");
    ensure!(n <= MAX_MATRIX_DIMENSION => LimitsExceeded, "proof.payload.matrix",
        format!("matrix dimension {n} exceeds fixed exact-elimination limit {MAX_MATRIX_DIMENSION}"));
    let annotations = payload
        .get("pivots")
        .map(|v| req_arr(v, "proof.payload.pivots"))
        .transpose()?;
    let count = (n * n).saturating_add(annotations.map_or(0, <[JsonValue]>::len));
    ensure!(count <= limits.max_numeric_entries.min(COMPILED_LIMITS.max_numeric_entries) =>
        LimitsExceeded, "proof.payload.matrix", "too many rational entries");
    let mut matrix = Vec::with_capacity(n);
    for (i, row) in rows.iter().enumerate() {
        let path = format!("proof.payload.matrix[{i}]");
        let entries = req_arr(row, &path)?;
        ensure!(entries.len() == n => RationalLdltCheckFailed, path, "matrix must be square");
        let mut parsed = Vec::with_capacity(n);
        for (j, entry) in entries.iter().enumerate() {
            parsed.push(checked(
                entry.parse_rational_slash(),
                limits,
                &format!("{path}[{j}]"),
            )?);
        }
        matrix.push(parsed);
    }
    if let Some(pivots) = annotations {
        ensure!(pivots.len() == n => SchemaFieldType, "proof.payload.pivots",
            "annotated pivot count must equal matrix dimension");
        for (i, pivot) in pivots.iter().enumerate() {
            checked(
                pivot.parse_rational_slash(),
                limits,
                &format!("proof.payload.pivots[{i}]"),
            )?;
        }
    }
    for i in 0..n {
        for j in 0..i {
            ensure!(matrix[i][j] == matrix[j][i] => RationalLdltCheckFailed,
                format!("proof.payload.matrix[{i}][{j}]"),
                format!("matrix is asymmetric at ({i}, {j}) and ({j}, {i})"));
        }
    }
    let mut pivots: Vec<Rational> = Vec::with_capacity(n);
    for k in 0..n {
        let path = format!("proof.payload.matrix[{k}][{k}]");
        let mut pivot = matrix[k][k].clone();
        for (j, d) in pivots.iter().enumerate() {
            let sq = checked(matrix[k][j].mul(&matrix[k][j]), limits, &path)?;
            pivot = checked(
                pivot.sub(&checked(sq.mul(d), limits, &path)?),
                limits,
                &path,
            )?;
        }
        ensure!(pivot.is_positive() => RationalLdltCheckFailed, path,
            format!("pivot {k} is {pivot}; strictly positive pivots are required"));
        for i in k + 1..n {
            let path = format!("proof.payload.matrix[{i}][{k}]");
            let mut num = matrix[i][k].clone();
            for (j, d) in pivots.iter().enumerate() {
                let prod = checked(matrix[i][j].mul(&matrix[k][j]), limits, &path)?;
                num = checked(
                    num.sub(&checked(prod.mul(d), limits, &path)?),
                    limits,
                    &path,
                )?;
            }
            matrix[i][k] = checked(num.div(&pivot), limits, &path)?;
        }
        pivots.push(pivot);
    }
    Ok(pivots)
}

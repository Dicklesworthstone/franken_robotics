//! Independent exact positive-definiteness checker (BD-027).

use super::common::{
    QUERY_KEYS, Recompute, arr_at, closed as closed_with, embedded_query, ensure, obj,
    only_equations, plain_claim, rational_slashes_json, req_arr, required, same_canon, str_at,
    within_bits,
};
use crate::json::JsonValue;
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

impl Recompute for RationalLdltChecker {
    const KIND: &'static str = "rational-ldlt";
    fn payload(payload: &JsonValue) -> Result<(), RuleRejection> {
        recompute_pivots(payload, &COMPILED_LIMITS).map(drop)
    }
    fn bundle(bundle: &Bundle, limits: &Limits) -> Result<JsonValue, RuleRejection> {
        bind_statement(bundle, limits)?;
        let pivots = recompute_pivots(&bundle.proof.payload, limits)?;
        Ok(obj([("pivots", rational_slashes_json(&pivots))]))
    }
}

fn closed(value: &JsonValue, keys: &[&str], path: &str) -> Result<(), RuleRejection> {
    closed_with(value, keys, path, UNKNOWN_MSG)
}

fn bind_statement(bundle: &Bundle, limits: &Limits) -> Result<(), RuleRejection> {
    ensure!(plain_claim(bundle, "kernel-identity", "none", &[]) => KindOutOfScope, "claim",
        "rational-ldlt v1 requires kernel-identity, no quantifiers, cost, mass or alpha spending, and horizon 'none'");
    ensure!(only_equations(bundle, PRIMITIVE_EQUATIONS) => SideConditionRejected, "proof.primitive_equations",
        "expected the fixed LDL transpose relations, without auxiliary side-condition proofs");
    let query = embedded_query(bundle, limits, "query must be canonical: ")?;
    closed(&query, QUERY_KEYS, "query.bytes")?;
    ensure!(str_at(&query, "schema") == Some("frob.kernel.query/1") && str_at(&query, "model") == Some(bundle.plant.model.as_str()) =>
        QueryMismatch, "query.bytes", "expected a frob.kernel.query/1 statement for the declared plant.model");
    let statement = required(&query, "statement", "query.bytes.statement")?;
    closed(
        statement,
        &["claim", "matrix", "schema"],
        "query.bytes.statement",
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

/// Independently recompute the positive pivots. Supplied pivots are annotations only.
pub fn recompute_pivots(
    payload: &JsonValue,
    limits: &Limits,
) -> Result<Vec<Rational>, RuleRejection> {
    closed(payload, &["claim", "matrix", "pivots"], "proof.payload")?;
    ensure!(required(payload, "claim", "proof.payload.claim")?.as_str() == Some(CLAIM) =>
        RationalLdltCheckFailed, "proof.payload.claim", "only 'symmetric with positive pivots' is supported");
    let bits = limits.max_bigint_bits.min(COMPILED_LIMITS.max_bigint_bits);
    let rows = arr_at(payload, "matrix", "proof.payload")?;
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
            let path = format!("{path}[{j}]");
            parsed.push(within_bits(entry.parse_rational_slash(), bits, &path)?);
        }
        matrix.push(parsed);
    }
    if let Some(pivots) = annotations {
        ensure!(pivots.len() == n => SchemaFieldType, "proof.payload.pivots",
            "annotated pivot count must equal matrix dimension");
        for (i, pivot) in pivots.iter().enumerate() {
            let path = format!("proof.payload.pivots[{i}]");
            within_bits(pivot.parse_rational_slash(), bits, &path)?;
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
            let sq = within_bits(matrix[k][j].mul(&matrix[k][j]), bits, &path)?;
            let term = within_bits(sq.mul(d), bits, &path)?;
            pivot = within_bits(pivot.sub(&term), bits, &path)?;
        }
        ensure!(pivot.is_positive() => RationalLdltCheckFailed, path,
            format!("pivot {k} is {pivot}; strictly positive pivots are required"));
        for i in k + 1..n {
            let path = format!("proof.payload.matrix[{i}][{k}]");
            let mut num = matrix[i][k].clone();
            for (j, d) in pivots.iter().enumerate() {
                let prod = within_bits(matrix[i][j].mul(&matrix[k][j]), bits, &path)?;
                let term = within_bits(prod.mul(d), bits, &path)?;
                num = within_bits(num.sub(&term), bits, &path)?;
            }
            matrix[i][k] = within_bits(num.div(&pivot), bits, &path)?;
        }
        pivots.push(pivot);
    }
    Ok(pivots)
}

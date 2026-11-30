//! Independent exact positive-definiteness checker (BD-027).
//!
//! Version 1 checks a fixed matrix, with strictly positive pivots and no pivoting.
//! The matrix statement is bound to the embedded query before any bundle accepts.

use crate::bigint::ArithError;
use crate::json::{JsonValue, parse_canonical, serialize_canonical};
use crate::kinds::registry::{CheckOutcome, CheckVerdict, Checker};
use crate::kinds::rules::RuleId;
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;
use crate::schema::{Bundle, RuleRejection};

pub const PAYLOAD_SCHEMA: &str = "frob.cert.payload.rational-ldlt/1";
pub const CLAIM: &str = "symmetric with positive pivots";
/// Bounds cubic exact elimination independently of the JSON entry limit.
pub const MAX_MATRIX_DIMENSION: usize = 64;
/// The fixed-instance profile's primitive relations. The matrix is the typed input.
pub const PRIMITIVE_EQUATIONS: &[&str] = &[
    "A = transpose(A)",
    "A = L*diag(d)*transpose(L)",
    "diag(L) = 1",
    "d > 0",
];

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
        let result = bind_statement(bundle, limits)
            .and_then(|()| recompute_pivots(&bundle.proof.payload, limits));
        match result {
            Ok(pivots) => CheckOutcome {
                verdict: CheckVerdict::Accept,
                path: "proof.payload".to_string(),
                recomputed_values: Some(JsonValue::Obj(vec![(
                    "pivots".to_string(),
                    JsonValue::Arr(
                        pivots
                            .iter()
                            .map(|p| JsonValue::Str(p.to_slash_string()))
                            .collect(),
                    ),
                )])),
            },
            Err(e) => rejected(e),
        }
    }
}

fn rejected(e: RuleRejection) -> CheckOutcome {
    CheckOutcome {
        verdict: CheckVerdict::Reject {
            rule: e.rule,
            refusal: e.refusal,
            repairs: &[],
            message: e.message,
        },
        path: e.path,
        recomputed_values: None,
    }
}

fn closed_object(value: &JsonValue, keys: &[&str], path: &str) -> Result<(), RuleRejection> {
    let entries = value
        .as_obj()
        .ok_or_else(|| RuleRejection::new(RuleId::SchemaFieldType, path, "expected an object"))?;
    for (i, (key, _)) in entries.iter().enumerate() {
        if !keys.contains(&key.as_str()) {
            return Err(RuleRejection::new(
                RuleId::SchemaUnknownField,
                format!("{path}.{key}"),
                "field is not part of the rational-ldlt fixed-instance profile",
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

fn bind_statement(bundle: &Bundle, limits: &Limits) -> Result<(), RuleRejection> {
    if bundle.claim.kind != "kernel-identity"
        || !bundle.claim.quantifiers.is_empty()
        || bundle.claim.horizon != "none"
        || bundle.claim.cost_bounds.is_some()
        || bundle.claim.unresolved_mass.is_some()
        || !bundle.lineage.alpha_spend.is_empty()
    {
        return Err(RuleRejection::new(
            RuleId::KindOutOfScope,
            "claim",
            "rational-ldlt v1 requires kernel-identity, no quantifiers, cost, mass or alpha spending, and horizon 'none'",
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
            "expected the fixed LDL transpose relations, without auxiliary side-condition proofs",
        ));
    }
    let query = parse_canonical(bundle.query.bytes.as_bytes(), limits).map_err(|e| {
        RuleRejection::new(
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
    closed_object(
        statement,
        &["claim", "matrix", "schema"],
        "query.bytes.statement",
    )?;
    if statement.get("schema").and_then(JsonValue::as_str) != Some(PAYLOAD_SCHEMA) {
        return Err(RuleRejection::new(
            RuleId::QueryMismatch,
            "query.bytes.statement.schema",
            "query statement must name the rational-ldlt payload schema",
        ));
    }
    for key in ["claim", "matrix"] {
        let payload_value = required(&bundle.proof.payload, key, &format!("proof.payload.{key}"))?;
        let statement_value = required(statement, key, &format!("query.bytes.statement.{key}"))?;
        if serialize_canonical(payload_value) != serialize_canonical(statement_value) {
            return Err(RuleRejection::new(
                RuleId::QueryMismatch,
                format!("proof.payload.{key}"),
                "payload does not match the matrix property in the embedded query",
            ));
        }
    }
    Ok(())
}

fn arithmetic_error(e: ArithError, path: &str) -> RuleRejection {
    RuleRejection::new(
        RuleId::parse(e.rule()).unwrap_or(RuleId::NumRationalForm),
        path,
        e.to_string(),
    )
}

fn check_bits(value: &Rational, limits: &Limits, path: &str) -> Result<(), RuleRejection> {
    let limit = limits.max_bigint_bits.min(COMPILED_LIMITS.max_bigint_bits);
    value
        .num()
        .check_limit(limit)
        .map_err(|e| arithmetic_error(e, path))?;
    value
        .den()
        .check_limit(limit)
        .map_err(|e| arithmetic_error(e, path))
}

fn checked(
    value: Result<Rational, ArithError>,
    limits: &Limits,
    path: &str,
) -> Result<Rational, RuleRejection> {
    let value = value.map_err(|e| arithmetic_error(e, path))?;
    check_bits(&value, limits, path)?;
    Ok(value)
}

/// Independently recompute the positive pivots. Supplied pivots are annotations only.
/// Quantities use the payload's slash-string encoding, never guessed pair encodings.
pub fn recompute_pivots(
    payload: &JsonValue,
    limits: &Limits,
) -> Result<Vec<Rational>, RuleRejection> {
    closed_object(payload, &["claim", "matrix", "pivots"], "proof.payload")?;
    if required(payload, "claim", "proof.payload.claim")?.as_str() != Some(CLAIM) {
        return Err(RuleRejection::new(
            RuleId::RationalLdltCheckFailed,
            "proof.payload.claim",
            "only 'symmetric with positive pivots' is supported",
        ));
    }
    let rows = required(payload, "matrix", "proof.payload.matrix")?
        .as_arr()
        .ok_or_else(|| {
            RuleRejection::new(
                RuleId::SchemaFieldType,
                "proof.payload.matrix",
                "matrix must be an array of rows",
            )
        })?;
    let n = rows.len();
    if n == 0 {
        return Err(RuleRejection::new(
            RuleId::RationalLdltCheckFailed,
            "proof.payload.matrix",
            "matrix must be nonempty",
        ));
    }
    if n > MAX_MATRIX_DIMENSION {
        return Err(RuleRejection::new(
            RuleId::LimitsExceeded,
            "proof.payload.matrix",
            format!(
                "matrix dimension {n} exceeds fixed exact-elimination limit {MAX_MATRIX_DIMENSION}"
            ),
        ));
    }
    let annotations = payload
        .get("pivots")
        .map(|v| {
            v.as_arr().ok_or_else(|| {
                RuleRejection::new(
                    RuleId::SchemaFieldType,
                    "proof.payload.pivots",
                    "pivots must be an array",
                )
            })
        })
        .transpose()?;
    let count = (n * n).saturating_add(annotations.map_or(0, |v| v.len()));
    if count
        > limits
            .max_numeric_entries
            .min(COMPILED_LIMITS.max_numeric_entries)
    {
        return Err(RuleRejection::new(
            RuleId::LimitsExceeded,
            "proof.payload.matrix",
            "too many rational entries",
        ));
    }
    let mut matrix = Vec::with_capacity(n);
    for (i, row) in rows.iter().enumerate() {
        let path = format!("proof.payload.matrix[{i}]");
        let entries = row.as_arr().ok_or_else(|| {
            RuleRejection::new(
                RuleId::SchemaFieldType,
                &path,
                "matrix row must be an array",
            )
        })?;
        if entries.len() != n {
            return Err(RuleRejection::new(
                RuleId::RationalLdltCheckFailed,
                path,
                "matrix must be square",
            ));
        }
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
        if pivots.len() != n {
            return Err(RuleRejection::new(
                RuleId::SchemaFieldType,
                "proof.payload.pivots",
                "annotated pivot count must equal matrix dimension",
            ));
        }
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
            if matrix[i][j] != matrix[j][i] {
                return Err(RuleRejection::new(
                    RuleId::RationalLdltCheckFailed,
                    format!("proof.payload.matrix[{i}][{j}]"),
                    format!("matrix is asymmetric at ({i}, {j}) and ({j}, {i})"),
                ));
            }
        }
    }
    let mut pivots: Vec<Rational> = Vec::with_capacity(n);
    // Overwrite the lower triangle with L, retaining the original diagonal entries.
    for k in 0..n {
        let path = format!("proof.payload.matrix[{k}][{k}]");
        let mut pivot = matrix[k][k].clone();
        for (j, d) in pivots.iter().enumerate() {
            let square = checked(matrix[k][j].mul(&matrix[k][j]), limits, &path)?;
            let term = checked(square.mul(d), limits, &path)?;
            pivot = checked(pivot.sub(&term), limits, &path)?;
        }
        if !pivot.is_positive() {
            return Err(RuleRejection::new(
                RuleId::RationalLdltCheckFailed,
                path,
                format!("pivot {k} is {pivot}; strictly positive pivots are required"),
            ));
        }
        for i in k + 1..n {
            let path = format!("proof.payload.matrix[{i}][{k}]");
            let mut numerator = matrix[i][k].clone();
            for (j, d) in pivots.iter().enumerate() {
                let product = checked(matrix[i][j].mul(&matrix[k][j]), limits, &path)?;
                let term = checked(product.mul(d), limits, &path)?;
                numerator = checked(numerator.sub(&term), limits, &path)?;
            }
            matrix[i][k] = checked(numerator.div(&pivot), limits, &path)?;
        }
        pivots.push(pivot);
    }
    Ok(pivots)
}

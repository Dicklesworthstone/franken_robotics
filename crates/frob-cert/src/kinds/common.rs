//! Shared internal JSON/rejection/rational helpers across `frob-cert` checkers.

use crate::bigint::ArithError;
use crate::json::{JsonValue, parse_canonical, serialize_canonical};
use crate::kinds::registry::{CheckOutcome, CheckVerdict, Checker};
use crate::kinds::rules::RuleId;
use crate::limits::Limits;
use crate::rational::Rational;
use crate::schema::{Bundle, Domain, RuleRejection};

macro_rules! ensure {
    ($cond:expr => $rule:ident, $path:expr, $msg:expr $(,)?) => {
        if !($cond) {
            return $crate::kinds::common::err($crate::kinds::rules::RuleId::$rule, $path, $msg);
        }
    };
}
pub(crate) use ensure;

/// The value of an `Option`, or a rejection. Path and message are only made when there is no value.
macro_rules! need {
    ($value:expr => $rule:ident, $path:expr, $msg:expr $(,)?) => {
        match $value {
            Some(value) => value,
            None => {
                return $crate::kinds::common::err($crate::kinds::rules::RuleId::$rule, $path, $msg)
            }
        }
    };
}
pub(crate) use need;

pub(crate) const MISSION_QUANTIFIERS: &[&str] = &[
    "exists_causal_policy_per_design",
    "forall_admitted_worlds",
    "forall_admitted_executions",
];

/// The fields of a kernel or mission query without an observation contract.
pub(crate) const QUERY_KEYS: &[&str] = &[
    "assumptions",
    "domain",
    "model",
    "policy_class",
    "quantifiers",
    "schema",
    "statement",
];

/// Version 1 of a proof kind that recomputes the values it accepts.
pub(crate) trait Recompute: Send + Sync {
    const KIND: &'static str;
    /// Judge a bare payload.
    fn payload(payload: &JsonValue) -> Result<(), RuleRejection>;
    /// Bind a whole bundle to its statement and return the recomputed values.
    fn bundle(bundle: &Bundle, limits: &Limits) -> Result<JsonValue, RuleRejection>;
}

impl<T: Recompute> Checker for T {
    fn kind(&self) -> &'static str {
        T::KIND
    }
    fn version(&self) -> u32 {
        1
    }
    fn check(&self, payload: &JsonValue) -> CheckVerdict {
        match T::payload(payload) {
            Ok(()) => CheckVerdict::Accept,
            Err(e) => rejected(e).verdict,
        }
    }
    fn check_bundle(&self, bundle: &Bundle, limits: &Limits) -> CheckOutcome {
        match T::bundle(bundle, limits) {
            Ok(values) => CheckOutcome {
                verdict: CheckVerdict::Accept,
                path: "proof.payload".into(),
                recomputed_values: Some(values),
            },
            Err(e) => rejected(e),
        }
    }
}

pub(crate) fn rej(rule: RuleId, path: impl Into<String>, msg: impl Into<String>) -> RuleRejection {
    RuleRejection::new(rule, path, msg)
}

pub(crate) fn err<T>(
    rule: RuleId,
    path: impl Into<String>,
    msg: impl Into<String>,
) -> Result<T, RuleRejection> {
    Err(RuleRejection::new(rule, path, msg))
}

pub(crate) fn rejected(error: RuleRejection) -> CheckOutcome {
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

/// Whether the claim has this kind, horizon and quantifier prefix and claims nothing beside it.
pub(crate) fn plain_claim(bundle: &Bundle, kind: &str, horizon: &str, prefix: &[&str]) -> bool {
    let claim = &bundle.claim;
    claim.kind == kind
        && claim.horizon == horizon
        && claim.quantifiers == prefix
        && claim.cost_bounds.is_none()
        && claim.unresolved_mass.is_none()
        && bundle.lineage.alpha_spend.is_empty()
}

/// Whether the proof rests on exactly these primitive equations and on no side condition.
pub(crate) fn only_equations(bundle: &Bundle, equations: &[&str]) -> bool {
    bundle.proof.side_conditions.is_empty()
        && bundle.proof.required_side_conditions.is_empty()
        && bundle.proof.primitive_equations == equations
}

pub(crate) fn arith_err(e: ArithError, path: &str) -> RuleRejection {
    let rule = RuleId::parse(e.rule()).unwrap_or(RuleId::NumRationalForm);
    rej(rule, path, e.to_string())
}

/// The value, if there is one and its numerator and denominator both fit in `bits`.
pub(crate) fn within_bits(
    value: Result<Rational, ArithError>,
    bits: usize,
    path: &str,
) -> Result<Rational, RuleRejection> {
    let value = value.map_err(|e| arith_err(e, path))?;
    for part in [value.num(), value.den()] {
        part.check_limit(bits).map_err(|e| arith_err(e, path))?;
    }
    Ok(value)
}

/// The query inside the bundle; `prefix` opens the message if it is not canonical JSON.
pub(crate) fn embedded_query(
    bundle: &Bundle,
    limits: &Limits,
    prefix: &str,
) -> Result<JsonValue, RuleRejection> {
    parse_canonical(bundle.query.bytes.as_bytes(), limits)
        .map_err(|e| rej(RuleId::QueryMismatch, "query.bytes", format!("{prefix}{e}")))
}

pub(crate) fn str_at<'a>(val: &'a JsonValue, key: &str) -> Option<&'a str> {
    val.get(key).and_then(JsonValue::as_str)
}

pub(crate) fn is_fixed_singleton_cell(cell: &JsonValue) -> bool {
    cell.get("lo").is_some_and(|v| strings_eq(v, &["0", "1"]))
        && cell.get("hi").is_some_and(|v| strings_eq(v, &["0", "1"]))
        && cell
            .get("closed")
            .and_then(JsonValue::as_arr)
            .is_some_and(|e| e == [JsonValue::Bool(true), JsonValue::Bool(true)])
}

pub(crate) fn is_fixed_singleton_domain(domain: &Domain, chart: &str) -> bool {
    domain.chart == chart
        && domain.cell.lo == [Rational::zero()]
        && domain.cell.hi == [Rational::zero()]
        && domain.cell.closed.as_deref() == Some(&[(true, true)])
}

pub(crate) fn closed(
    value: &JsonValue,
    keys: &[&str],
    path: &str,
    unknown_msg: &str,
) -> Result<(), RuleRejection> {
    let entries = value
        .as_obj()
        .ok_or_else(|| rej(RuleId::SchemaFieldType, path, "expected an object"))?;
    for (i, (key, _)) in entries.iter().enumerate() {
        ensure!(keys.contains(&key.as_str()) => SchemaUnknownField, format!("{path}.{key}"), unknown_msg);
        ensure!(!entries[..i].iter().any(|(prev, _)| prev == key) => JsonDuplicateKey, path, "duplicate field");
    }
    Ok(())
}

pub(crate) fn closed_all(
    value: &JsonValue,
    keys: &[&str],
    path: &str,
    unknown_msg: &str,
) -> Result<(), RuleRejection> {
    closed(value, keys, path, unknown_msg)?;
    for key in keys {
        required_named(value, key, &format!("{path}.{key}"))?;
    }
    Ok(())
}

pub(crate) fn required<'a>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a JsonValue, RuleRejection> {
    value
        .get(key)
        .ok_or_else(|| rej(RuleId::SchemaMissingField, path, "missing required field"))
}

pub(crate) fn required_named<'a>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a JsonValue, RuleRejection> {
    value
        .get(key)
        .ok_or_else(|| rej(RuleId::SchemaMissingField, path, format!("missing {key}")))
}

pub(crate) fn req_arr<'a>(
    value: &'a JsonValue,
    path: &str,
) -> Result<&'a [JsonValue], RuleRejection> {
    value
        .as_arr()
        .ok_or_else(|| rej(RuleId::SchemaFieldType, path, "expected an array"))
}

pub(crate) fn req_key_arr<'a>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a [JsonValue], RuleRejection> {
    req_arr(required(value, key, path)?, path)
}

/// The field `key` of the object at `path`; a refusal names `path.key`.
pub(crate) fn at<'a>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a JsonValue, RuleRejection> {
    required(value, key, &format!("{path}.{key}"))
}

pub(crate) fn arr_at<'a>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a [JsonValue], RuleRejection> {
    req_key_arr(value, key, &format!("{path}.{key}"))
}

/// Like `req_key_arr`, but a missing field is refused by its name.
pub(crate) fn named_arr<'a>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a [JsonValue], RuleRejection> {
    req_arr(required_named(value, key, path)?, path)
}

fn typed_at<'a, T>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
    get: fn(&'a JsonValue) -> Option<T>,
    what: &str,
) -> Result<T, RuleRejection> {
    let path = format!("{path}.{key}");
    let typed = get(required_named(value, key, &path)?);
    Ok(need!(typed => SchemaFieldType, path, format!("{key} must be {what}")))
}

pub(crate) fn req_str<'a>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a str, RuleRejection> {
    typed_at(value, key, path, JsonValue::as_str, "a string")
}

pub(crate) fn req_int(value: &JsonValue, key: &str, path: &str) -> Result<i64, RuleRejection> {
    typed_at(value, key, path, JsonValue::as_i64, "an integer")
}

pub(crate) fn req_bool(value: &JsonValue, key: &str, path: &str) -> Result<bool, RuleRejection> {
    typed_at(value, key, path, JsonValue::as_bool, "a boolean")
}

pub(crate) fn strings_eq(value: &JsonValue, expected: &[&str]) -> bool {
    value.as_arr().is_some_and(|items| {
        items.len() == expected.len()
            && items
                .iter()
                .zip(expected)
                .all(|(item, exp)| item.as_str() == Some(*exp))
    })
}

pub(crate) fn same_canon(a: &JsonValue, b: &JsonValue) -> bool {
    serialize_canonical(a) == serialize_canonical(b)
}

/// An object of these fields, in this order.
pub(crate) fn obj<const N: usize>(fields: [(&str, JsonValue); N]) -> JsonValue {
    JsonValue::Obj(fields.map(|(key, value)| (key.to_string(), value)).into())
}

pub(crate) fn count(n: usize) -> JsonValue {
    JsonValue::Int(n as i64)
}

pub(crate) fn rational_slashes_json(values: &[Rational]) -> JsonValue {
    JsonValue::Arr(values.iter().map(rational_slash_json).collect())
}

pub(crate) fn rational_slash_json(value: &Rational) -> JsonValue {
    JsonValue::Str(value.to_slash_string())
}

pub(crate) fn rational_pair_json(r: &Rational) -> JsonValue {
    JsonValue::Arr(vec![
        JsonValue::Str(r.num().to_string()),
        JsonValue::Str(r.den().to_string()),
    ])
}

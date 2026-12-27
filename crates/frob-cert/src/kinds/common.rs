//! Shared internal JSON/rejection/rational helpers across `frob-cert` checkers.

use crate::json::{JsonValue, serialize_canonical};
use crate::kinds::registry::{CheckOutcome, CheckVerdict};
use crate::kinds::rules::RuleId;
use crate::rational::Rational;
use crate::schema::{Domain, RuleRejection};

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

pub(crate) fn req_str<'a>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a str, RuleRejection> {
    required_named(value, key, &format!("{path}.{key}"))?
        .as_str()
        .ok_or_else(|| {
            rej(
                RuleId::SchemaFieldType,
                format!("{path}.{key}"),
                format!("{key} must be a string"),
            )
        })
}

pub(crate) fn req_int(value: &JsonValue, key: &str, path: &str) -> Result<i64, RuleRejection> {
    required_named(value, key, &format!("{path}.{key}"))?
        .as_i64()
        .ok_or_else(|| {
            rej(
                RuleId::SchemaFieldType,
                format!("{path}.{key}"),
                format!("{key} must be an integer"),
            )
        })
}

pub(crate) fn req_bool(value: &JsonValue, key: &str, path: &str) -> Result<bool, RuleRejection> {
    required_named(value, key, &format!("{path}.{key}"))?
        .as_bool()
        .ok_or_else(|| {
            rej(
                RuleId::SchemaFieldType,
                format!("{path}.{key}"),
                format!("{key} must be a boolean"),
            )
        })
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

pub(crate) fn rational_slash_json(value: &Rational) -> JsonValue {
    JsonValue::Str(value.to_slash_string())
}

pub(crate) fn rational_pair_json(r: &Rational) -> JsonValue {
    JsonValue::Arr(vec![
        JsonValue::Str(r.num().to_string()),
        JsonValue::Str(r.den().to_string()),
    ])
}

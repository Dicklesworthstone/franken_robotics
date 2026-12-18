//! Algebraic bidirectional typed-edit lens engine (`§6.2`, `RCB-07A`).
//!
//! Enforces:
//! - `GetPut`: `put(s, get(s)) == s`
//! - `PutGet`: `get(put(s, v)) == v`
//! while rejecting any dimensional mismatch without mutating the source document.

use std::fmt;

use crate::parser::{
    Dimension, FbotDocument, ParsedUnitQuantity, SiUnit, expected_dimension_for_field,
};

/// Dimension-tagged field value handled by the bidirectional lens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldValue {
    pub raw_value: f64,
    pub unit: SiUnit,
}

impl FieldValue {
    #[must_use]
    pub const fn new(raw_value: f64, unit: SiUnit) -> Self {
        Self { raw_value, unit }
    }

    #[must_use]
    pub const fn dimension(self) -> Dimension {
        self.unit.dimension()
    }
}

/// Deterministic errors from lens `get` / `put`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LensError {
    FieldNotFound(String),
    NonFiniteValue(String),
    DimensionMismatch {
        field: String,
        expected: Dimension,
        observed: Dimension,
    },
}

impl fmt::Display for LensError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FieldNotFound(k) => write!(f, "lens field `{k}` not found"),
            Self::NonFiniteValue(k) => write!(f, "lens field `{k}` value must be finite"),
            Self::DimensionMismatch {
                field,
                expected,
                observed,
            } => write!(
                f,
                "lens dimensional mismatch on `{field}`: expected {}, got {}",
                expected.as_str(),
                observed.as_str()
            ),
        }
    }
}

impl std::error::Error for LensError {}

/// Lens `get`: focus on a named dimensional field in an `.fbot` document.
pub fn get_field(doc: &FbotDocument, field: &str) -> Result<FieldValue, LensError> {
    let q = doc
        .params
        .get(field)
        .ok_or_else(|| LensError::FieldNotFound(field.to_owned()))?;
    Ok(FieldValue {
        raw_value: q.raw_value,
        unit: q.unit,
    })
}

/// Lens `put`: functionally return a new `.fbot` document with `field` updated to `val`,
/// enforcing exact dimensional compatibility (satisfying `GetPut` and `PutGet`).
pub fn put_field(
    doc: &FbotDocument,
    field: &str,
    val: FieldValue,
) -> Result<FbotDocument, LensError> {
    if !val.raw_value.is_finite() {
        return Err(LensError::NonFiniteValue(field.to_owned()));
    }
    let existing = doc
        .params
        .get(field)
        .ok_or_else(|| LensError::FieldNotFound(field.to_owned()))?;
    let expected = expected_dimension_for_field(field).unwrap_or_else(|| existing.dimension());
    if val.dimension() != expected {
        return Err(LensError::DimensionMismatch {
            field: field.to_owned(),
            expected,
            observed: val.dimension(),
        });
    }
    let mut updated = doc.clone();
    updated.params.insert(
        field.to_owned(),
        ParsedUnitQuantity {
            raw_value: val.raw_value,
            unit: val.unit,
        },
    );
    Ok(updated)
}

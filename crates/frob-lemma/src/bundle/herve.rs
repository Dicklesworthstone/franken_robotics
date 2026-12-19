//! T-11 screw-algebra certificates. The independent auditor must establish
//! closedness, both inclusions for a generated algebra, and the proposed
//! normal form from the ordered screws. Serialization does none of those.
use super::{mission::WrittenBundle, rigid::write_kernel_bundle};
use frob_core::{
    canon::{Array, CanonError, Object},
    exact::Rational,
};

const SCHEMA: &str = "frob.cert.payload.herve/1";

/// A functional zero on every original screw and nonzero on the bracket
/// of the indicated pair. Coordinates have order (angular, linear).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Separation {
    pub pair: [u8; 2],
    pub covector: [Rational; 6],
    pub value: Rational,
}

/// Exact input and proposed classification. Indices are zero based. For a
/// non-subgroup the input factors retain their order in `screws`; each
/// extension pair appends one bracket of two earlier generators. Constants
/// describe every i < j pair of the resulting basis in lexicographic order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HerveClaim {
    pub screws: Vec<[Rational; 6]>,
    pub class: String,
    pub generated: String,
    pub pitch: Rational,
    pub direction: [Rational; 3],
    pub point: [Rational; 3],
    pub angular_rows: Vec<u8>,
    pub constants: Vec<Vec<Rational>>,
    pub extension: Vec<[u8; 2]>,
    pub nonclosure: Option<Separation>,
}

fn numbers(a: &mut Array<'_>, values: &[Rational]) {
    for x in values {
        a.push_str(&x.to_string());
    }
}

fn indices(a: &mut Array<'_>, values: &[u8]) -> Result<(), CanonError> {
    for &x in values {
        a.push_int53(i64::from(x))?;
    }
    Ok(())
}

impl HerveClaim {
    /// Produce a candidate proof with fresh query and leaf digests.
    pub fn write(&self) -> Result<WrittenBundle, CanonError> {
        self.serialize("accept")
    }

    /// Produce a fully bound negative specimen. The expected verdict is
    /// descriptive only and is outside the mathematical verifier.
    pub fn write_negative_control(&self) -> Result<WrittenBundle, CanonError> {
        self.serialize("reject")
    }

    fn statement(&self, s: &mut Object<'_>) -> Result<(), CanonError> {
        s.str("class", &self.class)?;
        s.str("generated", &self.generated)?;
        s.str("pitch", &self.pitch.to_string())?;
        s.array("screws", |a| {
            for screw in &self.screws {
                a.push_array(|row| {
                    numbers(row, screw);
                    Ok(())
                })?;
            }
            Ok(())
        })
    }

    fn serialize(&self, verdict: &str) -> Result<WrittenBundle, CanonError> {
        write_kernel_bundle(
            "T-11 rational screw basis",
            "joint-frame",
            SCHEMA,
            verdict,
            |s| self.statement(s),
            |p| {
                p.str("schema", SCHEMA)?;
                self.statement(p)?;
                p.array("direction", |a| {
                    numbers(a, &self.direction);
                    Ok(())
                })?;
                p.array("point", |a| {
                    numbers(a, &self.point);
                    Ok(())
                })?;
                p.array("angular_rows", |a| indices(a, &self.angular_rows))?;
                p.array("constants", |a| {
                    for coefficients in &self.constants {
                        a.push_array(|row| {
                            numbers(row, coefficients);
                            Ok(())
                        })?;
                    }
                    Ok(())
                })?;
                p.array("extension", |a| {
                    for pair in &self.extension {
                        a.push_array(|row| indices(row, pair))?;
                    }
                    Ok(())
                })?;
                if let Some(w) = &self.nonclosure {
                    p.object("nonclosure", |o| {
                        o.array("pair", |a| indices(a, &w.pair))?;
                        o.array("covector", |a| {
                            numbers(a, &w.covector);
                            Ok(())
                        })?;
                        o.str("value", &w.value.to_string())
                    })?;
                }
                Ok(())
            },
        )
    }
}

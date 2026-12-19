//! Symbolic width calculation without expanding the polynomial. Keep the
//! lowest dyadic scale, largest exclusive upper exponent of any monomial,
//! and number of terms after distribution. Multiplication adds exponents
//! and multiplies term counts. Addition aligns scales and adds term counts.

use super::{Dyadic, Error, InputRange, Int, Polynomial, Predicate, PredicateClass, PredicateSpec};
use crate::exact::{Exceeded, GUARDED_BITS};

struct Width {
    scale: i32,
    upper: i32,
    terms: Int,
}

impl Polynomial<'_> {
    fn width(self, ranges: &[InputRange], depth: u32, count: &mut usize) -> Result<Width, Error> {
        // Explicitly bound recursion, evaluation work (including shared
        // subtrees), and the integer exponents used in the oracle.
        if depth > 64 {
            return Err(Error::InvalidShape);
        }
        match self {
            Self::Input(i) => {
                let range = ranges.get(i).ok_or(Error::InvalidShape)?;
                Ok(Width {
                    scale: i32::from(range.lo) - 23,
                    upper: i32::from(range.hi) + 1,
                    terms: Int::one(),
                })
            }
            Self::Constant(x) => {
                if !x.is_finite() {
                    return Err(Error::NonFinite);
                }
                let atom = Dyadic::atom(x);
                Ok(Width {
                    scale: atom.exponent,
                    upper: atom.exponent + atom.coefficient.bit_len() as i32,
                    terms: Int::one(),
                })
            }
            Self::Add(a, b) | Self::Sub(a, b) | Self::Mul(a, b) => {
                *count += 1;
                if *count > 1024 {
                    return Err(Error::InvalidShape);
                }
                let left = a.width(ranges, depth + 1, count)?;
                let right = b.width(ranges, depth + 1, count)?;
                if matches!(self, Self::Mul(_, _)) {
                    Ok(Width {
                        scale: left.scale + right.scale,
                        upper: left.upper + right.upper,
                        terms: &left.terms * &right.terms,
                    })
                } else {
                    Ok(Width {
                        scale: left.scale.min(right.scale),
                        upper: left.upper.max(right.upper),
                        terms: &left.terms + &right.terms,
                    })
                }
            }
        }
    }
}

impl<'a> Predicate<'a> {
    /// No coefficient rounding or sampling. A monomial needs the width of
    /// the largest aligned coefficient. Summing n such values adds ceil(log2 n)
    /// carry bits. Both the width and term count dominate every subtree.
    pub fn derive(spec: PredicateSpec<'a>) -> Result<Self, Error> {
        if spec.id.trim().is_empty()
            || spec.outcome.trim().is_empty()
            || spec
                .inputs
                .iter()
                .any(|r| r.lo < -149 || r.lo > r.hi || r.hi > 128)
        {
            return Err(Error::InvalidShape);
        }
        let mut operations = 0;
        let width = spec.polynomial.width(spec.inputs, 0, &mut operations)?;
        let carries = (&width.terms - &Int::one()).bit_len();
        let budget_bits = (width.upper - width.scale) as usize + carries + 1;
        let predicate = Self {
            spec,
            budget_bits,
            operations,
        };
        if spec.class == PredicateClass::Guarded && budget_bits > GUARDED_BITS {
            return Err(predicate.oversize(budget_bits, GUARDED_BITS));
        }
        Ok(predicate)
    }

    pub(super) fn oversize(&self, bits: usize, cap_bits: usize) -> Error {
        let ranges = self
            .spec
            .inputs
            .iter()
            .map(|range| format!("[{},{}]", range.lo, range.hi))
            .collect::<Vec<_>>()
            .join(",");
        Error::Budget(Exceeded {
            expression: self.spec.id.to_owned(),
            ranges,
            budget_bits: bits,
            cap_bits,
        })
    }
}

//! Host reference for the guarded binary32 path.
//!
//! For normal operations with unit roundoff u, expanding the error along
//! each monomial's path gives |p̂ − p| ≤ γ_k S with γ_k = ku/(1−ku).
//! Each term sees at most k rounding factors, even for a product of sums.
//! k ≤ 1024, so γ_k ≤ 2ku. Round S and E upwards. Use the exact path for
//! every nonfinite, subnormal or possibly flushed intermediate.

use super::{Decision, Error, Polynomial, Predicate, PredicateClass, Route, Sign};

fn stored_sign(x: f32) -> Sign {
    if x.to_bits() & 0x7fff_ffff == 0 {
        Sign::Equal
    } else if x.is_sign_negative() {
        Sign::Less
    } else {
        Sign::Greater
    }
}

struct Estimate {
    value: f32,
    absolute: f32,
    safe: bool,
}

impl Estimate {
    fn atom(x: f32) -> Self {
        Self {
            value: x,
            absolute: x.abs(),
            safe: !x.is_subnormal(),
        }
    }
}

impl Polynomial<'_> {
    fn estimate(self, values: &[f32]) -> Estimate {
        match self {
            Self::Input(i) => Estimate::atom(values[i]),
            Self::Constant(x) => Estimate::atom(x),
            Self::Add(a, b) | Self::Sub(a, b) | Self::Mul(a, b) => {
                let left = a.estimate(values);
                let right = b.estimate(values);
                let (value, sum) = match self {
                    Self::Add(_, _) => (left.value + right.value, left.absolute + right.absolute),
                    Self::Sub(_, _) => (left.value - right.value, left.absolute + right.absolute),
                    _ => (left.value * right.value, left.absolute * right.absolute),
                };
                // On a flush-to-zero worker even subtracting two *normal*
                // values can lose a nonzero low part. Certify a zero only
                // when the operands prove that zero is exact.
                let vanished = value == 0.0
                    && match self {
                        Self::Add(_, _) => left.value != -right.value,
                        Self::Sub(_, _) => left.value != right.value,
                        _ => left.value != 0.0 && right.value != 0.0,
                    };
                Estimate {
                    value,
                    absolute: sum.next_up(),
                    safe: left.safe
                        && right.safe
                        && value.is_finite()
                        && !value.is_subnormal()
                        && !vanished,
                }
            }
        }
    }
}

impl Predicate<'_> {
    pub fn evaluate(&self, values: &[f32]) -> Result<Decision, Error> {
        self.evaluate_with_constant(values, 2.0 * self.operations as f32)
    }

    /// Negative control. Only the certificate's error constant changes.
    #[cfg(feature = "testkit")]
    pub fn undersized_bound(&self, values: &[f32]) -> Result<Decision, Error> {
        self.evaluate_with_constant(values, 2.0 * self.operations as f32 / 10.0)
    }

    fn evaluate_with_constant(&self, values: &[f32], constant: f32) -> Result<Decision, Error> {
        let inside = self.validate(values)?;
        let estimate = self.spec.polynomial.estimate(values);
        let rounded = estimate.value;
        let bound = if self.operations == 0 {
            0.0
        } else {
            (constant * (f32::EPSILON / 2.0) * estimate.absolute).next_up()
        };
        let (route, sign) = match self.spec.class {
            PredicateClass::Plain => (
                Route::Plain,
                rounded.partial_cmp(&0.0).ok_or(Error::NonFinite)?,
            ),
            PredicateClass::Exact => (Route::Exact, self.spec.polynomial.exact(values).sign()),
            PredicateClass::Guarded if !inside => {
                (Route::OutOfRange, self.spec.polynomial.exact(values).sign())
            }
            // Testing a stored number's sign performs no arithmetic. This
            // includes signed zero and subnormals in turn-counter updates.
            PredicateClass::Guarded if self.operations == 0 => (Route::Fast, stored_sign(rounded)),
            PredicateClass::Guarded if estimate.safe && rounded.abs() > bound => {
                let sign = if rounded > 0.0 {
                    Sign::Greater
                } else {
                    Sign::Less
                };
                (Route::Fast, sign)
            }
            PredicateClass::Guarded => {
                let exact = self.spec.polynomial.exact(values);
                if exact.peak_bits > self.budget_bits {
                    return Err(self.oversize(exact.peak_bits, self.budget_bits));
                }
                (Route::Fallback, exact.sign())
            }
        };
        Ok(Decision {
            sign,
            accepted: self.spec.comparator.accepts(sign),
            route,
            rounded,
            bound,
        })
    }
}

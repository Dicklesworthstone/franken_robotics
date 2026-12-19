//! Integer sums of roots of unity. We only evaluate characters, their
//! indicators and multiplicities here. All terms have denominator one.
//! For n <= 12 a common period 4n covers half-angles and the operator J.
//! Reduce in Z[x]/Phi_(4n) before dividing a scalar by the group order.

use super::{AlgebraError, Result, invalid};

pub(super) const MAX_PERIOD: usize = 48;
pub const COEFFICIENT_BITS: u32 = i64::BITS - 1;

#[derive(Clone, Debug, Default)]
pub(super) struct Arithmetic {
    peak: u32,
}

impl Arithmetic {
    pub fn peak(&self) -> u32 {
        self.peak
    }

    fn observe(&mut self, x: i64) -> Result<i64> {
        let width = x.unsigned_abs().bit_width();
        if width > COEFFICIENT_BITS {
            return Err(budget());
        }
        self.peak = self.peak.max(width);
        Ok(x)
    }

    pub fn add(&mut self, value: &mut i64, term: i64) -> Result<()> {
        self.observe(term)?;
        *value = self.observe(value.checked_add(term).ok_or_else(budget)?)?;
        Ok(())
    }

    fn subtract_multiple(&mut self, value: &mut i64, a: i64, b: i64) -> Result<()> {
        let term = self.observe(a.checked_mul(b).ok_or_else(budget)?)?;
        *value = self.observe(value.checked_sub(term).ok_or_else(budget)?)?;
        Ok(())
    }
}

fn budget() -> AlgebraError {
    AlgebraError::ExactBudget {
        expression: "integral character sum over roots of unity",
        bits: COEFFICIENT_BITS,
    }
}

// Descending monic division. The low degree part stays in the numerator.
fn divide(num: &mut [i64], den: &[i64], arith: &mut Arithmetic) -> Result<Vec<i64>> {
    if den.last() != Some(&1) || den.len() > num.len() {
        return Err(invalid("non-monic cyclotomic divisor"));
    }
    let mut quotient = vec![0; num.len() + 1 - den.len()];
    for i in (0..quotient.len()).rev() {
        let term = num[i + den.len() - 1];
        quotient[i] = term;
        if term != 0 {
            for (off, &coef) in den.iter().enumerate() {
                arith.subtract_multiple(&mut num[i + off], term, coef)?;
            }
        }
    }
    Ok(quotient)
}

#[derive(Clone, Debug)]
pub(super) struct Field {
    period: usize,
    polynomial: Vec<i64>,
    pub arithmetic: Arithmetic,
}

impl Field {
    pub fn new(period: usize) -> Result<Self> {
        if !(1..=MAX_PERIOD).contains(&period) {
            return Err(invalid("unsupported root order"));
        }
        let mut factors: Vec<(usize, Vec<i64>)> = vec![];
        let mut arithmetic = Arithmetic::default();
        for d in 1..=period {
            if !period.is_multiple_of(d) {
                continue;
            }
            let mut p = vec![0; d + 1];
            p[0] = -1;
            p[d] = 1;
            for (e, phi) in &factors {
                if d.is_multiple_of(*e) {
                    let q = divide(&mut p, phi, &mut arithmetic)?;
                    if p.iter().any(|&x| x != 0) {
                        return Err(invalid("inexact cyclotomic division"));
                    }
                    p = q;
                }
            }
            factors.push((d, p));
        }
        let (_, polynomial) = factors
            .pop()
            .ok_or_else(|| invalid("empty cyclotomic factorization"))?;
        Ok(Self {
            period,
            polynomial,
            arithmetic,
        })
    }

    pub fn period(&self) -> usize {
        self.period
    }

    pub fn reduce(&mut self, p: &mut [i64; MAX_PERIOD]) -> Result<()> {
        // For the trivial group Phi_1 = x - 1. A constant is reduced.
        if self.polynomial.len() <= self.period {
            divide(
                &mut p[..self.period],
                &self.polynomial,
                &mut self.arithmetic,
            )?;
        }
        Ok(())
    }

    #[cfg(any(test, feature = "frontier-blocks"))]
    pub fn mean(&mut self, mut p: [i64; MAX_PERIOD], order: usize) -> Result<i64> {
        self.reduce(&mut p)?;
        let count = order as i64;
        if p[1..self.period].iter().any(|&v| v != 0) || count == 0 || p[0] % count != 0 {
            return Err(invalid("non-integral character average"));
        }
        Ok(p[0] / count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots_reduce_exactly_including_prime_and_composite_orders() {
        for (n, degree) in [
            (1, 2),
            (2, 4),
            (3, 4),
            (4, 8),
            (5, 8),
            (6, 8),
            (7, 12),
            (8, 16),
            (9, 12),
            (10, 16),
            (11, 20),
            (12, 16),
        ] {
            let mut f = Field::new(4 * n).unwrap();
            assert_eq!(f.polynomial.len(), degree + 1);
            let mut p = [0; MAX_PERIOD];
            p[..4 * n].fill(1);
            assert_eq!(f.mean(p, 4 * n).unwrap(), 0);
            p[0] += 1;
            assert!(f.mean(p, 4 * n).is_err());
        }
    }

    #[test]
    fn oversized_character_expression_is_refused() {
        let mut a = Arithmetic::default();
        let mut x = i64::MAX;
        assert!(matches!(
            a.add(&mut x, 1),
            Err(AlgebraError::ExactBudget { .. })
        ));
        assert!(matches!(
            a.subtract_multiple(&mut x, i64::MAX, 2),
            Err(AlgebraError::ExactBudget { .. })
        ));
    }
}

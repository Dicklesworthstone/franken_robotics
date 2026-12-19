//! Optional numeric rank at a supplied near-assembly. Enclose every
//! entry and each elimination step on an outward-rounded 2^-72 grid.
//! Only pivot intervals separated from the tolerance band are usable.
//! A remaining interval straddling its boundary means no rank decision.
//! This is a tolerance test, not proof of a nearby exact assembly.

use super::{
    Error,
    rank::{self, Kernel},
};
use frob_core::exact::{Budget, Int, Rational as Q};

#[derive(Clone)]
struct Ball {
    lo: Q,
    hi: Q,
}

fn bound(q: &Q, upper: bool, b: &mut Budget) -> Result<Q, Error> {
    let top = q.numerator().times_pow2(72);
    b.check(top.bit_len())?;
    let (n, r) = top.div_rem(q.denominator()).ok_or(Error::NoNumericRank)?;
    let n = if r.is_zero() {
        n
    } else if upper && !top.is_negative() {
        &n + &Int::one()
    } else if !upper && top.is_negative() {
        &n - &Int::one()
    } else {
        n
    };
    Ok(Q::new(n, Int::one().times_pow2(72), b)?)
}

impl Ball {
    fn outward(lo: &Q, hi: &Q, b: &mut Budget) -> Result<Self, Error> {
        Ok(Self {
            lo: bound(lo, false, b)?,
            hi: bound(hi, true, b)?,
        })
    }
    fn reciprocal(&self, b: &mut Budget) -> Result<Self, Error> {
        let one = Q::from(1);
        Self::outward(&one.divide(&self.hi, b)?, &one.divide(&self.lo, b)?, b)
    }
    fn times(&self, x: &Self, b: &mut Budget) -> Result<Self, Error> {
        let mut values = [
            self.lo.times(&x.lo, b)?,
            self.lo.times(&x.hi, b)?,
            self.hi.times(&x.lo, b)?,
            self.hi.times(&x.hi, b)?,
        ];
        values.sort_unstable();
        Self::outward(&values[0], &values[3], b)
    }
    fn minus(&self, x: &Self, b: &mut Budget) -> Result<Self, Error> {
        Self::outward(&self.lo.minus(&x.hi, b)?, &self.hi.minus(&x.lo, b)?, b)
    }
}

pub(super) fn tested(
    rows: &[Vec<Q>],
    columns: usize,
    tol: &Q,
    b: &mut Budget,
) -> Result<Kernel, Error> {
    let mut a = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|q| Ball::outward(q, q, b))
                .collect::<Result<Vec<_>, _>>()
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut order = (0..rows.len()).collect::<Vec<_>>();
    let neg = Q::from(0).minus(tol, b)?;
    let mut n = 0;
    for j in 0..columns {
        let Some(i) = (n..a.len()).find(|&i| a[i][j].lo > *tol || a[i][j].hi < neg) else {
            if a[n..].iter().any(|r| r[j].lo < neg || r[j].hi > *tol) {
                return Err(Error::NoNumericRank);
            }
            continue;
        };
        a.swap(n, i);
        order.swap(n, i);
        let (top, tail) = a.split_at_mut(n + 1);
        let pivot = &top[n];
        let inverse = pivot[j].reciprocal(b)?;
        for row in tail {
            let mul = row[j].times(&inverse, b)?;
            for (x, y) in row[j + 1..].iter_mut().zip(&pivot[j + 1..]) {
                *x = x.minus(&mul.times(y, b)?, b)?;
            }
        }
        n += 1;
    }
    let selected = order[..n]
        .iter()
        .map(|&i| rows[i].clone())
        .collect::<Vec<_>>();
    let mut result = rank::exact(&selected, columns, b)?;
    if result.basis.len() + n != columns {
        return Err(Error::NoNumericRank);
    }
    for row in rows {
        for v in &result.basis {
            let mut residual = Q::from(0);
            for (x, y) in row.iter().zip(v) {
                residual = residual.plus(&x.times(y, b)?, b)?;
            }
            if residual < neg || &residual > tol {
                return Err(Error::NoNumericRank);
            }
        }
    }
    result.redundant = order.split_off(n);
    result.redundant.sort_unstable();
    Ok(result)
}

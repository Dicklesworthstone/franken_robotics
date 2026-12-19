//! Integer Bareiss elimination for the declared exact sample. The row
//! permutation identifies a set of physically named redundant constraints.
//! Back substitution returns one velocity vector per free coordinate.

use frob_core::exact::{Budget, Error, Int, Rational as Q};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Kernel {
    pub basis: Vec<Vec<Q>>,
    pub redundant: Vec<usize>,
}

fn clear(row: &[Q], b: &mut Budget) -> Result<Vec<Int>, Error> {
    let mut scale = Int::one();
    for x in row {
        let d = x.denominator();
        let factor = d
            .divided_exactly(&scale.gcd(d))
            .ok_or(Error::InvalidNumber)?;
        scale = &scale * &factor;
        b.check(scale.bit_len())?;
    }
    row.iter()
        .map(|x| {
            let mul = scale
                .divided_exactly(x.denominator())
                .ok_or(Error::InvalidNumber)?;
            let v = x.numerator() * &mul;
            b.check(v.bit_len())?;
            Ok(v)
        })
        .collect()
}

fn solve(
    rows: &[Vec<Int>],
    columns: usize,
    pivots: &[usize],
    b: &mut Budget,
) -> Result<Vec<Vec<Q>>, Error> {
    let mut basis = vec![];
    for free in 0..columns {
        if pivots.binary_search(&free).is_ok() {
            continue;
        }
        let mut v = vec![Q::from(0); columns];
        v[free] = Q::from(1);
        for (row, &p) in rows.iter().zip(pivots).rev() {
            let mut rhs = Q::from(0);
            for (a, y) in row[p + 1..].iter().zip(&v[p + 1..]) {
                if !a.is_zero() && !y.is_zero() {
                    let x = Q::new(a.clone(), Int::one(), b)?;
                    rhs = rhs.minus(&x.times(y, b)?, b)?;
                }
            }
            v[p] = rhs.divide(&Q::new(row[p].clone(), Int::one(), b)?, b)?;
        }
        basis.push(v);
    }
    Ok(basis)
}

pub(super) fn exact(rows: &[Vec<Q>], columns: usize, b: &mut Budget) -> Result<Kernel, Error> {
    let mut a = rows
        .iter()
        .map(|row| clear(row, b))
        .collect::<Result<Vec<_>, _>>()?;
    let mut order = (0..rows.len()).collect::<Vec<_>>();
    let mut pivots = Vec::new();
    let mut previous = Int::one();
    for col in 0..columns {
        let n = pivots.len();
        let Some(i) = (n..a.len()).find(|&i| !a[i][col].is_zero()) else {
            continue;
        };
        a.swap(i, n);
        order.swap(i, n);
        let (top, bottom) = a.split_at_mut(n + 1);
        let row = &top[n];
        let pivot = &row[col];
        for other in bottom {
            let factor = other[col].clone();
            for (x, y) in other[col + 1..].iter_mut().zip(&row[col + 1..]) {
                let det = &(&*x * pivot) - &(&factor * y);
                *x = det.divided_exactly(&previous).ok_or(Error::InvalidNumber)?;
                b.check(x.bit_len())?;
            }
            other[col] = Int::zero();
        }
        previous = pivot.clone();
        pivots.push(col);
    }
    let mut redundant = order.split_off(pivots.len());
    redundant.sort_unstable();
    Ok(Kernel {
        basis: solve(&a, columns, &pivots, b)?,
        redundant,
    })
}

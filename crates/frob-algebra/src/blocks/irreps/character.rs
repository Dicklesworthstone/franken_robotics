//! Cyclotomic characters, in a power basis reduced modulo Φ_e. The
//! positive primitive root z denotes exp(2πi/e). Every scalar here is
//! integral in that basis. Projector denominators are stored separately.

use super::{Error, Field, Group, MAX_PERIOD, Result, split};
use crate::SignedPermOp;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

pub(super) type Sum = [i64; MAX_PERIOD];

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RootSum {
    order: usize,
    coefficients: Vec<i64>,
}

impl RootSum {
    pub fn coefficients(&self) -> &[i64] {
        &self.coefficients
    }
    pub fn order(&self) -> usize {
        self.order
    }
    pub fn integer(&self) -> Option<i64> {
        self.coefficients[1..]
            .iter()
            .all(|&x| x == 0)
            .then_some(self.coefficients[0])
    }

    pub(super) fn reduce(f: &mut Field, mut sum: Sum) -> Result<Self> {
        f.reduce(&mut sum)?;
        let mut coefficients = sum[..f.period()].to_vec();
        while coefficients.len() > 1 && coefficients.last() == Some(&0) {
            coefficients.pop();
        }
        Ok(Self {
            order: f.period(),
            coefficients,
        })
    }

    pub(super) fn add_to(&self, f: &mut Field, sum: &mut Sum, factor: i64) -> Result<()> {
        if self.order != f.period() {
            return Err(Error::Inconsistent("mixed root periods"));
        }
        for (&x, s) in self.coefficients.iter().zip(sum) {
            if x != 0 {
                f.arithmetic.add(s, multiply(x, factor)?)?;
            }
        }
        Ok(())
    }

    pub(super) fn product_into(
        &self,
        b: &Self,
        f: &mut Field,
        sum: &mut Sum,
        factor: i64,
    ) -> Result<()> {
        if self.order != b.order || self.order != f.period() {
            return Err(Error::Inconsistent("mixed root periods"));
        }
        for (i, &x) in self.coefficients.iter().enumerate() {
            if x == 0 {
                continue;
            }
            for (j, &y) in b.coefficients.iter().enumerate() {
                if y != 0 {
                    let v = multiply(multiply(x, y)?, factor)?;
                    f.arithmetic.add(&mut sum[(i + j) % self.order], v)?;
                }
            }
        }
        Ok(())
    }
}

fn multiply(x: i64, y: i64) -> Result<i64> {
    x.checked_mul(y)
        .filter(|&v| v != i64::MIN)
        .ok_or(Error::Budget {
            expression: "integral character product",
            bits: (i128::from(x) * i128::from(y)).unsigned_abs().bit_width(),
            limit: super::super::COEFFICIENT_BITS,
        })
}

impl std::fmt::Display for RootSum {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut first = true;
        for (i, &v) in self.coefficients.iter().enumerate() {
            if v == 0 {
                continue;
            }
            if v < 0 {
                write!(f, "-")?;
            } else if !first {
                write!(f, "+")?;
            }
            let a = v.unsigned_abs();
            if i == 0 || a != 1 {
                write!(f, "{a}")?;
                if i != 0 {
                    write!(f, "*")?;
                }
            }
            if i > 0 {
                write!(f, "z")?;
            }
            if i > 1 {
                write!(f, "^{i}")?;
            }
            first = false;
        }
        if first {
            write!(f, "0")?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Character {
    pub degree: usize,
    pub values: Vec<RootSum>,
    pub indicator: i8,
    pub conjugate: usize,
}

#[derive(Debug, Clone)]
pub struct Characters<'g> {
    pub(super) group: &'g Group,
    pub(super) rows: Vec<Character>,
    pub(super) field: Field,
    prime: usize,
    pub(super) peak: Arc<AtomicU32>,
}

impl Group {
    pub fn characters(&self) -> Result<Characters<'_>> {
        let mut f = Field::new(self.exponent)?;
        let split = split::prime_and_root(self)?;
        let spectra = split::spectra(self, split)?;
        let mut rows: Vec<Character> = Vec::with_capacity(spectra.len());
        for row in spectra {
            let degree = row[0].len();
            let mut values = Vec::with_capacity(row.len());
            for powers in row {
                let mut sum = [0; MAX_PERIOD];
                for k in powers {
                    f.arithmetic.add(&mut sum[k], 1)?;
                }
                values.push(RootSum::reduce(&mut f, sum)?);
            }
            let mut square_sum = [0; MAX_PERIOD];
            for c in &self.classes {
                values[c.powers[2 % self.exponent]].add_to(
                    &mut f,
                    &mut square_sum,
                    c.members.len() as i64,
                )?;
            }
            f.reduce(&mut square_sum)?;
            let indicator = quotient(&square_sum, self.order() as i64)?;
            if !(-1..=1).contains(&indicator) {
                return Err(Error::Inconsistent("invalid Frobenius-Schur indicator"));
            }
            rows.push(Character {
                degree,
                values,
                indicator: indicator as i8,
                conjugate: usize::MAX,
            });
        }
        for i in 0..rows.len() {
            let j = rows
                .iter()
                .position(|b| {
                    self.classes
                        .iter()
                        .enumerate()
                        .all(|(k, c)| b.values[k] == rows[i].values[c.inverse])
                })
                .ok_or(Error::Inconsistent("missing conjugate character"))?;
            if (i == j) != (rows[i].indicator != 0) {
                return Err(Error::Inconsistent("indicator and conjugation disagree"));
            }
            rows[i].conjugate = j;
        }
        let table = Characters {
            group: self,
            rows,
            prime: split.0,
            peak: Arc::new(AtomicU32::new(f.arithmetic.peak())),
            field: f,
        };
        table.verify()?;
        Ok(table)
    }
}

pub(super) fn quotient(p: &Sum, den: i64) -> Result<i64> {
    if den <= 0 || p[0] % den != 0 || p[1..].iter().any(|&x| x != 0) {
        return Err(Error::Inconsistent("non-integral scalar"));
    }
    Ok(p[0] / den)
}

impl Characters<'_> {
    pub fn rows(&self) -> &[Character] {
        &self.rows
    }
    /// The actual auxiliary prime used before the characteristic-zero lift.
    pub fn splitting_prime(&self) -> usize {
        self.prime
    }

    /// Highest magnitude bit width observed in integral cyclotomic arithmetic
    /// for this table, its clones and the projectors derived from them.
    /// Construct a new table for a separate measurement.
    pub fn peak_coefficient_bits(&self) -> u32 {
        self.peak.load(Ordering::Relaxed)
    }

    /// Both orthogonality relations are checked over the cyclotomic
    /// integers after lifting. Positive integral degrees exclude the
    /// sign ambiguity of a row checked by inner products alone.
    pub fn verify(&self) -> Result<()> {
        let g = self.group;
        let n = g.order();
        let classes = &g.classes;
        let mut f = self.field.clone();
        if self.rows.len() != classes.len()
            || self
                .rows
                .iter()
                .any(|r| r.degree > n || r.values.len() != classes.len())
            || self.rows.iter().map(|r| r.degree * r.degree).sum::<usize>() != n
        {
            return Err(Error::Inconsistent("sum of squared degrees"));
        }
        for (i, a) in self.rows.iter().enumerate() {
            if a.degree == 0
                || !n.is_multiple_of(a.degree)
                || a.values[0].integer() != Some(a.degree as i64)
                || self.rows.get(a.conjugate).is_none_or(|b| b.conjugate != i)
            {
                return Err(Error::Inconsistent(
                    "invalid character degree or conjugation",
                ));
            }
            for (j, b) in self.rows[..=i].iter().enumerate() {
                let mut sum = [0; MAX_PERIOD];
                for (k, c) in classes.iter().enumerate() {
                    a.values[k].product_into(
                        &b.values[c.inverse],
                        &mut f,
                        &mut sum,
                        c.members.len() as i64,
                    )?;
                }
                f.reduce(&mut sum)?;
                // A wrong cell may leave a non-rational inner product. Compare
                // the full reduced numerator before any integer division.
                let expected = if i == j { n as i64 } else { 0 };
                if sum[0] != expected || sum[1..].iter().any(|&x| x != 0) {
                    return Err(Error::Inconsistent("character rows are not orthonormal"));
                }
            }
        }
        for (j, c) in classes.iter().enumerate() {
            for k in 0..=j {
                let mut sum = [0; MAX_PERIOD];
                for row in &self.rows {
                    row.values[k].product_into(&row.values[c.inverse], &mut f, &mut sum, 1)?;
                }
                f.reduce(&mut sum)?;
                let expected = if k == j {
                    (n / c.members.len()) as i64
                } else {
                    0
                };
                if sum[0] != expected || sum[1..].iter().any(|&x| x != 0) {
                    return Err(Error::Inconsistent("character column relation"));
                }
            }
        }
        // Orthogonality alone cannot validate the metadata that determines
        // real block types. Recompute the indicator directly from element
        // products, independently of the class power map used in the lift.
        for (i, a) in self.rows.iter().enumerate() {
            let b = &self.rows[a.conjugate];
            if classes
                .iter()
                .enumerate()
                .any(|(k, c)| a.values[k] != b.values[c.inverse])
                || (i == a.conjugate) != (a.indicator != 0)
            {
                return Err(Error::Inconsistent("wrong conjugate character"));
            }
            let mut sum = [0; MAX_PERIOD];
            for (j, products) in g.table().iter().enumerate() {
                let square = g.class_map()[usize::from(products[j])];
                a.values[square].add_to(&mut f, &mut sum, 1)?;
            }
            f.reduce(&mut sum)?;
            if !(-1..=1).contains(&a.indicator)
                || sum[0] != n as i64 * i64::from(a.indicator)
                || sum[1..].iter().any(|&x| x != 0)
            {
                return Err(Error::Inconsistent("wrong Frobenius-Schur indicator"));
            }
        }
        self.peak.fetch_max(f.arithmetic.peak(), Ordering::Relaxed);
        Ok(())
    }

    pub fn multiplicities(&self, action: &[SignedPermOp]) -> Result<Vec<usize>> {
        let g = self.group;
        let dim = g.validate_action(action)?;
        let traces: Vec<i64> = action
            .iter()
            .map(|op| {
                op.perm
                    .iter()
                    .enumerate()
                    .filter(|&(i, j)| i == *j)
                    .map(|(i, _)| i64::from(op.signs[i]))
                    .sum()
            })
            .collect();
        let mut f = self.field.clone();
        let mut dimensions = 0;
        let mut result = Vec::new();
        for row in &self.rows {
            let mut sum = [0; MAX_PERIOD];
            for c in &g.classes {
                let t = traces[usize::from(c.members[0])];
                if c.members.iter().any(|&i| traces[usize::from(i)] != t) {
                    return Err(Error::Inconsistent("trace is not a class function"));
                }
                row.values[c.inverse].add_to(&mut f, &mut sum, t * c.members.len() as i64)?;
            }
            f.reduce(&mut sum)?;
            let m = usize::try_from(quotient(&sum, g.order() as i64)?)
                .map_err(|_| Error::Inconsistent("negative multiplicity"))?;
            dimensions += m * row.degree;
            result.push(m);
        }
        if dimensions != dim {
            return Err(Error::Inconsistent("character reconstruction dimension"));
        }
        self.peak.fetch_max(f.arithmetic.peak(), Ordering::Relaxed);
        Ok(result)
    }
}

#[test]
fn positive_degree_and_d5_row_values_are_both_checked() {
    let g = Group::family(super::Presentation::Dihedral(5)).unwrap();
    let mut table = g.characters().unwrap();
    let planes: Vec<_> = table
        .rows()
        .iter()
        .enumerate()
        .filter_map(|(i, r)| (r.degree == 2).then_some(i))
        .collect();
    assert_eq!(planes.len(), 2);
    let a = planes[0];
    let mut swapped = table.clone();
    swapped.rows[a].conjugate = planes[1];
    swapped.rows[planes[1]].conjugate = a;
    assert!(matches!(
        swapped.verify(),
        Err(Error::Inconsistent("wrong conjugate character"))
    ));
    swapped.rows[a].conjugate = usize::MAX;
    assert!(matches!(
        swapped.verify(),
        Err(Error::Inconsistent(
            "invalid character degree or conjugation"
        ))
    ));
    let mut mistyped = table.clone();
    mistyped.rows[a].indicator = -1;
    assert!(matches!(
        mistyped.verify(),
        Err(Error::Inconsistent("wrong Frobenius-Schur indicator"))
    ));
    let rotation = g.class_map()[g.generators()[0]];
    let mut changed = table.clone();
    changed.rows[a].values[rotation] = table.rows[planes[1]].values[rotation].clone();
    assert!(matches!(
        changed.verify(),
        Err(Error::Inconsistent("character rows are not orthonormal"))
    ));
    // Global negation preserves every Hermitian orthogonality equation.
    for value in &mut table.rows[a].values {
        for c in &mut value.coefficients {
            *c = -*c;
        }
    }
    assert!(matches!(
        table.verify(),
        Err(Error::Inconsistent(
            "invalid character degree or conjugation"
        ))
    ));
}

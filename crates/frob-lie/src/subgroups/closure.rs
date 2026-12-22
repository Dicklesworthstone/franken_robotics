//! A single reduction of [A | I] gives both RREF(A) and the change of
//! basis needed to express each bracket in the supplied coordinates.
//! If A is dependent, pivots of its transpose identify exactly which
//! input rows are redundant, in declaration order.

use super::{
    Arithmetic, Budget, ClassifyError, ClosureWitness, Constants, Direction, JointSubgroup,
    JointVerdict, Q, Screw, ScrewBasis, classification,
};
use crate::exact::linalg::{Reduction, rref, solve};

pub(super) fn cross(a: &[Q], b: &[Q], budget: &mut Budget) -> Result<Direction, Arithmetic> {
    let mut out = [0; 3].map(Q::from);
    for (i, entry) in out.iter_mut().enumerate() {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        let u = a[j].times(&b[k], budget)?;
        let v = a[k].times(&b[j], budget)?;
        *entry = u.minus(&v, budget)?;
    }
    Ok(out)
}

pub(super) fn dot(a: &[Q], b: &[Q], budget: &mut Budget) -> Result<Q, Arithmetic> {
    let mut sum = Q::from(0);
    for (x, y) in a.iter().zip(b) {
        if !x.is_zero() && !y.is_zero() {
            let term = x.times(y, budget)?;
            sum = sum.plus(&term, budget)?;
        }
    }
    Ok(sum)
}

pub(super) fn bracket(a: &Screw, b: &Screw, budget: &mut Budget) -> Result<Screw, Arithmetic> {
    let [x, y, z] = cross(a, b, budget)?;
    if frob_core::planted!(crate::planted::CATALOG, "nc-0464") {
        // KA-039. This debug-only mutant turns a rotation plus transverse
        // translation into an apparently closed cylindrical pair.
        return Ok([x, y, z, Q::from(0), Q::from(0), Q::from(0)]);
    }
    let u = cross(a, &b[3..], budget)?;
    let v = cross(b, &a[3..], budget)?;
    Ok([
        x,
        y,
        z,
        u[0].minus(&v[0], budget)?,
        u[1].minus(&v[1], budget)?,
        u[2].minus(&v[2], budget)?,
    ])
}

pub(super) fn independent(
    input: &[Screw],
    n: usize,
    budget: &mut Budget,
) -> Result<Vec<usize>, Arithmetic> {
    let transpose = (0..n)
        .map(|j| input.iter().map(|row| row[j].clone()).collect())
        .collect::<Vec<Vec<_>>>();
    Ok(rref(budget, &transpose)?.pivots)
}

fn reduce(input: &[Screw], budget: &mut Budget) -> Result<Reduction<Q>, ClassifyError> {
    let n = input.len();
    if n <= 6 {
        let augmented = input
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut row = s.to_vec();
                row.extend((0..n).map(|j| Q::from(i64::from(i == j))));
                row
            })
            .collect::<Vec<_>>();
        let reduced = rref(budget, &augmented)?;
        if reduced.pivots.len() == n && reduced.pivots.iter().all(|&p| p < 6) {
            return Ok(reduced);
        }
    }
    let independent = independent(input, 6, budget)?;
    Err(ClassifyError::Degenerate {
        rank: independent.len(),
        dependent: (0..n).filter(|k| !independent.contains(k)).collect(),
    })
}

// Membership is decided in the canonical reduced basis. Its pivot columns
// form an identity matrix, so x[p_i] are the only possible coefficients.
fn coordinates(
    reduction: &Reduction<Q>,
    x: &Screw,
    budget: &mut Budget,
) -> Result<Option<Vec<Q>>, Arithmetic> {
    let mut residual = x.clone();
    let mut c = vec![Q::from(0); reduction.rows.len()];
    for (&pivot, row) in reduction.pivots.iter().zip(&reduction.rows) {
        let scale = &x[pivot];
        if scale.is_zero() {
            continue;
        }
        for (value, q) in residual.iter_mut().zip(row) {
            if !q.is_zero() {
                *value = value.minus(&scale.times(q, budget)?, budget)?;
            }
        }
        for (value, q) in c.iter_mut().zip(&row[6..]) {
            if !q.is_zero() {
                *value = value.plus(&scale.times(q, budget)?, budget)?;
            }
        }
    }
    Ok(residual.iter().all(Q::is_zero).then_some(c))
}

enum Table {
    Closed(Constants),
    Missing(usize, usize, Box<Screw>),
}

fn table(
    input: &[Screw],
    reduction: &Reduction<Q>,
    budget: &mut Budget,
) -> Result<Table, Arithmetic> {
    let n = input.len();
    let mut constants = vec![vec![vec![Q::from(0); n]; n]; n];
    for (i, left) in input.iter().enumerate() {
        for (j, right) in input.iter().enumerate().skip(i + 1) {
            let x = bracket(left, right, budget)?;
            let Some(c) = coordinates(reduction, &x, budget)? else {
                return Ok(Table::Missing(i, j, Box::new(x)));
            };
            for (target, scalar) in constants[j][i].iter_mut().zip(&c) {
                if !scalar.is_zero() {
                    *target = Q::from(0).minus(scalar, budget)?;
                }
            }
            constants[i][j] = c;
        }
    }
    Ok(Table::Closed(constants))
}

pub(super) fn reduced_constants(
    input: &[Screw],
    budget: &mut Budget,
) -> Result<Constants, ClassifyError> {
    let reduction = reduce(input, budget)?;
    match table(input, &reduction, budget)? {
        Table::Closed(c) => Ok(c),
        Table::Missing(..) => Err(Arithmetic::InvalidShape.into()),
    }
}

fn separator(
    input: &[Screw],
    pair: (usize, usize),
    x: &Screw,
    budget: &mut Budget,
) -> Result<ClosureWitness, Arithmetic> {
    // For full row rank, the Gram matrix is positive definite. Solve once
    // for the projection, then subtract it in the original six coordinates.
    let mut gram = Vec::with_capacity(input.len());
    let mut y = Vec::with_capacity(input.len());
    for u in input {
        let mut row = Vec::with_capacity(input.len());
        for v in input {
            row.push(dot(u, v, budget)?);
        }
        gram.push(row);
        y.push(dot(u, x, budget)?);
    }
    let weights = solve(budget, &gram, &y)?;
    let mut w = x.clone();
    for (row, a) in input.iter().zip(weights) {
        for (w_k, b) in w.iter_mut().zip(row) {
            *w_k = w_k.minus(&a.times(b, budget)?, budget)?;
        }
    }
    let value = dot(&w, x, budget)?;
    if value.is_zero() || value != dot(&w, &w, budget)? {
        return Err(Arithmetic::InvalidShape);
    }
    Ok(ClosureWitness::NotClosed {
        covector: Box::new(w),
        pair,
        value,
    })
}

pub(super) fn classify(
    input: &ScrewBasis,
    budget: &mut Budget,
) -> Result<JointVerdict, ClassifyError> {
    let mut basis = input.screws.clone();
    let mut extension = Vec::new();
    let mut first = None;
    let group = loop {
        let change = reduce(&basis, budget)?;
        match table(&basis, &change, budget)? {
            Table::Missing(i, j, x) => {
                if basis.len() >= 6 {
                    return Err(Arithmetic::InvalidShape.into());
                }
                if first.is_none() {
                    first = Some(separator(&basis, (i, j), &x, budget)?);
                }
                extension.push([i as u8, j as u8]);
                basis.push(*x);
            }
            Table::Closed(structure_constants) => {
                let reduced = change
                    .rows
                    .iter()
                    .map(|row| std::array::from_fn(|i| row[i].clone()))
                    .collect::<Vec<Screw>>();
                let angular_rows = independent(&basis, 3, budget)?;
                let (class, normal_form) =
                    classification::normal_form(&reduced, angular_rows.len(), budget)?;
                let (digest, frame_digest) = classification::digests(&class, &reduced)?;
                break JointSubgroup {
                    class,
                    screws: ScrewBasis::new(basis),
                    normal_form,
                    angular_rows: angular_rows.into_iter().map(|k| k as u8).collect(),
                    witness: ClosureWitness::Closed {
                        structure_constants,
                    },
                    reduced: ScrewBasis::new(reduced),
                    digest,
                    frame_digest,
                };
            }
        }
    };
    let Some(witness) = first else {
        return Ok(JointVerdict::Subgroup(Box::new(group)));
    };
    let factors = input
        .screws
        .iter()
        .map(|x| classification::factor(x, budget))
        .collect::<Result<_, _>>()?;
    Ok(JointVerdict::Product {
        screws: input.clone(),
        factors,
        generated: group.class.clone(),
        witness,
        extension,
        closure: Box::new(group),
    })
}

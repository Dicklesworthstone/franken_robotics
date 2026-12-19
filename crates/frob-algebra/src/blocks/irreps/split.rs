//! Split the class algebra over a small auxiliary prime, then recover
//! integral eigenvalue multiplicities from the class power maps. All
//! dimensions and spectra are checked again in characteristic zero.

use super::{Error, Group, Result};

type Matrix = Vec<Vec<usize>>;

fn power(mut x: usize, mut k: usize, p: usize) -> usize {
    let mut y = 1;
    while k > 0 {
        if k & 1 != 0 {
            y = y * x % p;
        }
        x = x * x % p;
        k >>= 1;
    }
    y
}

pub(super) fn prime_and_root(g: &Group) -> Result<(usize, usize)> {
    let e = g.exponent;
    // The supported exponents are at most 22. This bounded search also
    // handles the trivial group, whose primitive root must be 1.
    for p in 3..=251 {
        if p * p <= 4 * g.order()
            || !(p - 1).is_multiple_of(e)
            || (2..p)
                .take_while(|d| d * d <= p)
                .any(|d| p.is_multiple_of(d))
        {
            continue;
        }
        for w in 1..p {
            if power(w, e, p) == 1 && (1..e).all(|k| power(w, k, p) != 1) {
                return Ok((p, w));
            }
        }
    }
    Err(Error::Inconsistent("no splitting prime"))
}

fn class_matrices(g: &Group) -> Result<Vec<Matrix>> {
    let r = g.classes.len();
    let mut m: Vec<Matrix> = vec![vec![vec![0; r]; r]; r];
    for (x, row) in g.mul.iter().enumerate() {
        for (y, &z) in row.iter().enumerate() {
            m[g.class_of[x]][g.class_of[y]][g.class_of[usize::from(z)]] += 1;
        }
    }
    for a in &mut m {
        for row in a {
            for (count, c) in row.iter_mut().zip(&g.classes) {
                if !(*count).is_multiple_of(c.members.len()) {
                    return Err(Error::Inconsistent("nonintegral structure constant"));
                }
                *count /= c.members.len();
            }
        }
    }
    Ok(m)
}

// Vectors in the returned basis are stored as rows. The input rows
// are equations and the columns are coordinates in the current space.
fn kernel(mut m: Matrix, p: usize) -> Matrix {
    let n = m[0].len();
    let mut pivots = Vec::new();
    for col in 0..n {
        let i = pivots.len();
        let Some(pivot) = (i..m.len()).find(|&j| m[j][col] != 0) else {
            continue;
        };
        m.swap(i, pivot);
        let scale = power(m[i][col], p - 2, p);
        for x in &mut m[i] {
            *x = (*x * scale) % p;
        }
        let ref_row = m[i].clone();
        for (j, row) in m.iter_mut().enumerate() {
            if i == j || row[col] == 0 {
                continue;
            }
            let factor = p - row[col];
            for (x, &r) in row.iter_mut().zip(&ref_row) {
                *x = (*x + r * factor) % p;
            }
        }
        pivots.push(col);
    }
    let mut basis = vec![];
    for j in 0..n {
        if pivots.contains(&j) {
            continue;
        }
        let mut v = vec![0; n];
        v[j] = 1;
        for (row, &i) in m.iter().zip(&pivots) {
            v[i] = (p - row[j]) % p;
        }
        basis.push(v);
    }
    basis
}

fn dot(row: &[usize], v: &[usize], p: usize) -> usize {
    row.iter().zip(v).map(|(x, y)| x * y).sum::<usize>() % p
}

fn split(m: &Matrix, space: &Matrix, p: usize) -> Result<Vec<Matrix>> {
    let image: Matrix = m
        .iter()
        .map(|row| space.iter().map(|v| dot(row, v, p)).collect())
        .collect();
    let mut out = Vec::new();
    let mut found = 0;
    for lambda in 0..p {
        let mut shifted = image.clone();
        for (i, row) in shifted.iter_mut().enumerate() {
            for (x, v) in row.iter_mut().zip(space) {
                *x = (*x + (p - lambda) * v[i]) % p;
            }
        }
        let coeffs = kernel(shifted, p);
        if coeffs.is_empty() {
            continue;
        }
        found += coeffs.len();
        let mut piece = Vec::new();
        for coeff in coeffs {
            let mut v = vec![0; m.len()];
            for (a, b) in coeff.into_iter().zip(space) {
                for (x, &y) in v.iter_mut().zip(b) {
                    *x = (*x + a * y) % p;
                }
            }
            piece.push(v);
        }
        out.push(piece);
        if found == space.len() {
            break;
        }
    }
    if found != space.len() {
        return Err(Error::Inconsistent("class eigenspaces do not span"));
    }
    Ok(out)
}

fn lines(matrices: &[Matrix], p: usize) -> Result<Matrix> {
    let r = matrices.len();
    let mut identity = vec![vec![0; r]; r];
    for (i, row) in identity.iter_mut().enumerate() {
        row[i] = 1;
    }
    let mut spaces = vec![identity];
    for m in matrices.iter().skip(1) {
        let mut next = vec![];
        for s in spaces {
            if s.len() == 1 {
                next.push(s);
            } else {
                next.extend(split(m, &s, p)?);
            }
        }
        spaces = next;
        if spaces.len() == r {
            break;
        }
    }
    if spaces.len() != r || spaces.iter().any(|s| s.len() != 1) {
        return Err(Error::Inconsistent("unseparated character lines"));
    }
    let mut rows = Vec::new();
    for mut v in spaces.into_iter().flatten() {
        if v[0] == 0 {
            return Err(Error::Inconsistent("zero central character"));
        }
        let scale = power(v[0], p - 2, p);
        for x in &mut v {
            *x = *x * scale % p;
        }
        for (m, &lambda) in matrices.iter().zip(&v) {
            if m.iter()
                .zip(&v)
                .any(|(row, &x)| dot(row, &v, p) != lambda * x % p)
            {
                return Err(Error::Inconsistent("joint eigenvector"));
            }
        }
        rows.push(v);
    }
    Ok(rows)
}
/// For each complex row and each class, list the exponents of its
/// eigenvalues, repeated according to their integer multiplicities.
pub(super) fn spectra(g: &Group, (p, w): (usize, usize)) -> Result<Vec<Matrix>> {
    let m = class_matrices(g)?;
    let mut lifted = Vec::new();
    let e = g.exponent;
    let inv_e = power(e, p - 2, p);
    let inv_sizes: Vec<_> = g
        .classes
        .iter()
        .map(|c| power(c.members.len(), p - 2, p))
        .collect();
    let fourier: Matrix = (0..e)
        .map(|k| (0..e).map(|l| power(w, (e - k * l % e) % e, p)).collect())
        .collect();
    for v in lines(&m, p)? {
        let norm = g
            .classes
            .iter()
            .enumerate()
            .map(|(i, c)| v[i] * v[c.inverse] * inv_sizes[i])
            .sum::<usize>()
            % p;
        let d = (1..=g.order())
            .take_while(|x| x * x <= g.order())
            .find(|x| x * x * norm % p == g.order() % p)
            .ok_or(Error::Inconsistent("central character degree"))?;
        if !g.order().is_multiple_of(d) {
            return Err(Error::Inconsistent("non-dividing degree"));
        }
        let trace: Vec<_> = v
            .iter()
            .zip(&inv_sizes)
            .map(|(&x, &s)| x * s * d % p)
            .collect();
        let mut row = Vec::new();
        for c in &g.classes {
            let at: Vec<_> = c.powers.iter().map(|&i| trace[i]).collect();
            let mut exponents = Vec::new();
            for (k, wave) in fourier.iter().enumerate() {
                let count = inv_e * dot(wave, &at, p) % p;
                if exponents.len() + count > d {
                    return Err(Error::Inconsistent(
                        "eigenvalue multiplicity exceeds degree",
                    ));
                }
                exponents.extend(std::iter::repeat_n(k, count));
            }
            if exponents.len() != d {
                return Err(Error::Inconsistent("incomplete spectrum"));
            }
            row.push(exponents);
        }
        lifted.push(row);
    }
    // Sorting by the defining words first labels cyclic characters by
    // increasing frequency even when the class order changes.
    lifted.sort_by(|a, b| {
        a[0].len()
            .cmp(&b[0].len())
            .then_with(|| {
                g.generators
                    .iter()
                    .map(|&i| &a[g.class_of[i]])
                    .cmp(g.generators.iter().map(|&i| &b[g.class_of[i]]))
            })
            .then_with(|| a.cmp(b))
    });
    Ok(lifted)
}

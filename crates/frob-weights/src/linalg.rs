//! Pure safe-Rust `f64` linear algebra for `frob-weights` and `frob-worldmodel`:
//! dense matrices, `matmul`, exact Jacobi symmetric eigendecomposition, one-sided
//! Jacobi SVD with canonicalized eigenvector/singular-vector signs (D2), and SVD ridge solve.

use crate::WeightsError;

/// Singular directions at or below this fraction of the largest singular
/// value are treated as numerical null directions by the Jacobi solver.
pub(crate) const SVD_RELATIVE_RANK_TOLERANCE: f64 = 1e-15;

/// Row-major dense `f64` matrix (`rows x cols`).
#[derive(Debug, Clone, PartialEq)]
pub struct Matrix {
    pub rows: usize,
    pub cols: usize,
    pub data: Vec<f64>,
}

/// Result of symmetric eigendecomposition `A = V diag(values) V^T` (descending order).
#[derive(Debug, Clone, PartialEq)]
pub struct SymEigen {
    pub values: Vec<f64>,
    /// Columns are unit eigenvectors (`n x n`), sign-canonicalized for determinism.
    pub vectors: Matrix,
}

/// Thin SVD `A (m x n) = U (m x k) diag(s) Vt (k x n)` with `k = min(m, n)`, descending `s`.
#[derive(Debug, Clone, PartialEq)]
pub struct ThinSvd {
    pub u: Matrix,
    pub s: Vec<f64>,
    pub vt: Matrix,
}

impl Matrix {
    pub fn zeros(rows: usize, cols: usize) -> Self {
        Self {
            rows,
            cols,
            data: vec![0.0; rows.saturating_mul(cols)],
        }
    }

    pub fn identity(n: usize) -> Self {
        let mut m = Self::zeros(n, n);
        for i in 0..n {
            m.set(i, i, 1.0);
        }
        m
    }

    pub fn from_vec(rows: usize, cols: usize, data: Vec<f64>) -> Result<Self, WeightsError> {
        if rows.checked_mul(cols) != Some(data.len()) {
            return Err(WeightsError::ShapeMismatch {
                context: "Matrix::from_vec".to_owned(),
                expected: vec![rows, cols],
                observed: vec![data.len()],
            });
        }
        if data.iter().any(|x| !x.is_finite()) {
            return Err(WeightsError::NonFinite {
                context: "Matrix::from_vec".to_owned(),
            });
        }
        Ok(Self { rows, cols, data })
    }

    #[inline]
    #[must_use]
    pub fn get(&self, r: usize, c: usize) -> f64 {
        self.data[r * self.cols + c]
    }

    #[inline]
    pub fn set(&mut self, r: usize, c: usize, v: f64) {
        self.data[r * self.cols + c] = v;
    }

    #[must_use]
    pub fn transpose(&self) -> Self {
        let mut out = Self::zeros(self.cols, self.rows);
        for r in 0..self.rows {
            for c in 0..self.cols {
                out.set(c, r, self.get(r, c));
            }
        }
        out
    }

    #[must_use]
    pub fn frobenius_norm(&self) -> f64 {
        let mut scale = 0.0_f64;
        let mut has_inf = false;
        for &x in &self.data {
            if x.is_nan() {
                return f64::NAN;
            }
            if x.is_infinite() {
                has_inf = true;
                continue;
            }
            let ax = x.abs();
            if ax > scale {
                scale = ax;
            }
        }
        if has_inf {
            return f64::INFINITY;
        }
        if scale == 0.0 {
            return 0.0;
        }
        let sum_sq: f64 = self
            .data
            .iter()
            .map(|&x| {
                let s = x / scale;
                s * s
            })
            .sum();
        scale * sum_sq.sqrt()
    }

    pub fn add(&self, other: &Self) -> Result<Self, WeightsError> {
        if self.rows != other.rows || self.cols != other.cols {
            return Err(WeightsError::ShapeMismatch {
                context: "Matrix::add".to_owned(),
                expected: vec![self.rows, self.cols],
                observed: vec![other.rows, other.cols],
            });
        }
        let data = self
            .data
            .iter()
            .zip(other.data.iter())
            .map(|(a, b)| a + b)
            .collect();
        Ok(Self {
            rows: self.rows,
            cols: self.cols,
            data,
        })
    }

    pub fn sub(&self, other: &Self) -> Result<Self, WeightsError> {
        if self.rows != other.rows || self.cols != other.cols {
            return Err(WeightsError::ShapeMismatch {
                context: "Matrix::sub".to_owned(),
                expected: vec![self.rows, self.cols],
                observed: vec![other.rows, other.cols],
            });
        }
        let data = self
            .data
            .iter()
            .zip(other.data.iter())
            .map(|(a, b)| a - b)
            .collect();
        Ok(Self {
            rows: self.rows,
            cols: self.cols,
            data,
        })
    }

    #[must_use]
    pub fn scale(&self, factor: f64) -> Self {
        Self {
            rows: self.rows,
            cols: self.cols,
            data: self.data.iter().map(|x| x * factor).collect(),
        }
    }

    pub fn matmul(&self, rhs: &Self) -> Result<Self, WeightsError> {
        if self.cols != rhs.rows {
            return Err(WeightsError::ShapeMismatch {
                context: "Matrix::matmul".to_owned(),
                expected: vec![self.rows, self.cols],
                observed: vec![rhs.rows, rhs.cols],
            });
        }
        let mut out = Self::zeros(self.rows, rhs.cols);
        for i in 0..self.rows {
            for k in 0..self.cols {
                let a = self.get(i, k);
                if a == 0.0 {
                    continue;
                }
                let out_row = &mut out.data[i * rhs.cols..(i + 1) * rhs.cols];
                let rhs_row = &rhs.data[k * rhs.cols..(k + 1) * rhs.cols];
                for j in 0..rhs.cols {
                    out_row[j] += a * rhs_row[j];
                }
            }
        }
        Ok(out)
    }

    pub fn mul_vec(&self, x: &[f64]) -> Result<Vec<f64>, WeightsError> {
        if self.cols != x.len() {
            return Err(WeightsError::ShapeMismatch {
                context: "Matrix::mul_vec".to_owned(),
                expected: vec![self.cols],
                observed: vec![x.len()],
            });
        }
        let mut y = vec![0.0; self.rows];
        for i in 0..self.rows {
            let row = &self.data[i * self.cols..(i + 1) * self.cols];
            let mut acc = 0.0;
            for j in 0..self.cols {
                acc += row[j] * x[j];
            }
            y[i] = acc;
        }
        Ok(y)
    }
}

/// Canonicalize the sign of a column vector so its largest-magnitude entry is positive (D2),
/// returning `true` when the vector's sign was negated.
fn canonicalize_sign_flipped(v: &mut [f64]) -> bool {
    let max_abs = v.iter().map(|x| x.abs()).fold(0.0_f64, f64::max);
    if max_abs == 0.0 || !max_abs.is_finite() {
        for x in v.iter_mut() {
            if *x == 0.0 {
                *x = 0.0;
            }
        }
        return false;
    }
    let tie_tol = 1e-15 * max_abs;
    let mut best_idx = 0usize;
    let mut best_abs = 0.0_f64;
    for (i, &val) in v.iter().enumerate() {
        let a = val.abs();
        if a > best_abs + tie_tol {
            best_abs = a;
            best_idx = i;
        }
    }
    let flipped = best_abs > 0.0 && v[best_idx] < 0.0;
    if flipped {
        for x in v.iter_mut() {
            *x = -*x;
        }
    }
    for x in v.iter_mut() {
        if *x == 0.0 {
            *x = 0.0; // clear -0.0
        }
    }
    flipped
}

/// Canonicalize the sign of a column vector so its largest-magnitude entry is positive (D2).
pub fn canonicalize_sign(v: &mut [f64]) {
    let _ = canonicalize_sign_flipped(v);
}

/// Exact cyclic Jacobi eigendecomposition for a real symmetric `n x n` matrix.
///
/// Symmetrizes `(A + A^T) / 2`, iterates Jacobi rotations until off-diagonal
/// norm `< 1e-14`, sorts eigenvalues descending, and sign-canonicalizes eigenvectors.
pub fn jacobi_symmetric_eigen(mat: &Matrix) -> Result<SymEigen, WeightsError> {
    if mat.rows != mat.cols {
        return Err(WeightsError::ShapeMismatch {
            context: "jacobi_symmetric_eigen requires square matrix".to_owned(),
            expected: vec![mat.rows, mat.rows],
            observed: vec![mat.rows, mat.cols],
        });
    }
    if mat.data.iter().any(|x| !x.is_finite()) {
        return Err(WeightsError::NonFinite {
            context: "jacobi_symmetric_eigen".to_owned(),
        });
    }
    let n = mat.rows;
    if n == 0 {
        return Ok(SymEigen {
            values: Vec::new(),
            vectors: Matrix::zeros(0, 0),
        });
    }

    let mut a = Matrix::zeros(n, n);
    let mut scale = 0.0_f64;
    for i in 0..n {
        for j in 0..n {
            let sym = 0.5 * mat.get(i, j) + 0.5 * mat.get(j, i);
            let abs_s = sym.abs();
            if abs_s > scale {
                scale = abs_s;
            }
            a.set(i, j, sym);
        }
    }
    let mut v = Matrix::identity(n);

    if scale > 0.0 {
        for x in &mut a.data {
            *x /= scale;
        }
        let max_sweeps = 128usize;
        let eps = 1e-14_f64;

        for _sweep in 0..max_sweeps {
            let mut max_off = 0.0_f64;
            for p in 0..n {
                for q in (p + 1)..n {
                    let apq = a.get(p, q);
                    let abs_apq = apq.abs();
                    if abs_apq > max_off {
                        max_off = abs_apq;
                    }
                    if abs_apq <= eps {
                        continue;
                    }
                    let app = a.get(p, p);
                    let aqq = a.get(q, q);
                    let tau = (aqq - app) / (2.0 * apq);
                    let hypot = tau.hypot(1.0);
                    let t = if tau >= 0.0 {
                        1.0 / (tau + hypot)
                    } else {
                        -1.0 / (-tau + hypot)
                    };
                    let c = 1.0 / t.hypot(1.0);
                    let s = t * c;

                    a.set(p, p, app - t * apq);
                    a.set(q, q, aqq + t * apq);
                    a.set(p, q, 0.0);
                    a.set(q, p, 0.0);

                    for k in 0..n {
                        if k != p && k != q {
                            let akp = a.get(k, p);
                            let akq = a.get(k, q);
                            let np = c * akp - s * akq;
                            let nq = s * akp + c * akq;
                            a.set(k, p, np);
                            a.set(p, k, np);
                            a.set(k, q, nq);
                            a.set(q, k, nq);
                        }
                        let vkp = v.get(k, p);
                        let vkq = v.get(k, q);
                        v.set(k, p, c * vkp - s * vkq);
                        v.set(k, q, s * vkp + c * vkq);
                    }
                }
            }
            if max_off <= eps {
                break;
            }
        }
    }

    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&i, &j| a.get(j, j).total_cmp(&a.get(i, i)).then_with(|| i.cmp(&j)));

    let mut values = Vec::with_capacity(n);
    let mut vectors = Matrix::zeros(n, n);
    let mut col_buf = vec![0.0; n];
    for (new_c, &old_c) in order.iter().enumerate() {
        let eig = if scale > 0.0 {
            a.get(old_c, old_c) * scale
        } else {
            0.0
        };
        if !eig.is_finite() {
            return Err(WeightsError::NonFinite {
                context: "jacobi_symmetric_eigen".to_owned(),
            });
        }
        values.push(eig);
        for r in 0..n {
            col_buf[r] = v.get(r, old_c);
        }
        canonicalize_sign(&mut col_buf);
        for r in 0..n {
            vectors.set(r, new_c, col_buf[r]);
        }
    }

    Ok(SymEigen { values, vectors })
}

/// Thin SVD by one-sided Jacobi rotations, with singular values in the input units.
pub fn thin_svd(a: &Matrix) -> Result<ThinSvd, WeightsError> {
    thin_svd_with_condition(a).map(|(svd, _)| svd)
}

/// Compute conditioning from the normalized column norms, before restoring units.
/// The public decomposition keeps its original representation and precision.
pub(crate) fn thin_svd_with_condition(a: &Matrix) -> Result<(ThinSvd, f64), WeightsError> {
    if a.data.iter().any(|x| !x.is_finite()) {
        return Err(WeightsError::NonFinite {
            context: "thin_svd".to_owned(),
        });
    }
    let m = a.rows;
    let n = a.cols;
    let k = m.min(n);
    if k == 0 {
        return Ok((
            ThinSvd {
                u: Matrix::zeros(m, 0),
                s: Vec::new(),
                vt: Matrix::zeros(0, n),
            },
            f64::INFINITY,
        ));
    }

    if m >= n {
        // Compute one-sided Jacobi SVD directly on columns of A (accurate down to tiny singular values).
        one_sided_jacobi_svd_tall(a)
    } else {
        // Transpose to tall matrix A^T (n x m), compute SVD(A^T) = U_t diag(s) Vt_t,
        // then A = Vt_t^T diag(s) U_t^T.
        let at = a.transpose();
        let (svd_t, condition) = one_sided_jacobi_svd_tall(&at)?;
        let u = svd_t.vt.transpose();
        let vt = svd_t.u.transpose();
        Ok((ThinSvd { u, s: svd_t.s, vt }, condition))
    }
}

/// One-sided Jacobi SVD for `m >= n`: orthogonalizes columns of `B = A V` so `B = U diag(s)`.
fn one_sided_jacobi_svd_tall(a: &Matrix) -> Result<(ThinSvd, f64), WeightsError> {
    let m = a.rows;
    let n = a.cols;
    debug_assert!(m >= n);

    let scale = a.data.iter().map(|x| x.abs()).fold(0.0_f64, f64::max);
    if scale == 0.0 {
        let mut u = Matrix::zeros(m, n);
        for c in 0..n {
            u.set(c, c, 1.0);
        }
        return Ok((
            ThinSvd {
                u,
                s: vec![0.0; n],
                vt: Matrix::identity(n),
            },
            f64::INFINITY,
        ));
    }

    let mut b = Matrix {
        rows: m,
        cols: n,
        data: a.data.iter().map(|&x| x / scale).collect(),
    };
    let mut v = Matrix::identity(n);

    let tol = 1e-14_f64;
    let max_sweeps = 128usize;

    for _sweep in 0..max_sweeps {
        let mut converged = true;
        for p in 0..n {
            for q in (p + 1)..n {
                let mut alpha = 0.0_f64;
                let mut beta = 0.0_f64;
                let mut gamma = 0.0_f64;
                for r in 0..m {
                    let bp = b.get(r, p);
                    let bq = b.get(r, q);
                    alpha += bp * bp;
                    beta += bq * bq;
                    gamma += bp * bq;
                }
                let denom = alpha.sqrt() * beta.sqrt();
                if denom == 0.0 || !denom.is_finite() || gamma.abs() <= tol * denom {
                    continue;
                }
                converged = false;
                let zeta = (beta - alpha) / (2.0 * gamma);
                let hypot = zeta.hypot(1.0);
                let t = if zeta >= 0.0 {
                    1.0 / (zeta + hypot)
                } else {
                    -1.0 / (-zeta + hypot)
                };
                let c = 1.0 / t.hypot(1.0);
                let s = c * t;

                for r in 0..m {
                    let bp = b.get(r, p);
                    let bq = b.get(r, q);
                    b.set(r, p, c * bp - s * bq);
                    b.set(r, q, s * bp + c * bq);
                }
                for r in 0..n {
                    let vp = v.get(r, p);
                    let vq = v.get(r, q);
                    v.set(r, p, c * vp - s * vq);
                    v.set(r, q, s * vp + c * vq);
                }
            }
        }
        if converged {
            break;
        }
    }

    let mut norms = vec![0.0_f64; n];
    for c in 0..n {
        let mut sq = 0.0;
        for r in 0..m {
            let x = b.get(r, c);
            sq += x * x;
        }
        norms[c] = sq.sqrt();
    }

    let sigma_max_scaled = norms.iter().copied().fold(0.0_f64, f64::max);
    let rank_tol = SVD_RELATIVE_RANK_TOLERANCE * sigma_max_scaled;

    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&i, &j| norms[j].total_cmp(&norms[i]).then_with(|| i.cmp(&j)));

    let mut u = Matrix::zeros(m, n);
    let mut vt = Matrix::zeros(n, n);
    let mut s = Vec::with_capacity(n);
    let mut u_col = vec![0.0; m];
    let mut v_col = vec![0.0; n];

    // Keep track of orthonormal columns built so far to complete any rank-deficient U columns cleanly.
    let mut built_u: Vec<Vec<f64>> = Vec::with_capacity(n);

    for (new_idx, &old_c) in order.iter().enumerate() {
        let sigma_scaled = norms[old_c];
        let sigma = sigma_scaled * scale;
        if !sigma.is_finite() {
            return Err(WeightsError::NonFinite {
                context: "thin_svd".to_owned(),
            });
        }
        s.push(sigma);

        for r in 0..n {
            v_col[r] = v.get(r, old_c);
        }
        let flipped = canonicalize_sign_flipped(&mut v_col);

        if sigma_scaled > rank_tol {
            let sign = if flipped { -1.0 } else { 1.0 };
            for r in 0..m {
                u_col[r] = sign * (b.get(r, old_c) / sigma_scaled);
            }
        } else {
            // Find an orthonormal basis vector via modified Gram-Schmidt against built_u.
            u_col.fill(0.0);
            for basis_idx in 0..m {
                u_col.fill(0.0);
                u_col[basis_idx] = 1.0;
                for prev in &built_u {
                    let dot: f64 = u_col.iter().zip(prev.iter()).map(|(x, y)| x * y).sum();
                    for r in 0..m {
                        u_col[r] -= dot * prev[r];
                    }
                }
                let nrm: f64 = u_col.iter().map(|x| x * x).sum::<f64>().sqrt();
                if nrm > 1e-8 {
                    for x in &mut u_col {
                        *x /= nrm;
                    }
                    break;
                }
            }
        }
        built_u.push(u_col.clone());
        for r in 0..m {
            u.set(r, new_idx, u_col[r]);
        }
        for c in 0..n {
            vt.set(new_idx, c, v_col[c]);
        }
    }

    // Subnormal rounding can change the ratio of two nonzero gains.
    // A minimum that rounded all the way to zero remains unreportable.
    let sigma_min_scaled = norms[order[n - 1]];
    let condition = if s[n - 1] > 0.0 && sigma_min_scaled > rank_tol {
        sigma_max_scaled / sigma_min_scaled
    } else {
        f64::INFINITY
    };
    Ok((ThinSvd { u, s, vt }, condition))
}

/// Exact SVD Ridge Regression solver: `w = argmin ||Z w - y||^2 + alpha ||w||^2`.
///
/// Uses `w = V diag(sigma_i / (sigma_i^2 + alpha)) U^T y`.
pub fn ridge_solve_svd(z: &Matrix, y: &[f64], alpha: f64) -> Result<Vec<f64>, WeightsError> {
    if z.rows != y.len() {
        return Err(WeightsError::ShapeMismatch {
            context: "ridge_solve_svd".to_owned(),
            expected: vec![z.rows],
            observed: vec![y.len()],
        });
    }
    if !alpha.is_finite() || alpha < 0.0 || y.iter().any(|v| !v.is_finite()) {
        return Err(WeightsError::NonFinite {
            context: "ridge_solve_svd alpha/target".to_owned(),
        });
    }
    let svd = thin_svd(z)?;
    let k = svd.s.len();
    let mut ut_y = vec![0.0; k];
    for j in 0..k {
        let mut dot = 0.0;
        for i in 0..z.rows {
            dot += svd.u.get(i, j) * y[i];
        }
        ut_y[j] = dot;
    }
    let mut scaled = vec![0.0; k];
    for j in 0..k {
        let sig = svd.s[j];
        scaled[j] = if sig > 0.0 {
            let val = (1.0 / (sig + alpha / sig)) * ut_y[j];
            if !val.is_finite() {
                return Err(WeightsError::NonFinite {
                    context: "ridge_solve_svd".to_owned(),
                });
            }
            val
        } else {
            0.0
        };
    }
    let mut w = vec![0.0; z.cols];
    for j in 0..k {
        let factor = scaled[j];
        for c in 0..z.cols {
            w[c] += svd.vt.get(j, c) * factor;
        }
    }
    if w.iter().any(|x| !x.is_finite()) {
        return Err(WeightsError::NonFinite {
            context: "ridge_solve_svd".to_owned(),
        });
    }
    Ok(w)
}

/// Lower-triangular Cholesky factorization `A = L L^T` for a symmetric positive-definite
/// `n x n` matrix `A` (symmetrizing `(A + A^T) / 2`).
///
/// Refuses non-square, non-finite, or non-positive-definite matrices without allocating
/// beyond `O(n^2)`.
pub fn cholesky_lower(a: &Matrix) -> Result<Matrix, WeightsError> {
    if a.rows != a.cols {
        return Err(WeightsError::ShapeMismatch {
            context: "cholesky_lower requires square matrix".to_owned(),
            expected: vec![a.rows, a.rows],
            observed: vec![a.rows, a.cols],
        });
    }
    if a.data.iter().any(|x| !x.is_finite()) {
        return Err(WeightsError::NonFinite {
            context: "cholesky_lower input".to_owned(),
        });
    }
    let n = a.rows;
    let mut l = Matrix::zeros(n, n);
    for i in 0..n {
        for j in 0..=i {
            let mut sum = 0.5 * a.get(i, j) + 0.5 * a.get(j, i);
            for k in 0..j {
                sum -= l.get(i, k) * l.get(j, k);
            }
            if i == j {
                if !sum.is_finite() || sum <= 0.0 {
                    return Err(WeightsError::NonFinite {
                        context: format!(
                            "cholesky_lower non-positive pivot at index {i} (value={sum})"
                        ),
                    });
                }
                l.set(i, i, sum.sqrt());
            } else {
                let diag = l.get(j, j);
                let val = sum / diag;
                if !val.is_finite() {
                    return Err(WeightsError::NonFinite {
                        context: format!("cholesky_lower non-finite off-diagonal ({i}, {j})"),
                    });
                }
                l.set(i, j, val);
            }
        }
    }
    Ok(l)
}

/// Solve `L L^T X = rhs` given lower-triangular Cholesky factor `L (n x n)` and
/// `rhs (n x m)`, returning `X (n x m)`.
pub fn cholesky_solve_multi(l: &Matrix, rhs: &Matrix) -> Result<Matrix, WeightsError> {
    if l.rows != l.cols || l.rows != rhs.rows {
        return Err(WeightsError::ShapeMismatch {
            context: "cholesky_solve_multi".to_owned(),
            expected: vec![l.rows, l.rows],
            observed: vec![l.rows, l.cols, rhs.rows, rhs.cols],
        });
    }
    if l.data.iter().any(|x| !x.is_finite()) || rhs.data.iter().any(|x| !x.is_finite()) {
        return Err(WeightsError::NonFinite {
            context: "cholesky_solve_multi input".to_owned(),
        });
    }
    let n = l.rows;
    let m = rhs.cols;
    let mut y = Matrix::zeros(n, m);
    // Forward solve: L Y = rhs
    for i in 0..n {
        let diag = l.get(i, i);
        if !diag.is_finite() || diag <= 0.0 {
            return Err(WeightsError::NonFinite {
                context: format!("cholesky_solve_multi invalid diagonal at {i}"),
            });
        }
        for col in 0..m {
            let mut sum = rhs.get(i, col);
            for k in 0..i {
                sum -= l.get(i, k) * y.get(k, col);
            }
            let val = sum / diag;
            if !val.is_finite() {
                return Err(WeightsError::NonFinite {
                    context: "cholesky_solve_multi forward solve overflow".to_owned(),
                });
            }
            y.set(i, col, val);
        }
    }
    // Backward solve: L^T X = Y
    let mut x = Matrix::zeros(n, m);
    for i in (0..n).rev() {
        let diag = l.get(i, i);
        for col in 0..m {
            let mut sum = y.get(i, col);
            for k in (i + 1)..n {
                sum -= l.get(k, i) * x.get(k, col);
            }
            let val = sum / diag;
            if !val.is_finite() {
                return Err(WeightsError::NonFinite {
                    context: "cholesky_solve_multi backward solve overflow".to_owned(),
                });
            }
            x.set(i, col, val);
        }
    }
    Ok(x)
}

/// Exact spectral (operator 2-) norm `||A||_2 = sigma_max(A)` via deterministic thin SVD.
pub fn spectral_norm_2(a: &Matrix) -> Result<f64, WeightsError> {
    if a.rows == 0 || a.cols == 0 {
        return Ok(0.0);
    }
    let svd = thin_svd(a)?;
    Ok(svd.s.first().copied().unwrap_or(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jacobi_symmetric_eigen_handles_tiny_scales_accurately() {
        // Matrix 1e-18 * [[2, 1], [1, 2]] has eigenvalues 3e-18 and 1e-18.
        let s = 1e-18_f64;
        let a = Matrix::from_vec(2, 2, vec![2.0 * s, s, s, 2.0 * s]).unwrap();
        let eig = jacobi_symmetric_eigen(&a).expect("tiny-scale eigen");
        assert!((eig.values[0] - 3.0 * s).abs() < 1e-30);
        assert!((eig.values[1] - s).abs() < 1e-30);
        // Eigenvectors must be rotated (+1/sqrt(2), +1/sqrt(2)), not identity.
        let inv_sqrt2 = std::f64::consts::FRAC_1_SQRT_2;
        assert!((eig.vectors.get(0, 0).abs() - inv_sqrt2).abs() < 1e-12);
        assert!((eig.vectors.get(1, 0).abs() - inv_sqrt2).abs() < 1e-12);
    }

    #[test]
    fn canonicalize_sign_handles_tiny_vectors() {
        let mut v = vec![-1e-20, -2e-20];
        canonicalize_sign(&mut v);
        assert!(v[1] > 0.0);
        assert!(v[0] > 0.0);
    }

    #[test]
    fn cholesky_factor_and_multi_rhs_solve_exact() {
        let a = Matrix::from_vec(
            3,
            3,
            vec![4.0, 12.0, -16.0, 12.0, 37.0, -43.0, -16.0, -43.0, 98.0],
        )
        .unwrap();
        let l = cholesky_lower(&a).unwrap();
        let recon = l.matmul(&l.transpose()).unwrap();
        assert!(recon.sub(&a).unwrap().frobenius_norm() < 1e-12);

        let rhs = Matrix::from_vec(3, 2, vec![1.0, -2.0, 3.0, 5.0, -4.0, 7.0]).unwrap();
        let x = cholesky_solve_multi(&l, &rhs).unwrap();
        let residual = a.matmul(&x).unwrap().sub(&rhs).unwrap().frobenius_norm();
        assert!(residual < 1e-11, "unexpected residual {residual}");

        // Negative control: indefinite matrix must fail Cholesky cleanly.
        let indef = Matrix::from_vec(2, 2, vec![1.0, 2.0, 2.0, 1.0]).unwrap();
        assert!(cholesky_lower(&indef).is_err());
    }

    #[test]
    fn spectral_norm_matches_known_rank1_and_diagonal() {
        let diag = Matrix::from_vec(2, 3, vec![3.0, 0.0, 0.0, 0.0, -5.0, 0.0]).unwrap();
        assert!((spectral_norm_2(&diag).unwrap() - 5.0).abs() < 1e-12);
        let empty = Matrix::zeros(0, 4);
        assert_eq!(spectral_norm_2(&empty).unwrap(), 0.0);
    }

    #[test]
    fn thin_svd_handles_extreme_scales_and_large_scale_rank_deficiency() {
        for scale in [1e-200_f64, 1e-18_f64, 1e200_f64] {
            let a = Matrix::from_vec(2, 2, vec![2.0 * scale, scale, scale, 2.0 * scale]).unwrap();
            let svd = thin_svd(&a).expect("scaled thin_svd must succeed");
            assert!(
                (svd.s[0] - 3.0 * scale).abs() <= 1e-12 * scale,
                "scale={scale}: s0={}",
                svd.s[0]
            );
            assert!(
                (svd.s[1] - scale).abs() <= 1e-12 * scale,
                "scale={scale}: s1={}",
                svd.s[1]
            );
            let mut diag_s = Matrix::zeros(2, 2);
            diag_s.set(0, 0, svd.s[0] / scale);
            diag_s.set(1, 1, svd.s[1] / scale);
            let recon_scaled = svd.u.matmul(&diag_s).unwrap().matmul(&svd.vt).unwrap();
            let a_scaled = Matrix::from_vec(2, 2, vec![2.0, 1.0, 1.0, 2.0]).unwrap();
            let err = recon_scaled.sub(&a_scaled).unwrap().frobenius_norm();
            assert!(err < 1e-12, "scale={scale}: reconstruction err={err}");
            let utu = svd.u.transpose().matmul(&svd.u).unwrap();
            assert!(utu.sub(&Matrix::identity(2)).unwrap().frobenius_norm() < 1e-12);
        }

        // Large-scale rank-1 matrix: noise singular value must still complete U orthogonally.
        let big = 1e18_f64;
        let rank1 = Matrix::from_vec(2, 2, vec![big, big, big, big]).unwrap();
        let svd = thin_svd(&rank1).expect("rank1 big svd");
        let utu = svd.u.transpose().matmul(&svd.u).unwrap();
        assert!(utu.sub(&Matrix::identity(2)).unwrap().frobenius_norm() < 1e-12);
        let mut diag_s = Matrix::zeros(2, 2);
        diag_s.set(0, 0, svd.s[0] / big);
        diag_s.set(1, 1, svd.s[1] / big);
        let recon = svd.u.matmul(&diag_s).unwrap().matmul(&svd.vt).unwrap();
        let ones = Matrix::from_vec(2, 2, vec![1.0, 1.0, 1.0, 1.0]).unwrap();
        assert!(recon.sub(&ones).unwrap().frobenius_norm() < 1e-12);

        // Matrix whose true singular value overflows f64 must return NonFinite, not Ok(inf).
        let huge = Matrix::from_vec(2, 2, vec![1e308, 1e308, 1e308, 1e308]).unwrap();
        assert!(matches!(
            thin_svd(&huge),
            Err(WeightsError::NonFinite { .. })
        ));
    }

    #[test]
    fn jacobi_symmetric_eigen_handles_large_scales_without_overflow() {
        let half_max = 0.6 * f64::MAX;
        let a = Matrix::from_vec(2, 2, vec![half_max, 0.0, 0.0, 0.25 * f64::MAX]).unwrap();
        let eig = jacobi_symmetric_eigen(&a).expect("near-f64::MAX diagonal must not overflow");
        assert!((eig.values[0] - half_max).abs() <= 1e-12 * half_max);
        assert!((eig.values[1] - 0.25 * f64::MAX).abs() <= 1e-12 * half_max);

        // True eigenvalue 2e308 overflows f64 -> must return Err(NonFinite).
        let huge = Matrix::from_vec(2, 2, vec![1e308, 1e308, 1e308, 1e308]).unwrap();
        assert!(matches!(
            jacobi_symmetric_eigen(&huge),
            Err(WeightsError::NonFinite { .. })
        ));
    }

    #[test]
    fn ridge_solve_svd_handles_large_singular_values_without_squaring_overflow() {
        let z = Matrix::from_vec(2, 2, vec![1e200, 0.0, 0.0, 1e200]).unwrap();
        let w = ridge_solve_svd(&z, &[1e200, -2e200], 1.0).expect("ridge solve");
        assert!((w[0] - 1.0).abs() < 1e-12, "w0={}", w[0]);
        assert!((w[1] + 2.0).abs() < 1e-12, "w1={}", w[1]);
    }

    #[test]
    fn frobenius_norm_avoids_overflow_and_underflow_across_extreme_scales() {
        assert_eq!(Matrix::zeros(0, 0).frobenius_norm(), 0.0);
        assert_eq!(Matrix::zeros(2, 2).frobenius_norm(), 0.0);
        let exact = Matrix::from_vec(1, 2, vec![3.0, -4.0]).unwrap();
        assert!((exact.frobenius_norm() - 5.0).abs() <= 1e-12);

        for scale in [1e200_f64, 1e-200_f64, 1e-320_f64] {
            let m = Matrix::from_vec(2, 2, vec![scale, -scale, scale, scale]).unwrap();
            let norm = m.frobenius_norm();
            let expected = 2.0 * scale;
            assert!(
                norm.is_finite() && ((norm - expected).abs() <= 1e-12 * expected),
                "scale={scale}: got norm={norm}, expected={expected}"
            );
        }

        let nan_mat = Matrix {
            rows: 1,
            cols: 2,
            data: vec![f64::INFINITY, f64::NAN],
        };
        assert!(nan_mat.frobenius_norm().is_nan());
        let inf_mat = Matrix {
            rows: 1,
            cols: 2,
            data: vec![1.0, f64::NEG_INFINITY],
        };
        assert!(inf_mat.frobenius_norm().is_infinite());
    }
}

//! Exact dense row-major matrix operations and partial-pivoting Gaussian elimination fallback.

use std::fmt;

/// Deterministic linear-algebra errors.
#[derive(Debug, Clone, PartialEq)]
pub enum AlgebraError {
    DimensionMismatch { expected: usize, observed: usize },
    SingularMatrix { pivot_row: usize, abs_pivot: f64 },
    InvalidGroupOrder(usize),
    InvalidRepresentation(String),
}

impl fmt::Display for AlgebraError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DimensionMismatch { expected, observed } => {
                write!(f, "dimension mismatch: expected {expected}, got {observed}")
            }
            Self::SingularMatrix {
                pivot_row,
                abs_pivot,
            } => write!(
                f,
                "singular matrix at row {pivot_row} (|pivot| = {abs_pivot:e})"
            ),
            Self::InvalidGroupOrder(n) => write!(f, "invalid finite-group order {n}"),
            Self::InvalidRepresentation(msg) => write!(f, "invalid group representation: {msg}"),
        }
    }
}

impl std::error::Error for AlgebraError {}

/// Row-major dense matrix over `f64`.
#[derive(Debug, Clone, PartialEq)]
pub struct DenseMatrix {
    rows: usize,
    cols: usize,
    data: Vec<f64>,
}

impl DenseMatrix {
    /// Create a zero-filled `rows x cols` matrix.
    #[must_use]
    pub fn zeros(rows: usize, cols: usize) -> Self {
        Self {
            rows,
            cols,
            data: vec![0.0; rows * cols],
        }
    }

    /// Create an `n x n` identity matrix.
    #[must_use]
    pub fn identity(n: usize) -> Self {
        let mut m = Self::zeros(n, n);
        for i in 0..n {
            m.set(i, i, 1.0);
        }
        m
    }

    /// Construct from row-major storage.
    pub fn from_row_major(rows: usize, cols: usize, data: Vec<f64>) -> Result<Self, AlgebraError> {
        let expected = rows.checked_mul(cols).ok_or_else(|| {
            AlgebraError::InvalidRepresentation("matrix dimensions overflow".into())
        })?;
        if data.len() != expected {
            return Err(AlgebraError::DimensionMismatch {
                expected,
                observed: data.len(),
            });
        }
        Ok(Self { rows, cols, data })
    }

    #[must_use]
    pub const fn rows(&self) -> usize {
        self.rows
    }

    #[must_use]
    pub const fn cols(&self) -> usize {
        self.cols
    }

    #[must_use]
    pub fn get(&self, r: usize, c: usize) -> f64 {
        self.data[r * self.cols + c]
    }

    pub fn set(&mut self, r: usize, c: usize, val: f64) {
        self.data[r * self.cols + c] = val;
    }

    /// Matrix-matrix product `self * rhs`.
    pub fn matmul(&self, rhs: &Self) -> Result<Self, AlgebraError> {
        if self.cols != rhs.rows {
            return Err(AlgebraError::DimensionMismatch {
                expected: self.cols,
                observed: rhs.rows,
            });
        }
        let mut out = Self::zeros(self.rows, rhs.cols);
        for i in 0..self.rows {
            for k in 0..self.cols {
                let aik = self.get(i, k);
                if aik == 0.0 {
                    continue;
                }
                for j in 0..rhs.cols {
                    let cur = out.get(i, j);
                    out.set(i, j, cur + aik * rhs.get(k, j));
                }
            }
        }
        Ok(out)
    }

    /// Matrix-vector product `self * x`.
    pub fn matvec(&self, x: &[f64]) -> Result<Vec<f64>, AlgebraError> {
        if self.cols != x.len() {
            return Err(AlgebraError::DimensionMismatch {
                expected: self.cols,
                observed: x.len(),
            });
        }
        let mut out = vec![0.0; self.rows];
        for (i, slot) in out.iter_mut().enumerate() {
            let mut sum = 0.0;
            for (j, &xj) in x.iter().enumerate() {
                sum += self.get(i, j) * xj;
            }
            *slot = sum;
        }
        Ok(out)
    }

    /// Transpose `self^T`.
    #[must_use]
    pub fn transpose(&self) -> Self {
        let mut out = Self::zeros(self.cols, self.rows);
        for i in 0..self.rows {
            for j in 0..self.cols {
                out.set(j, i, self.get(i, j));
            }
        }
        out
    }

    /// Frobenius norm `sqrt(sum_{i,j} a_{ij}^2)`.
    #[must_use]
    pub fn frobenius_norm(&self) -> f64 {
        self.data.iter().map(|&v| v * v).sum::<f64>().sqrt()
    }

    /// Entrywise difference `self - rhs`.
    pub fn sub(&self, rhs: &Self) -> Result<Self, AlgebraError> {
        if self.rows != rhs.rows || self.cols != rhs.cols {
            return Err(AlgebraError::DimensionMismatch {
                expected: self.rows * self.cols,
                observed: rhs.rows * rhs.cols,
            });
        }
        let data = self
            .data
            .iter()
            .zip(rhs.data.iter())
            .map(|(&a, &b)| a - b)
            .collect();
        Ok(Self {
            rows: self.rows,
            cols: self.cols,
            data,
        })
    }

    /// Entrywise sum `self + rhs`.
    pub fn add(&self, rhs: &Self) -> Result<Self, AlgebraError> {
        if self.rows != rhs.rows || self.cols != rhs.cols {
            return Err(AlgebraError::DimensionMismatch {
                expected: self.rows * self.cols,
                observed: rhs.rows * rhs.cols,
            });
        }
        let data = self
            .data
            .iter()
            .zip(rhs.data.iter())
            .map(|(&a, &b)| a + b)
            .collect();
        Ok(Self {
            rows: self.rows,
            cols: self.cols,
            data,
        })
    }

    /// Scale all entries by `scalar`.
    #[must_use]
    pub fn scale(&self, scalar: f64) -> Self {
        Self {
            rows: self.rows,
            cols: self.cols,
            data: self.data.iter().map(|&v| v * scalar).collect(),
        }
    }
}

/// Solve square linear system `A x = b` via deterministic Gaussian elimination with partial pivoting.
pub fn solve_dense(a: &DenseMatrix, b: &[f64]) -> Result<Vec<f64>, AlgebraError> {
    let n = a.rows();
    if n != a.cols() {
        return Err(AlgebraError::DimensionMismatch {
            expected: n,
            observed: a.cols(),
        });
    }
    if b.len() != n {
        return Err(AlgebraError::DimensionMismatch {
            expected: n,
            observed: b.len(),
        });
    }
    if n == 0 {
        return Ok(Vec::new());
    }

    let mut aug = vec![vec![0.0; n + 1]; n];
    for (i, row) in aug.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().take(n).enumerate() {
            let v = a.get(i, j);
            if !v.is_finite() {
                return Err(AlgebraError::SingularMatrix {
                    pivot_row: i,
                    abs_pivot: v.abs(),
                });
            }
            *cell = v;
        }
        if !b[i].is_finite() {
            return Err(AlgebraError::SingularMatrix {
                pivot_row: i,
                abs_pivot: b[i].abs(),
            });
        }
        row[n] = b[i];
    }

    for col in 0..n {
        let mut best_row = col;
        let mut best_val = aug[col][col].abs();
        for (r, row) in aug.iter().enumerate().skip(col + 1) {
            let cand = row[col].abs();
            if cand > best_val {
                best_val = cand;
                best_row = r;
            }
        }
        if !best_val.is_finite() || best_val < 1e-14 {
            return Err(AlgebraError::SingularMatrix {
                pivot_row: col,
                abs_pivot: best_val,
            });
        }
        if best_row != col {
            aug.swap(col, best_row);
        }
        let pivot = aug[col][col];
        for r in (col + 1)..n {
            let factor = aug[r][col] / pivot;
            if factor == 0.0 {
                continue;
            }
            aug[r][col] = 0.0;
            for c in (col + 1)..=n {
                aug[r][c] -= factor * aug[col][c];
            }
        }
    }

    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut rhs = aug[i][n];
        for j in (i + 1)..n {
            rhs -= aug[i][j] * x[j];
        }
        let xi = rhs / aug[i][i];
        if !xi.is_finite() {
            return Err(AlgebraError::SingularMatrix {
                pivot_row: i,
                abs_pivot: aug[i][i].abs(),
            });
        }
        x[i] = xi;
    }
    Ok(x)
}

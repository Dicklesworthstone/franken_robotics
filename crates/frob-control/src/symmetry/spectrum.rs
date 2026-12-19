//! Bounded spectrum of a small real operator, including conjugate pairs.
//! Unitary similarity reduces the matrix to Hessenberg form. A shifted
//! complex QR sweep then costs O(n²). We only need eigenvalues, never
//! eigenvectors or a defective matrix's Jordan basis.

use frob_algebra::DenseMatrix;
use frob_core::qty::Ratio as Scalar;
use std::ops::{Add, Mul, Sub};

use super::Error;

/// An eigenvalue of the normalized operator. Poles are interpreted with
/// respect to the unit circle only for discrete-time state transitions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Eigenvalue {
    pub real: Scalar,
    pub imaginary: Scalar,
}

impl Eigenvalue {
    #[must_use]
    pub fn modulus(self) -> Scalar {
        Scalar::new(self.real.value().hypot(self.imaginary.value()))
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Complex(f64, f64);

impl Add for Complex {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self(self.0 + b.0, self.1 + b.1)
    }
}
impl Sub for Complex {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self(self.0 - b.0, self.1 - b.1)
    }
}
impl Mul for Complex {
    type Output = Self;
    fn mul(self, b: Self) -> Self {
        Self(self.0 * b.0 - self.1 * b.1, self.0 * b.1 + self.1 * b.0)
    }
}

impl Complex {
    fn abs(self) -> f64 {
        self.0.hypot(self.1)
    }
    fn conjugate(self) -> Self {
        Self(self.0, -self.1)
    }
    fn scale(self, factor: f64) -> Self {
        Self(self.0 * factor, self.1 * factor)
    }
    fn over(self, divisor: f64) -> Self {
        Self(self.0 / divisor, self.1 / divisor)
    }
    fn sqrt(self) -> Self {
        let large = (0.5 * (self.abs() + self.0.abs())).sqrt();
        if large == 0. {
            Self::default()
        } else if self.0 >= 0. {
            Self(large, self.1 / (2. * large))
        } else {
            Self(self.1.abs() / (2. * large), large.copysign(self.1))
        }
    }
}

// G = [conj(c) conj(s); -s c] annihilates the second component of
// [x,y]. Apply G to the left and its conjugate transpose to the right.
fn rotate(h: &mut [Vec<Complex>], k: usize, x: Complex, y: Complex, lo: usize, hi: usize) {
    let norm = x.abs().hypot(y.abs());
    if norm == 0. {
        return;
    }
    let c = Complex(x.0 / norm, x.1 / norm);
    let s = Complex(y.0 / norm, y.1 / norm);
    for j in lo..=hi {
        let (a, b) = (h[k][j], h[k + 1][j]);
        h[k][j] = c.conjugate() * a + s.conjugate() * b;
        h[k + 1][j] = c * b - s * a;
    }
    for row in &mut h[lo..=hi] {
        let (a, b) = (row[k], row[k + 1]);
        row[k] = c * a + s * b;
        row[k + 1] = c.conjugate() * b - s.conjugate() * a;
    }
}

// Both roots of the trailing 2×2, ordered nearest the last diagonal
// first for a Wilkinson shift.
fn roots(h: &[Vec<Complex>], hi: usize) -> [Complex; 2] {
    let (a, b, c, d) = (h[hi - 1][hi - 1], h[hi - 1][hi], h[hi][hi - 1], h[hi][hi]);
    if b.abs() == 0. || c.abs() == 0. {
        return [d, a];
    }
    // Form |bc|^(1/2) without forming bc. For the larger root w of
    // w² - (a-d)w - bc = 0, the correction bc/w gives both poles
    // d-bc/w and a+bc/w without subtracting nearly equal large terms.
    let radius = b.abs().sqrt() * c.abs().sqrt();
    let phase = b.over(b.abs()) * c.over(c.abs());
    let gap = (a - d).scale(0.5);
    let scale = gap.abs().max(radius);
    let u = gap.over(scale);
    let root = (u * u + phase.scale((radius / scale).powi(2))).sqrt();
    let (plus, minus) = (u + root, u - root);
    let w = if plus.abs() >= minus.abs() {
        plus
    } else {
        minus
    };
    let correction = phase
        * w.conjugate()
            .scale((radius / scale) * radius / w.abs().powi(2));
    let (r, s) = (d - correction, a + correction);
    if (r - d).abs() <= (s - d).abs() {
        [r, s]
    } else {
        [s, r]
    }
}

// Ahues–Tisseur deflation. A small subdiagonal alone is insufficient:
// an arbitrarily large upper coupling can offset it in the determinant.
fn can_split(h: &[Vec<Complex>], k: usize) -> bool {
    let (a, b, c, d) = (
        h[k - 1][k - 1],
        h[k - 1][k].abs(),
        h[k][k - 1].abs(),
        h[k][k],
    );
    if c == 0. {
        return true;
    }
    if c > f64::EPSILON * (a.abs() + d.abs()) {
        return false;
    }
    if b == 0. {
        return true;
    }
    let (ab, ba) = (b.max(c), b.min(c));
    let gap = (a - d).abs();
    let (aa, bb) = (d.abs().max(gap), d.abs().min(gap));
    let scale = aa + ab;
    let bound = f64::EPSILON * (bb * (aa / scale));
    bound > 0. && ba * (ab / scale) <= bound
}

// Balance row and column norms by a diagonal similarity D⁻¹ A D before
// Hessenberg reduction. A tiny subdiagonal may close a long directed
// cycle even when its immediate opposite entry is exactly zero. Using
// powers of two makes each accepted rescaling exact in binary64.
fn balance(h: &mut [Vec<Complex>]) -> Result<(), Error> {
    let n = h.len();
    for _ in 0..64 {
        let mut changed = false;
        for i in 0..n {
            let mut row = 0.;
            let mut column = 0.;
            for (j, other) in h.iter().enumerate() {
                if j != i {
                    row += h[i][j].abs();
                    column += other[i].abs();
                }
            }
            if row == 0. || column == 0. {
                continue;
            }
            let shift = ((row.log2() - column.log2()) * 0.5).round() as i32;
            if shift == 0 {
                continue;
            }
            let factor = 2_f64.powi(shift);
            if row / factor + column * factor >= 0.95 * (row + column) {
                continue;
            }
            for j in 0..n {
                if i == j {
                    continue;
                }
                let (a, b) = (h[i][j].0, h[j][i].0);
                let (r, c) = (a / factor, b * factor);
                if r * factor != a || c / factor != b || !r.is_finite() || !c.is_finite() {
                    return Err(Error::Invalid("spectral balancing loses precision"));
                }
                h[i][j].0 = r;
                h[j][i].0 = c;
            }
            changed = true;
        }
        if !changed {
            return Ok(());
        }
    }
    Err(Error::Invalid("spectral balancing did not converge"))
}

// The exact nonzero pattern admits a simultaneous permutation to block
// triangular form. One-way feedthrough must not set a diagonal block's
// balancing scales. In particular, it can hide a tiny edge closing a
// three-cycle with order-one loop gain. No threshold is used here.
fn components(matrix: &DenseMatrix) -> Vec<Vec<usize>> {
    let n = matrix.rows();
    let mut reach: Vec<u128> = (0..n)
        .map(|i| {
            (0..n).fold(1 << i, |bits, j| {
                if matrix.get(i, j) == 0. {
                    bits
                } else {
                    bits | (1 << j)
                }
            })
        })
        .collect();
    for k in 0..n {
        let through = reach[k];
        for row in &mut reach {
            if *row & (1 << k) != 0 {
                *row |= through;
            }
        }
    }
    let mut seen = 0_u128;
    let mut result = Vec::new();
    for (i, &from) in reach.iter().enumerate() {
        if seen & (1 << i) != 0 {
            continue;
        }
        let mut block = Vec::new();
        for (j, &to) in reach.iter().enumerate() {
            if from & (1 << j) != 0 && to & (1 << i) != 0 {
                seen |= 1 << j;
                block.push(j);
            }
        }
        result.push(block);
    }
    result
}

fn add_up(a: f64, b: f64) -> f64 {
    // Nonnegative terms. For a finite sum, subtracting the larger
    // summand is exact (Sterbenz). Keep exact row sums of one.
    let sum = a + b;
    if sum.is_finite() && sum - a.max(b) < a.min(b) {
        sum.next_up()
    } else {
        sum
    }
}

// A backward-stable QR iteration need not give a forward-stable verdict
// on a nonnormal matrix. Prove rho(A) <= 1 independently on the original,
// unscaled entries by bounding ||A^(2^k)||_inf from above. A failed bound
// is inconclusive, not proof of instability.
fn power_bound(matrix: &DenseMatrix, indices: &[usize]) -> bool {
    let n = indices.len();
    if indices.iter().all(|&i| {
        indices
            .iter()
            .fold(0., |r, &j| add_up(r, matrix.get(i, j).abs()))
            <= 1.
    }) {
        return true;
    }
    // An exact binary similarity can reduce the rounding bound by many
    // orders. It must be reversible on the original entries, independently
    // of any division by the largest coefficient in the QR calculation.
    let mut scaled: Vec<Vec<Complex>> = indices
        .iter()
        .map(|&i| {
            indices
                .iter()
                .map(|&j| Complex(matrix.get(i, j), 0.))
                .collect()
        })
        .collect();
    if balance(&mut scaled).is_err() {
        return false;
    }
    let mut x: Vec<Vec<f64>> = scaled
        .into_iter()
        .map(|row| row.into_iter().map(|z| z.0).collect())
        .collect();
    let mut radius = 0.;
    for k in 0..=16 {
        let mut norm = 0.0_f64;
        for row in &x {
            let bound = row.iter().fold(0., |total, v| add_up(total, v.abs()));
            if !bound.is_finite() {
                return false;
            }
            norm = norm.max(bound);
        }
        if add_up(norm, radius) <= 1. {
            return true;
        }
        if k == 16 {
            break;
        }
        // For X approximating a power within r in the infinity norm,
        // the next error is bounded by (2||X||+r)r plus the rounding
        // of X*X. Each length-n FMA dot has error <= gamma_n |X||X|;
        // use 2n eps for n<=128 and an absolute floor for underflow.
        let propagation = (add_up(add_up(norm, norm), radius) * radius).next_up();
        let gamma = 2. * (n as f64) * f64::EPSILON;
        let rounding = ((norm * norm).next_up() * gamma).next_up();
        radius = add_up(
            propagation,
            add_up(rounding, (2 * n * n) as f64 * f64::MIN_POSITIVE),
        );
        if !radius.is_finite() || radius >= 1. {
            return false;
        }
        let mut square = vec![vec![0.; n]; n];
        for (row, target) in x.iter().zip(&mut square) {
            for (&a, right) in row.iter().zip(&x) {
                for (entry, &b) in target.iter_mut().zip(right) {
                    *entry = a.mul_add(b, *entry);
                }
            }
        }
        x = square;
    }
    false
}

fn signed_permutation(matrix: &DenseMatrix) -> bool {
    let mut used = 0_u128;
    for i in 0..matrix.rows() {
        let mut found = false;
        for j in 0..matrix.cols() {
            let x = matrix.get(i, j);
            if x == 0. {
                continue;
            }
            if found || x.abs() != 1. || used & (1 << j) != 0 {
                return false;
            }
            used |= 1 << j;
            found = true;
        }
        if !found {
            return false;
        }
    }
    true
}

pub(super) fn eigenvalues(
    matrix: &DenseMatrix,
    projection_of: Option<&DenseMatrix>,
) -> Result<Vec<Eigenvalue>, Error> {
    let n = matrix.rows();
    if n == 0 || n != matrix.cols() || n > 128 {
        return Err(Error::Invalid("spectrum order must be in 1..=128"));
    }
    if (0..n).any(|i| (0..n).any(|j| !matrix.get(i, j).is_finite())) {
        return Err(Error::Invalid("nonfinite spectral operator"));
    }
    // A signed permutation is an exact isometry. Its true orthogonal
    // restrictions have unit-modulus poles even when the rounded Q^T A Q
    // cannot prove contraction. The caller still checks every such pole
    // against the original spectrum, including multiplicities.
    let isometry = projection_of.is_some_and(signed_permutation);
    let mut poles = Vec::with_capacity(n);
    for indices in components(matrix) {
        if let [i] = indices.as_slice() {
            poles.push(Eigenvalue {
                real: Scalar::new(matrix.get(*i, *i)),
                imaginary: Scalar::new(0.),
            });
            continue;
        }
        let roots = component_roots(matrix, &indices)?;
        if !isometry
            && roots.iter().all(|z| z.modulus().value() <= 1.)
            && !power_bound(matrix, &indices)
        {
            return Err(Error::Invalid("unresolved unit-circle classification"));
        }
        poles.extend(roots);
    }
    Ok(poles)
}

fn component_roots(source: &DenseMatrix, indices: &[usize]) -> Result<Vec<Eigenvalue>, Error> {
    let n = indices.len();
    let get = |i: usize, j: usize| source.get(indices[i], indices[j]);
    let scale = (0..n)
        .flat_map(|i| (0..n).map(move |j| get(i, j).abs()))
        .fold(0.0_f64, f64::max);
    if scale == 0. {
        return Ok(vec![
            Eigenvalue {
                real: Scalar::new(0.),
                imaginary: Scalar::new(0.)
            };
            n
        ]);
    }
    // Dividing all entries by a common scale must not erase a coupling.
    // A tiny lower-left term next to a huge upper-right term can still
    // move the poles by order one.
    if (0..n).any(|i| {
        (0..n).any(|j| {
            let v = get(i, j);
            v != 0. && !(v / scale).is_normal()
        })
    }) {
        return Err(Error::Invalid(
            "spectrum dynamic range loses a nonzero entry",
        ));
    }
    let mut h: Vec<Vec<_>> = (0..n)
        .map(|i| (0..n).map(|j| Complex(get(i, j) / scale, 0.)).collect())
        .collect();
    balance(&mut h)?;
    for j in 0..n {
        for i in (j + 2..n).rev() {
            let (x, y) = (h[i - 1][j], h[i][j]);
            if y.abs() == 0. {
                continue;
            }
            rotate(&mut h, i - 1, x, y, 0, n - 1);
            h[i][j] = Complex::default();
        }
    }
    let mut roots_out = Vec::with_capacity(n);
    let mut active = n;
    let mut sweeps = 0;
    let mut since_split = 0_usize;
    while active > 0 {
        let hi = active - 1;
        let mut lo = hi;
        while lo > 0 {
            if can_split(&h, lo) {
                h[lo][lo - 1] = Complex::default();
                break;
            }
            lo -= 1;
        }
        if lo == hi {
            roots_out.push(h[hi][hi]);
            active -= 1;
            since_split = 0;
        } else if lo + 1 == hi {
            roots_out.extend(roots(&h, hi));
            active -= 2;
            since_split = 0;
        } else {
            sweeps += 1;
            since_split += 1;
            if sweeps > 96 * n {
                return Err(Error::Invalid("QR spectrum did not converge"));
            }
            let shift = if since_split.is_multiple_of(24) {
                h[hi][hi] + Complex(0., h[hi][hi - 1].abs())
            } else {
                roots(&h, hi)[0]
            };
            for k in lo..hi {
                let (x, y) = if k == lo {
                    (h[k][k] - shift, h[k + 1][k])
                } else {
                    (h[k][k - 1], h[k + 1][k - 1])
                };
                rotate(&mut h, k, x, y, lo, hi);
                if k > lo {
                    h[k + 1][k - 1] = Complex::default();
                }
            }
        }
    }
    roots_out
        .into_iter()
        .map(|z| {
            let Complex(re, im) = z.scale(scale);
            if !re.is_finite() || !im.is_finite() {
                return Err(Error::Invalid("nonfinite eigenvalue"));
            }
            Ok(Eigenvalue {
                real: Scalar::new(re),
                imaginary: Scalar::new(im),
            })
        })
        .collect()
}

// A row-wise nearest neighbour would silently compare one full root
// twice. Enforce multiplicity with a perfect matching at the tolerance.
// Even a sub-tolerance displacement cannot erase an outside pole. The
// spectrum of an exact signed permutation is known to lie on the circle.
pub(super) fn match_spectra(
    source: &DenseMatrix,
    full: &[Eigenvalue],
    blocks: &[Eigenvalue],
    tolerance: f64,
) -> Option<f64> {
    fn augment(
        i: usize,
        distances: &[Vec<f64>],
        bound: f64,
        seen: &mut [bool],
        matched: &mut [Option<usize>],
    ) -> bool {
        for (j, &d) in distances[i].iter().enumerate() {
            if d > bound || seen[j] {
                continue;
            }
            seen[j] = true;
            if matched[j].is_none_or(|old| augment(old, distances, bound, seen, matched)) {
                matched[j] = Some(i);
                return true;
            }
        }
        false
    }
    if full.len() != blocks.len() {
        return None;
    }
    let isometry = signed_permutation(source);
    let distances: Vec<Vec<_>> = full
        .iter()
        .map(|x| {
            let outside = !isometry && x.modulus().value() > 1.;
            blocks
                .iter()
                .map(|y| {
                    if outside && y.modulus().value() <= 1. {
                        return f64::INFINITY;
                    }
                    (x.real.value() - y.real.value())
                        .hypot(x.imaginary.value() - y.imaginary.value())
                })
                .collect()
        })
        .collect();
    let mut matched = vec![None; full.len()];
    for i in 0..full.len() {
        if !augment(
            i,
            &distances,
            tolerance,
            &mut vec![false; full.len()],
            &mut matched,
        ) {
            return None;
        }
    }
    let mut max = 0.0_f64;
    for (j, i) in matched.into_iter().enumerate() {
        max = max.max(distances[i?][j]);
    }
    Some(max)
}

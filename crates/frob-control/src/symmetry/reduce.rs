//! Tied gains and block analysis of linear operators only. Even an
//! equivariant nonlinear controller can couple distinct isotypic components.
//!
//! ```compile_fail
//! use frob_control::symmetry::{use_group::UseGroup, reduce::blocks};
//! fn compile_fail_nonlinear(proof: &UseGroup) {
//!     blocks(proof, &|x:f64| x.tanh()).unwrap();
//! }
//! ```
//! ```compile_fail
//! use frob_control::symmetry::{use_group::DistributionSymmetry, reduce::{blocks, LinearOperator}};
//! fn compile_fail_distribution_symmetry(dist: &DistributionSymmetry, op: &LinearOperator) {
//!     blocks(dist, op).unwrap();
//! }
//! ```

use frob_algebra::DenseMatrix;
use frob_core::id::Blake3;
use frob_core::proof::{CanonicalEncoder, Ratio};
use frob_core::qty::Ratio as Scalar;

use super::representation::Representation;
pub use super::representation::{Coordinates, FullReason};
pub use super::spectrum::Eigenvalue;
use super::spectrum::{eigenvalues, match_spectra};
use super::use_group::{ControllerId, UseGroup, UseGroupId, generators};
use super::{Error, refused};

const SPECTRUM_BOUND: f64 = 1e-12;
const OVERFLOW: Error = Error::Invalid("exact gain arithmetic overflow");

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
fn as_signed(value: u128) -> Result<i128, Error> {
    i128::try_from(value).map_err(|_| OVERFLOW)
}
fn sum(x: Ratio, y: Ratio) -> Result<Ratio, Error> {
    if x.is_zero() {
        return Ok(y);
    }
    if y.is_zero() {
        return Ok(x);
    }
    let divisor = gcd(x.denom(), y.denom());
    let a = as_signed(y.denom() / divisor)?;
    let b = as_signed(x.denom() / divisor)?;
    let p = x.numer().checked_mul(a).ok_or(OVERFLOW)?;
    let q = y.numer().checked_mul(b).ok_or(OVERFLOW)?;
    let den = as_signed(x.denom())?.checked_mul(a).ok_or(OVERFLOW)?;
    Ratio::new(p.checked_add(q).ok_or(OVERFLOW)?, den).map_err(|_| OVERFLOW)
}
fn signed(x: Ratio, sign: i8) -> Result<Ratio, Error> {
    if sign > 0 {
        Ok(x)
    } else {
        x.neg_exact().map_err(|_| OVERFLOW)
    }
}
fn divide(x: Ratio, order: usize) -> Result<Ratio, Error> {
    let g = gcd(x.numer().unsigned_abs(), order as u128);
    let den = x.denom().checked_mul(order as u128 / g).ok_or(OVERFLOW)?;
    Ratio::new(x.numer() / as_signed(g)?, as_signed(den)?).map_err(|_| OVERFLOW)
}
pub(super) fn numeric(x: Ratio) -> f64 {
    x.numer() as f64 / x.denom() as f64
}

/// Row-major map from a declared state space to actuator channels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinearGain {
    input: Coordinates,
    rows: usize,
    cols: usize,
    entries: Vec<Ratio>,
}

impl LinearGain {
    pub fn new(
        input: Coordinates,
        rows: usize,
        cols: usize,
        entries: Vec<Ratio>,
    ) -> Result<Self, Error> {
        if rows == 0
            || cols == 0
            || rows.checked_mul(cols) != Some(entries.len())
            || entries.len() > 65536
        {
            return Err(Error::Invalid("invalid or oversized gain"));
        }
        Ok(Self {
            input,
            rows,
            cols,
            entries,
        })
    }

    #[must_use]
    pub fn entries(&self) -> &[Ratio] {
        &self.entries
    }

    /// K ↦ Σ ρᵤ(g) K ρₓ(g)⁻¹ / |H|. Scatter the two source indices
    /// together, including their signs. No floating-point averaging.
    pub fn project(&self, proof: &UseGroup) -> Result<Self, Error> {
        let group = proof.selected().elements();
        // Avoid summing copies of a fixed gain. In particular an identity
        // reduction must preserve every representable Ratio, even if an
        // intermediate |H|·K would overflow the signed numerator.
        let mut invariant = true;
        for &g in group {
            let x = self.input.image(proof, g)?;
            let u = Coordinates::Actuator.image(proof, g)?;
            if x.perm.len() != self.cols || u.perm.len() != self.rows {
                return Err(Error::Invalid("gain dimensions do not match its channels"));
            }
            for i in 0..self.rows {
                for j in 0..self.cols {
                    let dst = u.perm[i] * self.cols + x.perm[j];
                    invariant &= signed(self.entries[i * self.cols + j], u.signs[i] * x.signs[j])?
                        == self.entries[dst];
                }
            }
        }
        if invariant {
            return Ok(self.clone());
        }
        let mut entries = vec![Ratio::zero(); self.entries.len()];
        for &g in group {
            let x = self.input.image(proof, g)?;
            let u = Coordinates::Actuator.image(proof, g)?;
            for i in 0..self.rows {
                for j in 0..self.cols {
                    let dst = u.perm[i] * self.cols + x.perm[j];
                    let v = signed(self.entries[i * self.cols + j], u.signs[i] * x.signs[j])?;
                    entries[dst] = sum(entries[dst], v)?;
                }
            }
        }
        for x in &mut entries {
            *x = divide(*x, group.len())?;
        }
        Self::new(self.input, self.rows, self.cols, entries)
    }

    /// A projection alone does not establish equivalence. Compare the
    /// synthesized result to the caller's independent full-model gain.
    pub fn verified(
        &self,
        proof: &UseGroup,
        full: &Self,
    ) -> Result<(Self, ReductionReport), Error> {
        let tied = self.project(proof)?;
        if &tied != full {
            return Err(refused(
                "/gain".into(),
                "projected and unrestricted gains differ".into(),
                "exact agreement on the same invariant synthesis problem".into(),
            ));
        }
        let mut record = CanonicalEncoder::new();
        record.tag(b"frob.control.reynolds/1");
        record.i8(self.input as i8);
        record.usize(self.rows);
        record.usize(self.cols);
        for &entry in &tied.entries {
            entry.encode_canonical(&mut record);
        }
        let kind = if proof.selected().elements().len() == 1 {
            ReductionKind::Full(FullReason::Identity)
        } else {
            ReductionKind::TiedGain
        };
        let report = ReductionReport {
            controller: proof.controller_id(record.finish_digest()),
            group: proof.id(),
            elements: proof.selected().elements().to_vec(),
            context: proof.context_id(),
            kind,
            blocks: vec![],
            check: ReducedVsFull::Exact,
        };
        Ok((tied, report))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReductionKind {
    Full(FullReason),
    TiedGain,
    Isotypic,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ReducedVsFull {
    Exact,
    Numerical { maximum: Scalar, tolerance: Scalar },
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlockInfo {
    pub label: String,
    pub basis: DenseMatrix,
    pub operator: DenseMatrix,
    pub spectrum: Vec<Eigenvalue>,
}

impl BlockInfo {
    #[must_use]
    pub fn outside_unit_circle(&self) -> bool {
        self.spectrum.iter().any(|z| z.modulus().value() > 1.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReductionReport {
    pub controller: ControllerId,
    pub group: UseGroupId,
    /// Original discovery labels, in the order used for this representation.
    pub elements: Vec<usize>,
    pub context: Blake3,
    pub kind: ReductionKind,
    pub blocks: Vec<BlockInfo>,
    pub check: ReducedVsFull,
}

/// Same representation on rows and columns. Exact input retains the
/// rational matrix for the admission check; spectral results are numeric.
#[derive(Debug, Clone, PartialEq)]
pub struct LinearOperator {
    space: Coordinates,
    matrix: DenseMatrix,
    exact: Option<Vec<Ratio>>,
    tolerance: Scalar,
}

impl LinearOperator {
    pub fn exact(space: Coordinates, dim: usize, entries: Vec<Ratio>) -> Result<Self, Error> {
        if !(1..=128).contains(&dim) || entries.len() != dim * dim {
            return Err(Error::Invalid("invalid rational operator dimensions"));
        }
        let matrix =
            DenseMatrix::from_row_major(dim, dim, entries.iter().copied().map(numeric).collect())?;
        Ok(Self {
            space,
            matrix,
            exact: Some(entries),
            tolerance: Scalar::new(0.),
        })
    }

    pub fn measured(
        space: Coordinates,
        matrix: DenseMatrix,
        tolerance: Scalar,
    ) -> Result<Self, Error> {
        if !(1..=128).contains(&matrix.rows())
            || matrix.rows() != matrix.cols()
            || !tolerance.value().is_finite()
            || tolerance.value() < 0.
            || (0..matrix.rows()).any(|i| (0..matrix.cols()).any(|j| !matrix.get(i, j).is_finite()))
        {
            return Err(Error::Invalid("invalid measured operator or tolerance"));
        }
        Ok(Self {
            space,
            matrix,
            exact: None,
            tolerance,
        })
    }

    fn precheck(&self, proof: &UseGroup) -> Result<(), Error> {
        let mut order = generators(proof.selected())?;
        for &g in proof.selected().elements() {
            if !order.contains(&g) {
                order.push(g);
            }
        }
        let n = self.matrix.rows();
        for g in order {
            let op = self.space.image(proof, g)?;
            if op.perm.len() != n {
                return Err(Error::Invalid("operator does not match its space"));
            }
            let mut maximum = 0.;
            let mut where_at = (0, 0);
            let mut exact_maximum = Ratio::zero();
            for i in 0..n {
                let r = op.perm[i];
                for j in 0..n {
                    let c = op.perm[j];
                    // (ρA − Aρ)[r,j] = s_i A[i,j] − s_j A[r,c].
                    let magnitude = if let Some(entries) = &self.exact {
                        let x = entries[i * n + j];
                        let y = entries[r * n + c];
                        let delta = if x == y && op.signs[i] == op.signs[j] {
                            Ratio::zero()
                        } else {
                            sum(signed(x, op.signs[i])?, signed(y, -op.signs[j])?)?
                        };
                        let abs = if delta.is_neg() {
                            signed(delta, -1)?
                        } else {
                            delta
                        };
                        if abs > exact_maximum {
                            exact_maximum = abs;
                            where_at = (r, j);
                        }
                        numeric(abs)
                    } else {
                        (f64::from(op.signs[i]) * self.matrix.get(i, j)
                            - f64::from(op.signs[j]) * self.matrix.get(r, c))
                        .abs()
                    };
                    if magnitude > maximum {
                        maximum = magnitude;
                        if self.exact.is_none() {
                            where_at = (r, j);
                        }
                    }
                }
            }
            if !maximum.is_finite() || maximum > self.tolerance.value() || !exact_maximum.is_zero()
            {
                let (row, col) = where_at;
                return Err(refused(
                    format!("/group/{g}/commutator/{row}/{col}"),
                    format!("element {g}, largest absolute commutator entry {maximum}"),
                    format!("at most {}", self.tolerance.value()),
                ));
            }
        }
        Ok(())
    }

    fn controller(&self, proof: &UseGroup) -> ControllerId {
        let mut record = CanonicalEncoder::new();
        record.tag(b"frob.control.isotypic-spectrum/1");
        record.i8(self.space as i8);
        record.u64(self.tolerance.value().to_bits());
        record.u64(SPECTRUM_BOUND.to_bits());
        record.usize(self.matrix.rows());
        record.bool(self.exact.is_some());
        if let Some(entries) = &self.exact {
            for x in entries {
                x.encode_canonical(&mut record);
            }
        } else {
            for i in 0..self.matrix.rows() {
                for j in 0..self.matrix.cols() {
                    record.u64(self.matrix.get(i, j).to_bits());
                }
            }
        }
        proof.controller_id(record.finish_digest())
    }
}

/// Decompose a commuting linear operator. Every character block is
/// retained, including those transverse to the fixed subspace. The full
/// spectrum is computed independently from A, without the projectors.
pub fn blocks(proof: &UseGroup, op: &LinearOperator) -> Result<ReductionReport, Error> {
    op.precheck(proof)?;
    let restricted = Representation::restrict(proof, op.space)?;
    let full = &op.matrix;
    let reference = eigenvalues(full, None)?;
    let mut blocks = Vec::new();
    let (kind, check) = match restricted.action.projectors()? {
        None => {
            blocks.push(BlockInfo {
                label: "full".into(),
                basis: DenseMatrix::identity(full.rows()),
                operator: full.clone(),
                spectrum: reference,
            });
            (
                ReductionKind::Full(FullReason::Identity),
                ReducedVsFull::Exact,
            )
        }
        Some(projectors) => {
            let mut roots = Vec::with_capacity(full.rows());
            for p in projectors {
                let q = p.basis;
                let image = full.matmul(&q)?;
                let block = q.transpose().matmul(&image)?;
                let reconstruction = q.matmul(&block)?;
                let defect = image.sub(&reconstruction)?.frobenius_norm();
                let scale = full.frobenius_norm().max(1.);
                if !defect.is_finite() || !scale.is_finite() || defect > 1e-11 * scale {
                    return Err(refused(
                        format!("/blocks/{}", p.irrep_name),
                        format!("operator reconstruction residual {defect}"),
                        "an invariant block subspace".into(),
                    ));
                }
                let spectrum = eigenvalues(&block, Some(full))?;
                roots.extend(&spectrum);
                blocks.push(BlockInfo {
                    label: p.irrep_name,
                    basis: q,
                    operator: block,
                    spectrum,
                });
            }
            let maximum = match_spectra(full, &reference, &roots, SPECTRUM_BOUND).ok_or_else(|| {
                refused(
                    "/blocks/spectrum".into(),
                    "block and unrestricted eigenvalue multisets differ".into(),
                    format!("pairing within {SPECTRUM_BOUND} preserving multiplicity and outside poles"),
                )
            })?;
            (
                ReductionKind::Isotypic,
                ReducedVsFull::Numerical {
                    maximum: Scalar::new(maximum),
                    tolerance: Scalar::new(SPECTRUM_BOUND),
                },
            )
        }
    };
    Ok(ReductionReport {
        elements: restricted.labels,
        group: proof.id(),
        context: proof.context_id(),
        controller: op.controller(proof),
        kind,
        blocks,
        check,
    })
}

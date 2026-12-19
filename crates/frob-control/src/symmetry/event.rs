//! Local transport of derivatives across two corresponding events.
//! The transformed model carries the contact cards with their roles.
//! No conclusion about an entire trajectory follows from a local test.
//!
//! ```compile_fail,E0432
//! use frob_control::symmetry::event::reduce_trajectory;
//! ```

use super::Error;
use frob_algebra::{DenseMatrix, SignedPermOp};
use frob_contact::event::derivative::Crossing;
use frob_core::id::Blake3;
use frob_core::qty::Ratio;

mod bounce;
mod landing;
pub use bounce::{Ball, two_feet};
pub use landing::{Landing, LandingMode};

/// Negative control for mismatched source and destination contact laws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Laws {
    Exchange,
    LeaveInPlace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Original,
    Image,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Entry {
    pub row: usize,
    pub column: usize,
    /// Signed discrepancy in chart units (1 m, 1 rad, 1 s).
    pub value: Ratio,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// Relative mass-weighted Frobenius norm of ρ Ξ − Ξ' ρ.
    pub residual: Ratio,
    pub tolerance: Ratio,
    pub largest: Entry,
    /// Relative error on one nonzero direction, transformed in both orders.
    pub predicted: Ratio,
    /// Error between realized routes **and** between each prediction
    /// and its realization. Equal but wrong Jacobians must fail.
    pub realized: Ratio,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    Pass(Metrics),
    Fail(Metrics),
    /// Grazing. There is deliberately no matrix or residual to consume.
    Flagged {
        side: Side,
        transversality_norm: Ratio,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pair {
    pub generator: &'static str,
    pub source: &'static str,
    pub image: &'static str,
    pub source_law: Blake3,
    pub image_law: Blake3,
    pub original_norm: Ratio,
    pub image_norm: Ratio,
    pub verdict: Verdict,
}

/// Flag the less transverse event using only the recorded guard data.
#[must_use]
pub fn grazing(original: &Crossing, image: &Crossing) -> Option<Verdict> {
    [(Side::Original, original), (Side::Image, image)]
        .into_iter()
        .filter(|(_, g)| g.grazing())
        .min_by(|(_, a), (_, b)| a.transversality_norm().total_cmp(&b.transversality_norm()))
        .map(|(side, g)| Verdict::Flagged {
            side,
            transversality_norm: Ratio::new(g.transversality_norm()),
        })
}

/// A simultaneous landing uses one coupled map for all four roles.
/// The derivative error is the fine-to-coarse Richardson correction,
/// absent for analytic maps. The chart supplies sqrt(diag(M)).
struct Map {
    jacobian: DenseMatrix,
    correction: Option<DenseMatrix>,
}

struct Pairing<'a> {
    action: &'a SignedPermOp,
    scale: &'a [f64],
    source: &'a Map,
    image: &'a Map,
}

fn norm(v: &[f64], scale: &[f64]) -> Result<f64, Error> {
    if v.len() != scale.len() {
        return Err(Error::Invalid("wrong direction dimension"));
    }
    let value = v.iter().zip(scale).fold(0f64, |a, (x, m)| a.hypot(x * m));
    if !value.is_finite() {
        return Err(Error::Invalid("non-finite direction"));
    }
    Ok(value)
}

fn matrix_norm(m: &DenseMatrix, s: &[f64]) -> Result<f64, Error> {
    if m.rows() != s.len() || m.cols() != s.len() {
        return Err(Error::Invalid("event chart dimension mismatch"));
    }
    let mut n = 0f64;
    for (i, &a) in s.iter().enumerate() {
        for (j, &b) in s.iter().enumerate() {
            n = n.hypot(m.get(i, j) * (a / b));
        }
    }
    if !n.is_finite() {
        return Err(Error::Invalid("non-finite event derivative"));
    }
    Ok(n)
}

fn discrepancy(a: &[f64], b: &[f64], s: &[f64]) -> Result<f64, Error> {
    if a.len() != b.len() {
        return Err(Error::Invalid("incompatible perturbation routes"));
    }
    let d: Vec<_> = a.iter().zip(b).map(|(x, y)| x - y).collect();
    norm(&d, s)
}

impl Pairing<'_> {
    /// Apply the actual source and image steps independently to δ and
    /// ρ δ. Neither path may synthesize a measurement with its Jacobian.
    fn measure(
        &self,
        delta: &[f64],
        source_step: impl FnOnce(&[f64]) -> Result<Vec<f64>, Error>,
        image_step: impl FnOnce(&[f64]) -> Result<Vec<f64>, Error>,
    ) -> Result<Verdict, Error> {
        let s = self.scale;
        let rho = self.action.try_to_matrix()?;
        if s.len() != rho.rows()
            || s.iter().any(|&x| !x.is_finite() || x <= 0.)
            || self
                .action
                .perm
                .iter()
                .enumerate()
                .any(|(i, &j)| s[i] != s[j])
        {
            return Err(Error::Invalid("action does not preserve the mass metric"));
        }
        let a = &self.source.jacobian;
        let b = &self.image.jacobian;
        let denominator = matrix_norm(a, s)?;
        if denominator == 0. || norm(delta, s)? == 0. {
            return Err(Error::Invalid("zero derivative or direction"));
        }
        let diff = rho.matmul(a)?.sub(&b.matmul(&rho)?)?;
        let residual = matrix_norm(&diff, s)? / denominator;
        let tolerance = match (&self.source.correction, &self.image.correction) {
            (None, None) => 1e-8,
            (Some(x), Some(y)) => (matrix_norm(x, s)? + matrix_norm(y, s)?) / denominator,
            _ => return Err(Error::Invalid("incompatible event derivative methods")),
        };
        let mut largest = Entry {
            row: 0,
            column: 0,
            value: Ratio::new(0.),
        };
        for row in 0..diff.rows() {
            for column in 0..diff.cols() {
                let x = diff.get(row, column);
                if x.abs() > largest.value.value().abs() {
                    largest = Entry {
                        row,
                        column,
                        value: Ratio::new(x),
                    };
                }
            }
        }

        let mapped = rho.matvec(delta)?;
        let first = b.matvec(&mapped)?;
        let second = rho.matvec(&a.matvec(delta)?)?;
        let actual_first = image_step(&mapped)?;
        let actual_second = rho.matvec(&source_step(delta)?)?;
        // Normalize by the same operator bound used by the Richardson
        // estimate. A plastic sole can annihilate a speed perturbation.
        let reference = denominator * norm(delta, s)?;
        if !reference.is_finite() || reference == 0. {
            return Err(Error::Invalid("invalid event direction scale"));
        }
        let predicted = discrepancy(&first, &second, s)? / reference;
        let realized = discrepancy(&actual_first, &actual_second, s)?
            .max(discrepancy(&first, &actual_first, s)?)
            .max(discrepancy(&second, &actual_second, s)?)
            / reference;
        if [residual, tolerance, predicted, realized]
            .iter()
            .any(|x| !x.is_finite())
        {
            return Err(Error::Invalid("non-finite event residual"));
        }
        let metrics = Metrics {
            residual: Ratio::new(residual),
            tolerance: Ratio::new(tolerance),
            largest,
            predicted: Ratio::new(predicted),
            realized: Ratio::new(realized),
        };
        Ok(if residual.max(predicted).max(realized) <= tolerance {
            Verdict::Pass(metrics)
        } else {
            Verdict::Fail(metrics)
        })
    }
}

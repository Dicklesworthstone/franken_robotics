//! Estimate a C2 action from paired clip embeddings. Keep yaw probes on the
//! unrestricted orthogonal solver, since a rotation need not square to I.

use std::collections::BTreeSet;

use super::{Matrix, ProcrustesIntertwiner, WeightsError, fit_procrustes_intertwiner};
use crate::linalg::jacobi_symmetric_eigen;

/// One pair of row embeddings per clip, in clip ID order.
#[derive(Clone, Copy, Debug)]
pub struct MirrorPairs<'a> {
    pub z: &'a Matrix,
    pub z_flip: &'a Matrix,
    pub clip_ids: &'a [&'a str],
}

/// The admissible action carries the held-out score. The other fits are diagnostics.
#[derive(Clone, Debug, PartialEq)]
pub struct MirrorFit {
    pub intertwiner: ProcrustesIntertwiner,
    pub fit_defect: f64,
    pub shuffled_defect: f64,
    pub unconstrained: ProcrustesIntertwiner,
    pub tied_modes: usize,
}

fn insufficient(observed: String, required: &str) -> WeightsError {
    WeightsError::SymmetrizationUnsupported {
        reason: "underdetermined",
        pointer: "/symmetry/intertwiner_defect".into(),
        observed,
        required: required.into(),
    }
}

/// Apply the UWSP-02 minimum before attempting a decomposition.
pub fn check_mirror_count(fit_pairs: usize, latent_dim: usize) -> Result<(), WeightsError> {
    if latent_dim == 0 || fit_pairs / 4 < latent_dim {
        return Err(insufficient(
            format!("fit_pairs={fit_pairs},latent_dim={latent_dim}"),
            "fit_pairs >= 4 * latent_dim, latent_dim > 0",
        ));
    }
    Ok(())
}

fn validate(m: &Matrix, rows: usize, cols: usize) -> Result<(), WeightsError> {
    if m.rows != rows || m.cols != cols || rows.checked_mul(cols) != Some(m.data.len()) || cols == 0
    {
        return Err(WeightsError::ShapeMismatch {
            context: "mirror embedding or action".into(),
            expected: vec![rows, cols],
            observed: vec![m.rows, m.cols, m.data.len()],
        });
    }
    if m.data.iter().any(|v| !v.is_finite()) {
        return Err(WeightsError::NonFinite {
            context: "mirror embedding or action".into(),
        });
    }
    Ok(())
}

// An arbitrary caller can construct ProcrustesIntertwiner. Verify the actual
// matrix, including orthogonality (a shear reflection can also square to I).
pub(super) fn check_action(r: &Matrix, dim: usize) -> Result<f64, WeightsError> {
    validate(r, dim, dim)?;
    let identity = Matrix::identity(dim);
    let defect = |product: Matrix| -> Result<f64, WeightsError> {
        let error = product.sub(&identity)?.frobenius_norm() / (dim as f64).sqrt();
        if !error.is_finite() || error > 1e-12 {
            return Err(WeightsError::SymmetryIntertwinerDefect {
                observed: error,
                required: 1e-12,
            });
        }
        Ok(error)
    };
    defect(r.transpose().matmul(r)?)?;
    defect(r.matmul(r)?)
}

// Accumulate differences from a fixed origin to preserve small variations
// around a large common offset. Never estimate a mean from held-out clips.
fn center(fit: &Matrix, held: &Matrix) -> Result<(Matrix, Matrix), WeightsError> {
    let mut shifts = vec![0.0; fit.cols];
    for row in fit.data.chunks_exact(fit.cols) {
        for (j, shift) in shifts.iter_mut().enumerate() {
            *shift += (row[j] - fit.get(0, j)) / fit.rows as f64;
        }
    }
    let subtract = |m: &Matrix| {
        let mut centered = m.clone();
        for row in centered.data.chunks_exact_mut(fit.cols) {
            for (j, x) in row.iter_mut().enumerate() {
                *x = (*x - fit.get(0, j)) - shifts[j];
            }
        }
        validate(&centered, m.rows, fit.cols)?;
        Ok::<_, WeightsError>(centered)
    };
    Ok((subtract(fit)?, subtract(held)?))
}

// A common change of units per split leaves both the optimum and the
// normalized residual invariant. Avoid squaring extreme embedding scales.
fn normalize(z: &mut Matrix, flip: &mut Matrix) -> Result<(), WeightsError> {
    let scale = z
        .data
        .iter()
        .chain(&flip.data)
        .map(|v| v.abs())
        .fold(0.0, f64::max);
    if scale > 0.0 {
        for x in z.data.iter_mut().chain(&mut flip.data) {
            *x /= scale;
        }
    }
    if z.frobenius_norm() == 0.0 || flip.frobenius_norm() == 0.0 {
        return Err(insufficient(
            "zero centered energy".into(),
            "nonzero centered energy in both views of each split",
        ));
    }
    Ok(())
}

fn involution(z: &Matrix, flip: &Matrix) -> Result<(Matrix, usize), WeightsError> {
    let cross = flip.transpose().matmul(z)?;
    let eigen = jacobi_symmetric_eigen(&cross.add(&cross.transpose())?.scale(0.5))?;
    let tolerance = 1e-12 * eigen.values.iter().map(|v| v.abs()).fold(0.0, f64::max);
    let mut signed = eigen.vectors.clone();
    let mut ties = 0;
    for (col, &value) in eigen.values.iter().enumerate() {
        if value.abs() <= tolerance {
            ties += 1;
        } else if value < 0.0 {
            for row in 0..signed.rows {
                signed.set(row, col, -signed.get(row, col));
            }
        }
    }
    Ok((signed.matmul(&eigen.vectors.transpose())?, ties))
}

fn score(z: &Matrix, flip: &Matrix, action: &Matrix) -> Result<f64, WeightsError> {
    let residual = z.matmul(&action.transpose())?.sub(flip)?;
    let defect = residual.frobenius_norm() / flip.frobenius_norm();
    if !defect.is_finite() {
        return Err(WeightsError::NonFinite {
            context: "normalized mirror defect".into(),
        });
    }
    Ok(defect)
}

// Sattolo's algorithm gives a single cycle: no clip retains its own partner.
fn shuffle(flip: &mut Matrix, seed: &mut u64) {
    for i in (1..flip.rows).rev() {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let j = ((u128::from(*seed) * i as u128) >> 64) as usize;
        for col in 0..flip.cols {
            flip.data.swap(i * flip.cols + col, j * flip.cols + col);
        }
    }
}

/// Fit a symmetric orthogonal mirror on training clips, then evaluate it and
/// a separately refitted shuffled control on previously unseen clips.
pub fn fit_mirror_intertwiner(
    fit: MirrorPairs<'_>,
    held: MirrorPairs<'_>,
    mut seed: u64,
) -> Result<MirrorFit, WeightsError> {
    let dim = fit.z.cols;
    check_mirror_count(fit.z.rows, dim)?;
    if held.z.rows < 2 {
        return Err(insufficient(
            format!("held_out_pairs={}", held.z.rows),
            "at least two held-out clips for a shuffled control",
        ));
    }
    let mut seen = BTreeSet::new();
    for split in [fit, held] {
        validate(split.z, split.clip_ids.len(), dim)?;
        validate(split.z_flip, split.clip_ids.len(), dim)?;
        for id in split.clip_ids {
            if id.trim().is_empty() || !seen.insert(id.trim()) {
                return Err(insufficient(
                    "missing or repeated clip ID".into(),
                    "one distinct clip per pair across both splits",
                ));
            }
        }
    }
    let (mut z, mut test) = center(fit.z, held.z)?;
    let (mut flip, mut test_flip) = center(fit.z_flip, held.z_flip)?;
    normalize(&mut z, &mut flip)?;
    normalize(&mut test, &mut test_flip)?;
    let (r_flip, tied_modes) = involution(&z, &flip)?;
    let intertwiner = ProcrustesIntertwiner {
        involution_defect: check_action(&r_flip, dim)?,
        equivariance_defect: score(&test, &test_flip, &r_flip)?,
        r_flip,
    };
    let fit_defect = score(&z, &flip, &intertwiner.r_flip)?;
    let unconstrained = fit_procrustes_intertwiner(&z, &flip)?;
    shuffle(&mut flip, &mut seed);
    shuffle(&mut test_flip, &mut seed);
    let (control, _) = involution(&z, &flip)?;
    Ok(MirrorFit {
        intertwiner,
        fit_defect,
        shuffled_defect: score(&test, &test_flip, &control)?,
        unconstrained,
        tied_modes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{SymmetryMode, apply_symmetry_projection};

    const TRAIN: [&str; 8] = ["a", "b", "c", "d", "e", "f", "g", "h"];
    const TEST: [&str; 3] = ["u", "v", "w"];

    fn clips(points: &[[f64; 2]], flip: impl Fn(f64, f64) -> [f64; 2]) -> Matrix {
        Matrix::from_vec(
            points.len(),
            2,
            points.iter().flat_map(|&[x, y]| flip(x, y)).collect(),
        )
        .unwrap()
    }

    const BASIS: [[f64; 2]; 8] = [
        [1., 0.],
        [-1., 0.],
        [0., 1.],
        [0., -1.],
        [2., 0.],
        [-2., 0.],
        [0., 2.],
        [0., -2.],
    ];
    const HELD: [[f64; 2]; 3] = [[3., 2.], [2., -3.], [4., 5.]];

    #[test]
    fn held_out_clips_use_training_means_and_an_independent_shuffle() {
        let original = |x, y| [1e9 + x, 2e9 + y];
        let mirrored = |x, y| [3e9 + y, 4e9 + x];
        let train = MirrorPairs {
            z: &clips(&BASIS, original),
            z_flip: &clips(&BASIS, mirrored),
            clip_ids: &TRAIN,
        };
        let held = MirrorPairs {
            z: &clips(&HELD, original),
            z_flip: &clips(&HELD, mirrored),
            clip_ids: &TEST,
        };
        let result = fit_mirror_intertwiner(train, held, 81).unwrap();
        assert_eq!(result, fit_mirror_intertwiner(train, held, 81).unwrap());
        assert!(result.fit_defect < 1e-12);
        assert!(result.intertwiner.equivariance_defect < 1e-12);
        assert!(result.shuffled_defect > 0.1);
        assert_eq!(result.tied_modes, 0);
        let mut shifted = held.z_flip.clone();
        for v in &mut shifted.data {
            *v += 10.;
        }
        let bad = fit_mirror_intertwiner(
            train,
            MirrorPairs {
                z_flip: &shifted,
                ..held
            },
            81,
        )
        .unwrap();
        assert_eq!(bad.fit_defect, result.fit_defect);
        assert!(bad.intertwiner.equivariance_defect > 0.5);
        assert!(check_mirror_count(7, 2).is_err());
        assert!(
            fit_mirror_intertwiner(
                train,
                MirrorPairs {
                    clip_ids: &["a", "v", "w"],
                    ..held
                },
                81
            )
            .is_err()
        );
        assert!(
            fit_mirror_intertwiner(
                MirrorPairs {
                    z: &Matrix::zeros(8, 2),
                    ..train
                },
                held,
                81
            )
            .is_err()
        );
    }

    #[test]
    fn quarter_turn_is_a_perfect_rotation_but_cannot_project_a_mirror() {
        let train = MirrorPairs {
            z: &clips(&BASIS, |x, y| [x, y]),
            z_flip: &clips(&BASIS, |x, y| [-y, x]),
            clip_ids: &TRAIN,
        };
        let held = MirrorPairs {
            z: &clips(&HELD, |x, y| [x, y]),
            z_flip: &clips(&HELD, |x, y| [-y, x]),
            clip_ids: &TEST,
        };
        let fit = fit_mirror_intertwiner(train, held, 12).unwrap();
        assert!(fit.unconstrained.equivariance_defect < 1e-12);
        assert!(fit.unconstrained.involution_defect > 1.99);
        assert_eq!(fit.tied_modes, 2);
        assert_eq!(fit.intertwiner.r_flip, Matrix::identity(2));
        assert!(fit.intertwiner.equivariance_defect > 1.4);
        for mut intertwiner in [fit.intertwiner, fit.unconstrained] {
            intertwiner.involution_defect = 0.0;
            let mode = SymmetryMode::EmpiricalProcrustes {
                intertwiner,
                rho_out_flip: Matrix::identity(2),
                max_defect: 0.05,
            };
            let err = apply_symmetry_projection(&Matrix::identity(2), &mode).unwrap_err();
            assert_eq!(err.refusal_code(), "FROB-REF-509");
        }
    }
}

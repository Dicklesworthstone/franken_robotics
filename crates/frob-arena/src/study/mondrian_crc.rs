#![forbid(unsafe_code)]

//! Lever M11: Stratum-conditioned Mondrian Conformal Risk Control (`§12.1`, `RCB-17`).
//!
//! Guarantees finite-sample conditional coverage `P(Y in Gamma_alpha | g) >= 1 - alpha`
//! and bounded expected risk `E[cost(Gamma_lambda)] <= tau` per stratum `g`, with:
//! - Automatic parent-phylum merge whenever a stratum suffers bucket starvation (`|C_g| < 30`),
//! - Fail-closed split-boundary guard refusing any overlapping episode IDs between
//!   calibration and test sets (`DataLeakage`).
//!
//! Determinism class D0; zero `unsafe`; zero `serde`; zero stdout/stderr (L-7).

use std::collections::{BTreeMap, BTreeSet};

/// Minimum calibration bucket size before automatic parent-phylum merge triggers (`RCB-17` AC1).
pub const MIN_STRATUM_CALIBRATION_SIZE: usize = 30;

/// One calibration episode carrying a unique ID, stratum key, parent phylum key,
/// nonconformity score, and bounded loss in `[0, 1]`.
#[derive(Debug, Clone, PartialEq)]
pub struct CalibrationPoint {
    pub episode_id: String,
    pub stratum: String,
    pub parent_phylum: String,
    pub nonconformity: f64,
    pub loss: f64,
}

/// Errors returned by Mondrian CRC calibration or test-set evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MondrianCrcError {
    InvalidAlpha,
    InvalidRiskTolerance,
    EmptyCalibration,
    NonFiniteScore {
        episode_id: String,
    },
    OutOfRangeLoss {
        episode_id: String,
    },
    DuplicateCalibrationId {
        episode_id: String,
    },
    ConflictingParentPhylum {
        stratum: String,
        first_parent: String,
        conflicting_parent: String,
    },
    SplitBoundaryLeakage {
        overlapping_ids: Vec<String>,
    },
    UnknownStratum {
        stratum: String,
    },
}

/// Calibrated stratum threshold record, disclosing whether parent-phylum merge occurred.
#[derive(Debug, Clone, PartialEq)]
pub struct StratumCalibration {
    pub stratum: String,
    pub effective_pool: String,
    pub sample_size: usize,
    pub merged_to_parent: bool,
    /// Finite-sample `(n + 1)`-adjusted Mondrian conformal quantile `q_hat`.
    pub quantile_threshold: f64,
    /// Conservative upper risk bound `(sum_losses + 1) / (n + 1)` at `quantile_threshold`.
    pub risk_upper_bound: f64,
}

/// Fitted Mondrian Conformal Risk Control calibrator retaining exact calibration IDs
/// for fail-closed split-boundary verification.
#[derive(Debug, Clone, PartialEq)]
pub struct MondrianCrcCalibrator {
    alpha: f64,
    risk_tau: f64,
    calibration_ids: BTreeSet<String>,
    strata: BTreeMap<String, StratumCalibration>,
    phylum_fallback: BTreeMap<String, StratumCalibration>,
}

fn finite_sample_quantile(scores: &[f64], alpha: f64) -> f64 {
    let mut sorted = scores.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    let rank = (((n + 1) as f64) * (1.0 - alpha)).ceil() as usize;
    if rank > n {
        return f64::INFINITY;
    }
    sorted[rank.saturating_sub(1)]
}

fn compute_pool_calibration(
    stratum: &str,
    effective_pool: &str,
    merged_to_parent: bool,
    points: &[&CalibrationPoint],
    alpha: f64,
    risk_tau: f64,
) -> StratumCalibration {
    let mut sorted_scores: Vec<f64> = points.iter().map(|p| p.nonconformity).collect();
    sorted_scores.sort_by(f64::total_cmp);
    let n = points.len();
    let denom = (n + 1) as f64;

    let risk_at = |lambda: f64| -> f64 {
        let tail_loss_sum: f64 = points
            .iter()
            .filter(|p| p.nonconformity > lambda)
            .map(|p| p.loss)
            .sum();
        (tail_loss_sum + 1.0) / denom
    };

    // Start at the exact finite-sample (1 - alpha) split-conformal quantile, then tighten
    // upward if needed so the Angelopoulos et al. CRC upper risk bound stays <= risk_tau.
    let q_alpha = finite_sample_quantile(&sorted_scores, alpha);
    let (q_hat, risk_upper_bound) = if !q_alpha.is_finite() {
        (f64::INFINITY, 1.0 / denom)
    } else {
        let r_alpha = risk_at(q_alpha);
        if r_alpha <= risk_tau {
            (q_alpha, r_alpha)
        } else {
            let mut chosen: Option<(f64, f64)> = None;
            for &cand in &sorted_scores {
                if cand <= q_alpha {
                    continue;
                }
                let r = risk_at(cand);
                if r <= risk_tau {
                    chosen = Some((cand, r));
                    break;
                }
            }
            chosen.unwrap_or((f64::INFINITY, 1.0 / denom))
        }
    };

    StratumCalibration {
        stratum: stratum.to_owned(),
        effective_pool: effective_pool.to_owned(),
        sample_size: n,
        merged_to_parent,
        quantile_threshold: q_hat,
        risk_upper_bound,
    }
}

impl MondrianCrcCalibrator {
    /// Fit a Mondrian CRC calibrator at miscoverage level `alpha` and risk budget `risk_tau`.
    pub fn fit(
        points: &[CalibrationPoint],
        alpha: f64,
        risk_tau: f64,
    ) -> Result<Self, MondrianCrcError> {
        if !alpha.is_finite() || alpha <= 0.0 || alpha >= 1.0 {
            return Err(MondrianCrcError::InvalidAlpha);
        }
        if !risk_tau.is_finite() || risk_tau <= 0.0 || risk_tau > 1.0 {
            return Err(MondrianCrcError::InvalidRiskTolerance);
        }
        if points.is_empty() {
            return Err(MondrianCrcError::EmptyCalibration);
        }

        let mut calibration_ids = BTreeSet::new();
        let mut by_stratum: BTreeMap<&str, Vec<&CalibrationPoint>> = BTreeMap::new();
        let mut by_phylum: BTreeMap<&str, Vec<&CalibrationPoint>> = BTreeMap::new();
        let mut parent_of: BTreeMap<&str, &str> = BTreeMap::new();

        for p in points {
            if !calibration_ids.insert(p.episode_id.clone()) {
                return Err(MondrianCrcError::DuplicateCalibrationId {
                    episode_id: p.episode_id.clone(),
                });
            }
            if !p.nonconformity.is_finite() {
                return Err(MondrianCrcError::NonFiniteScore {
                    episode_id: p.episode_id.clone(),
                });
            }
            if !p.loss.is_finite() || p.loss < 0.0 || p.loss > 1.0 {
                return Err(MondrianCrcError::OutOfRangeLoss {
                    episode_id: p.episode_id.clone(),
                });
            }
            if let Some(&existing_parent) = parent_of.get(p.stratum.as_str()) {
                if existing_parent != p.parent_phylum.as_str() {
                    return Err(MondrianCrcError::ConflictingParentPhylum {
                        stratum: p.stratum.clone(),
                        first_parent: existing_parent.to_owned(),
                        conflicting_parent: p.parent_phylum.clone(),
                    });
                }
            } else {
                parent_of.insert(p.stratum.as_str(), p.parent_phylum.as_str());
            }
            by_stratum.entry(p.stratum.as_str()).or_default().push(p);
            by_phylum
                .entry(p.parent_phylum.as_str())
                .or_default()
                .push(p);
        }

        let mut phylum_fallback = BTreeMap::new();
        for (&phylum, pts) in &by_phylum {
            phylum_fallback.insert(
                phylum.to_owned(),
                compute_pool_calibration(phylum, phylum, false, pts, alpha, risk_tau),
            );
        }

        let mut strata = BTreeMap::new();
        for (&stratum, pts) in &by_stratum {
            if pts.len() < MIN_STRATUM_CALIBRATION_SIZE {
                let parent = parent_of.get(stratum).copied().unwrap_or(stratum);
                let parent_pts = by_phylum.get(parent).map_or(pts.as_slice(), Vec::as_slice);
                strata.insert(
                    stratum.to_owned(),
                    compute_pool_calibration(stratum, parent, true, parent_pts, alpha, risk_tau),
                );
            } else {
                strata.insert(
                    stratum.to_owned(),
                    compute_pool_calibration(stratum, stratum, false, pts, alpha, risk_tau),
                );
            }
        }

        Ok(Self {
            alpha,
            risk_tau,
            calibration_ids,
            strata,
            phylum_fallback,
        })
    }

    #[must_use]
    pub const fn alpha(&self) -> f64 {
        self.alpha
    }

    #[must_use]
    pub const fn risk_tau(&self) -> f64 {
        self.risk_tau
    }

    /// Look up the calibrated threshold for `stratum` (or fallback to `parent_phylum`).
    pub fn threshold_for(
        &self,
        stratum: &str,
        parent_phylum: Option<&str>,
    ) -> Result<&StratumCalibration, MondrianCrcError> {
        if let Some(cal) = self.strata.get(stratum) {
            return Ok(cal);
        }
        if let Some(p) = parent_phylum
            && let Some(cal) = self.phylum_fallback.get(p)
        {
            return Ok(cal);
        }
        Err(MondrianCrcError::UnknownStratum {
            stratum: stratum.to_owned(),
        })
    }

    /// Enforce strict calibration/test split isolation (`RCB-17` AC3 negative control):
    /// refuses with [`MondrianCrcError::SplitBoundaryLeakage`] if ANY test episode ID
    /// also appeared in the calibration split.
    pub fn verify_disjoint_test_ids(&self, test_ids: &[&str]) -> Result<(), MondrianCrcError> {
        let mut overlap = Vec::new();
        for &id in test_ids {
            if self.calibration_ids.contains(id) {
                overlap.push(id.to_owned());
            }
        }
        if !overlap.is_empty() {
            overlap.sort();
            overlap.dedup();
            return Err(MondrianCrcError::SplitBoundaryLeakage {
                overlapping_ids: overlap,
            });
        }
        Ok(())
    }
}

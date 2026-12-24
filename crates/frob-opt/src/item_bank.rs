//! Defensive-mixture item-bank estimator & tier-correction composition guard (`N24c-31`).

use frob_core::auth::NoAuthorization;

/// Error returned when item-bank estimation violates statistical hygiene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemBankError {
    /// Defensive mixture `eps` must lie strictly in `(0, 1]` (`N24c-31:arena-i1`).
    MissingDefensiveMixture,
    /// Invalid or mismatched sample inputs.
    InvalidSamples,
    /// Offering item-bank episodes into a tier-correction estimator multiplies importance weights
    /// (`N24c-31:arena-i2`) and is refused fail-closed.
    TierCorrectionCompositionRefused {
        item_bank_max_weight_milli: u64,
        tier_correction_max_weight_milli: u64,
        composed_max_weight_milli: u64,
    },
}

/// Realized defensive-mixture importance sampling estimate.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemBankEstimate {
    pub defensive_eps: f64,
    pub mean_estimate: f64,
    pub realized_variance: f64,
    pub realized_half_width_95: f64,
    pub max_importance_weight: f64,
    pub no_auth: NoAuthorization,
}

/// Compute the defensive-mixture importance weight `p / ((1 - eps) * q + eps * p)` using the
/// frozen target probability `p`, scaled so extreme positive binary64 scales do not suffer
/// spurious underflow or overflow.
///
/// Returns `None` when the mixed proposal `(1 - eps) * q + eps * p` has zero support or when
/// the resulting importance weight is non-finite.
fn defensive_importance_weight(p: f64, q: f64, defensive_eps: f64) -> Option<f64> {
    if defensive_eps == 1.0 {
        return (p > 0.0).then_some(1.0);
    }
    if p == 0.0 {
        return (q > 0.0).then_some(0.0);
    }
    let w = if p >= q {
        let ratio = q / p;
        let denom = (1.0 - defensive_eps) * ratio + defensive_eps;
        1.0 / denom
    } else {
        let ratio = p / q;
        let denom = (1.0 - defensive_eps) + defensive_eps * ratio;
        ratio / denom
    };
    w.is_finite().then_some(w)
}

/// Compute an unbiased defensive-mixture importance estimator where the sampling proposal
/// mixes `(1 - eps) * q + eps * p` with the frozen target probability `p`, refusing `eps <= 0`
/// and reporting realized empirical variance (`N24c-31:arena-i1`, `GATE-ARENA-12`).
pub fn estimate_defensive_mixture(
    values: &[f64],
    target_probs: &[f64],
    proposal_probs: &[f64],
    defensive_eps: f64,
) -> Result<ItemBankEstimate, ItemBankError> {
    if !defensive_eps.is_finite() || defensive_eps <= 0.0 || defensive_eps > 1.0 {
        return Err(ItemBankError::MissingDefensiveMixture);
    }
    let n = values.len();
    if n < 2 || target_probs.len() != n || proposal_probs.len() != n {
        return Err(ItemBankError::InvalidSamples);
    }
    let mut weighted = Vec::with_capacity(n);
    let mut max_w = 0.0_f64;

    for ((&v, &p), &q) in values
        .iter()
        .zip(target_probs.iter())
        .zip(proposal_probs.iter())
    {
        if !v.is_finite() || !p.is_finite() || !q.is_finite() || p < 0.0 || q < 0.0 {
            return Err(ItemBankError::InvalidSamples);
        }
        let Some(w) = defensive_importance_weight(p, q, defensive_eps) else {
            return Err(ItemBankError::InvalidSamples);
        };
        let wv = w * v;
        if !wv.is_finite() {
            return Err(ItemBankError::InvalidSamples);
        }
        max_w = max_w.max(w);
        weighted.push(wv);
    }

    let mean = weighted.iter().sum::<f64>() / (n as f64);
    let realized_variance = weighted
        .iter()
        .map(|&x| {
            let d = x - mean;
            d * d
        })
        .sum::<f64>()
        / ((n - 1) as f64);
    let se = (realized_variance / (n as f64)).sqrt();
    let realized_half_width_95 = 1.96 * se;
    if !mean.is_finite() || !realized_variance.is_finite() || !realized_half_width_95.is_finite() {
        return Err(ItemBankError::InvalidSamples);
    }

    Ok(ItemBankEstimate {
        defensive_eps,
        mean_estimate: mean,
        realized_variance,
        realized_half_width_95,
        max_importance_weight: max_w,
        no_auth: NoAuthorization::VALUE,
    })
}

/// Fail-closed guard refusing composition of item-bank importance weights with tier-correction
/// promotion weights (`N24c-31:arena-i2`, e.g., `10 * 20 = 200`).
pub fn refuse_with_tier_correction(
    item_bank_max_weight: f64,
    tier_correction_max_weight: f64,
    tier_correction_active: bool,
) -> Result<(), ItemBankError> {
    if !item_bank_max_weight.is_finite()
        || !tier_correction_max_weight.is_finite()
        || item_bank_max_weight <= 0.0
        || tier_correction_max_weight <= 0.0
    {
        return Err(ItemBankError::InvalidSamples);
    }
    if tier_correction_active {
        let composed = item_bank_max_weight * tier_correction_max_weight;
        return Err(ItemBankError::TierCorrectionCompositionRefused {
            item_bank_max_weight_milli: (item_bank_max_weight * 1000.0).round() as u64,
            tier_correction_max_weight_milli: (tier_correction_max_weight * 1000.0).round() as u64,
            composed_max_weight_milli: (composed * 1000.0).round() as u64,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{ItemBankError, estimate_defensive_mixture, refuse_with_tier_correction};
    use frob_core::auth::NoAuthorization;

    #[test]
    fn sixteen_draw_frozen_target_mixture_matches_exact_statistics() {
        // Frozen target p=(3/4, 1/4), proposal q*=(0, 1), eps=1/4, values=(1, 0).
        // Draw law is (3/16, 13/16); observe item A 3 times and item B 13 times.
        let mut values = Vec::with_capacity(16);
        let mut target_probs = Vec::with_capacity(16);
        let mut proposal_probs = Vec::with_capacity(16);
        for _ in 0..3 {
            values.push(1.0);
            target_probs.push(0.75);
            proposal_probs.push(0.0);
        }
        for _ in 0..13 {
            values.push(0.0);
            target_probs.push(0.25);
            proposal_probs.push(1.0);
        }

        let est = estimate_defensive_mixture(&values, &target_probs, &proposal_probs, 0.25)
            .expect("16-observation defensive mixture must succeed");
        let expected_variance = 13.0 / 5.0;
        let expected_half_width = 1.96 * (expected_variance / 16.0_f64).sqrt();

        assert_eq!(est.defensive_eps, 0.25);
        assert!((est.max_importance_weight - 4.0).abs() <= 1.0e-12);
        assert!((est.mean_estimate - 0.75).abs() <= 1.0e-12);
        assert!((est.realized_variance - expected_variance).abs() <= 1.0e-12);
        assert!((est.realized_half_width_95 - expected_half_width).abs() <= 1.0e-12);
        assert_eq!(est.no_auth, NoAuthorization::VALUE);
        assert!(!est.no_auth.execution_authorized.as_bool());
    }

    #[test]
    fn eps_one_gives_unit_weights_and_refuses_zero_target_support() {
        let values = [2.0, 6.0, 10.0];
        let target_probs = [0.7, 0.2, 0.1];
        let proposal_probs = [0.0, 0.9, 0.1];

        let est = estimate_defensive_mixture(&values, &target_probs, &proposal_probs, 1.0)
            .expect("eps=1 with strictly positive target probabilities must succeed");
        assert_eq!(est.max_importance_weight, 1.0);
        assert!((est.mean_estimate - 6.0).abs() <= 1.0e-12);
        assert!((est.realized_variance - 16.0).abs() <= 1.0e-12);
        assert_eq!(est.no_auth, NoAuthorization::VALUE);

        // Under eps=1, q_mix = p, so p=0 has zero mixed support even when q > 0.
        assert_eq!(
            estimate_defensive_mixture(&[1.0, 2.0], &[0.0, 1.0], &[0.5, 0.5], 1.0),
            Err(ItemBankError::InvalidSamples)
        );
    }

    #[test]
    fn disjoint_proposals_obey_inverse_eps_even_for_tiny_positive_target_probs() {
        for eps in [0.25, 0.1, 1.0e-6] {
            let expected_w = 1.0 / eps;
            for small_p in [1.0e-12, f64::MIN_POSITIVE, 1.0e-320, f64::from_bits(1)] {
                let est =
                    estimate_defensive_mixture(&[1.0, 0.0], &[small_p, 1.0], &[0.0, 1.0], eps)
                        .expect(
                            "disjoint proposal with positive p must not underflow mixed support",
                        );
                assert!(
                    (est.max_importance_weight - expected_w).abs() <= expected_w * 1.0e-12,
                    "eps={eps} small_p={small_p:e}: got {}, expected {expected_w}",
                    est.max_importance_weight
                );
                assert!(
                    est.max_importance_weight <= expected_w,
                    "weight must not exceed 1/eps"
                );
                assert!(
                    (est.mean_estimate - expected_w / 2.0).abs() <= expected_w * 1.0e-12,
                    "eps={eps} small_p={small_p:e}: mean {}",
                    est.mean_estimate
                );
            }
        }
    }

    #[test]
    fn duplicating_observations_preserves_weights_and_mean() {
        let base_v = [1.0, 0.0, 2.5, -0.5];
        let base_p = [0.6, 0.2, 0.15, 0.05];
        let base_q = [0.0, 0.7, 0.2, 0.1];

        let single = estimate_defensive_mixture(&base_v, &base_p, &base_q, 0.2)
            .expect("single sample must succeed");

        let dup_v: Vec<f64> = base_v.iter().copied().chain(base_v).collect();
        let dup_p: Vec<f64> = base_p.iter().copied().chain(base_p).collect();
        let dup_q: Vec<f64> = base_q.iter().copied().chain(base_q).collect();
        let doubled = estimate_defensive_mixture(&dup_v, &dup_p, &dup_q, 0.2)
            .expect("duplicated sample must succeed");

        assert_eq!(doubled.max_importance_weight, single.max_importance_weight);
        assert!((doubled.mean_estimate - single.mean_estimate).abs() <= 1.0e-12);
        assert!(doubled.realized_half_width_95 < single.realized_half_width_95);
    }

    #[test]
    fn refuses_invalid_inputs_zero_mixed_support_and_tier_correction_composition() {
        // Invalid defensive eps.
        for bad_eps in [0.0, -0.1, 1.01, f64::NAN, f64::INFINITY] {
            assert_eq!(
                estimate_defensive_mixture(&[1.0, 2.0], &[0.5, 0.5], &[0.5, 0.5], bad_eps),
                Err(ItemBankError::MissingDefensiveMixture)
            );
        }

        // Zero mixed support (both p=0 and q=0) must be refused.
        assert_eq!(
            estimate_defensive_mixture(&[1.0, 2.0], &[0.0, 1.0], &[0.0, 1.0], 0.25),
            Err(ItemBankError::InvalidSamples)
        );
        // Zero target prob with positive proposal prob and eps < 1 has positive mixed support and weight 0.
        let zero_target = estimate_defensive_mixture(&[10.0, 2.0], &[0.0, 1.0], &[0.5, 0.5], 0.25)
            .expect("p=0 with q>0 and eps<1 has valid zero importance weight");
        assert!((zero_target.max_importance_weight - (1.0 / 0.625)).abs() <= 1.0e-12);
        assert!((zero_target.mean_estimate - (2.0 / 0.625) / 2.0).abs() <= 1.0e-12);

        // Length mismatch, too few draws, negative/non-finite probabilities or values.
        assert_eq!(
            estimate_defensive_mixture(&[1.0], &[1.0], &[1.0], 0.25),
            Err(ItemBankError::InvalidSamples)
        );
        assert_eq!(
            estimate_defensive_mixture(&[1.0, 2.0], &[0.5], &[0.5, 0.5], 0.25),
            Err(ItemBankError::InvalidSamples)
        );
        assert_eq!(
            estimate_defensive_mixture(&[1.0, f64::NAN], &[0.5, 0.5], &[0.5, 0.5], 0.25),
            Err(ItemBankError::InvalidSamples)
        );
        assert_eq!(
            estimate_defensive_mixture(&[1.0, 2.0], &[-0.1, 0.5], &[0.5, 0.5], 0.25),
            Err(ItemBankError::InvalidSamples)
        );
        assert_eq!(
            estimate_defensive_mixture(&[1.0, 2.0], &[0.5, 0.5], &[0.5, -0.1], 0.25),
            Err(ItemBankError::InvalidSamples)
        );

        // Tier-correction composition refusal remains intact.
        assert_eq!(
            refuse_with_tier_correction(10.0, 20.0, true),
            Err(ItemBankError::TierCorrectionCompositionRefused {
                item_bank_max_weight_milli: 10_000,
                tier_correction_max_weight_milli: 20_000,
                composed_max_weight_milli: 200_000,
            })
        );
        assert!(refuse_with_tier_correction(10.0, 20.0, false).is_ok());
    }
}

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

/// Compute an unbiased defensive-mixture importance estimator where the sampling proposal
/// mixes `(1 - eps) * q + eps * p_uniform`, refusing `eps <= 0` and reporting realized
/// empirical variance (`N24c-31:arena-i1`, `GATE-ARENA-12`).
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
    let uniform = 1.0 / (n as f64);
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
        let q_mix = (1.0 - defensive_eps) * q + defensive_eps * uniform;
        if !q_mix.is_finite() || q_mix <= 0.0 {
            return Err(ItemBankError::InvalidSamples);
        }
        let w = p / q_mix;
        let wv = w * v;
        if !w.is_finite() || !wv.is_finite() {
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

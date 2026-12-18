//! `ADR-KILL-TOLERANCE-M5` worst-case interval tolerance stack-up (`RCB-09`).
//!
//! Because `PILOT-FOUNDRY-01` refuted uncorrelated Gaussian RSS tolerance assumptions under
//! correlated manufacturing drift, `frob-foundry` strictly sums worst-case half-widths
//! `sum_i |delta_i|` using typed `frob_core::qty::Length` (zero bare `f64` in public API).

use frob_core::qty::Length;

/// One dimensional feature contributing nominal length and worst-case symmetric tolerance half-width.
#[derive(Debug, Clone, PartialEq)]
pub struct ToleranceContributor {
    pub part_name: String,
    pub nominal: Length,
    pub half_width: Length,
}

/// Conservative worst-case interval stack-up box (`ADR-KILL-TOLERANCE-M5`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorstCaseToleranceBox {
    pub nominal_total: Length,
    pub worst_case_half_width: Length,
    pub min_bound: Length,
    pub max_bound: Length,
    /// Conservative reference only: uncorrelated RSS half-width (always `<= worst_case_half_width`).
    pub refuted_rss_reference: Length,
}

/// Compute exact worst-case interval stack-up (strictly rejecting optimistic RSS under correlated drift).
#[must_use]
pub fn compute_worst_case_stackup(contributors: &[ToleranceContributor]) -> WorstCaseToleranceBox {
    let mut nom = 0.0_f64;
    let mut wc = 0.0_f64;
    let mut rss_sq = 0.0_f64;
    for c in contributors {
        let h = c.half_width.value().abs();
        nom += c.nominal.value();
        wc += h;
        rss_sq += h * h;
    }
    WorstCaseToleranceBox {
        nominal_total: Length::new(nom),
        worst_case_half_width: Length::new(wc),
        min_bound: Length::new(nom - wc),
        max_bound: Length::new(nom + wc),
        refuted_rss_reference: Length::new(rss_sq.sqrt()),
    }
}

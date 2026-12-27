#![deny(unsafe_code)]

//! Law tests, known answers, and negative controls for Mathematics Compendium section D.8:
//! Statistics and decisions (`N12-48`, Appendix D.8).
//!
//! Covers all 19 rows of `registries/compendium/d8.toml`: all 25 explicitly named tests from
//! `N12-48`'s test plan plus one `d8_nc_*` test for every row's negative control (41 tests total).
//! Exact rational arithmetic for every table, bound, and index; explicit-seed deterministic
//! simulations with stated binomial intervals for calibration checks.

use std::f64::consts::PI;

use frob_conformance::compendium::d8::{
    AttributionVerdict, D8Error, SplitMix64, attribution_contrast_exact, betting_e_binary_exact,
    betting_e_general_exact, betting_e_min_pairs_exact, conformal_qhat_exact,
    conformal_quantile_index_exact, conformal_survivors_exact,
    constant_retry_false_promotion_exact, control_variate_estimate_exact,
    control_variate_saving_cap_exact, control_variate_variance_exact,
    defensive_mixture_bound_factor_exact, defensive_mixture_weight_exact,
    doubly_robust_added_variance_exact, doubly_robust_enumeration_exact, doubly_robust_value_exact,
    erfc_f64, evsi_as_verdict, evsi_normal, friction_law_mu1, friction_law_mu2,
    friction_law_mu3_omitted, good_turing_as_upper_bound, good_turing_unseen_mass_exact,
    importance_sampling_expectation_exact, kendall_tau_bootstrap_ci, kendall_tau_exact,
    kendall_tau_f64, kendall_tau_top_band_exact, kendall_top_band_indices,
    mlmc_optimal_allocation_exact, mlmc_telescoping_exact, mlmc_total_cost_exact,
    nonpredictable_betting_simulation, normal_cdf, normal_pdf, normal_quantile, normal_sf,
    paired_lower_bound, peeking_fixed_n_pvalue_simulation, probability_of_necessity_exact,
    probe_separates_intervals_exact, probe_separates_readings_exact,
    race_per_comparison_level_exact, reality_band_coverage_exact, reality_band_exact,
    retry_budget_spent_exact, retry_level_exact, shapley_but_for_causes, shapley_values_exact,
    simulate_null_race, simulate_random_walk_splitting, splitting_cv_squared_exact, student_t_95,
    verify_splitting_child_streams, ville_null_calibration, ville_threshold_exact,
    zero_failure_min_episodes_exact, zero_failure_upper_bounds,
};
use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::control_runner::{evaluate_aa_campaign, paired_lower_bound_95};

// ============================================================================
// Row 1: Ville's inequality
// ============================================================================

#[test]
fn d8_ville_null_calibration() {
    // Exact threshold: 1 / alpha.
    assert_eq!(
        ville_threshold_exact(&r(1, 20)).expect("alpha=0.05"),
        ri(20)
    );
    assert_eq!(
        ville_threshold_exact(&r(1, 100)).expect("alpha=0.01"),
        ri(100)
    );

    // Seeded null calibration over 10^4 simulated null comparisons with optional stopping.
    // Tolerance: 3.5-sigma upper binomial margin (alpha + 3.5 * sqrt(alpha*(1-alpha)/N)).
    let seed = 0xD801_2026_u64;
    let alpha = 0.05;
    let trials = 10_000;
    let horizon = 64;
    let res = ville_null_calibration(alpha, 0.5, trials, horizon, seed)
        .expect("ville null calibration runs");
    assert_eq!(res.seed, seed);
    assert_eq!(res.trials, trials);

    let tol = 3.5 * res.binomial_se;
    assert!(
        res.empirical_rate <= alpha + tol,
        "seed={seed}: empirical optional-stopping crossing rate {:.5} exceeded alpha+3.5*SE ({:.5})",
        res.empirical_rate,
        alpha + tol
    );
    // Reproducibility from the explicit seed.
    let res2 = ville_null_calibration(alpha, 0.5, trials, horizon, seed).expect("replay");
    assert_eq!(res, res2);
}

#[test]
fn d8_peeking_pvalue_inflates() {
    // Negative control: fixed-n z-test peeked at every step 1..=100 exceeds alpha = 0.05 dramatically.
    let seed = 0xD801_0002_u64;
    let alpha = 0.05;
    let trials = 10_000;
    let res = peeking_fixed_n_pvalue_simulation(alpha, trials, 100, seed)
        .expect("peeking simulation runs");
    let upper_null = alpha + 5.0 * res.binomial_se;
    assert!(
        res.empirical_rate > upper_null && res.empirical_rate > 0.25,
        "seed={seed}: peeked fixed-n p-value must inflate crossing rate well above alpha={alpha} (got {:.4})",
        res.empirical_rate
    );
}

// ============================================================================
// Row 2: Betting e-process
// ============================================================================

#[test]
fn d8_etable_16_and_22() {
    let p0 = r(5, 100);
    let p1 = r(30, 100);
    let alpha = r(1, 100);
    let threshold = ri(100);

    // One clean pair multiplies by 0.95 / 0.70 = 19/14; one exceedance divides by 6 (multiplies by 1/6).
    assert_eq!(
        betting_e_binary_exact(&p0, &p1, 1, 0, true).expect("clean pair"),
        r(19, 14)
    );
    assert_eq!(
        betting_e_binary_exact(&p0, &p1, 1, 1, true).expect("exceedance"),
        r(1, 6)
    );

    // Exact rational powers: 15 clean pairs < 100, 16 clean pairs >= 100.
    let e_15_0 = betting_e_binary_exact(&p0, &p1, 15, 0, true).expect("15 clean");
    let e_16_0 = betting_e_binary_exact(&p0, &p1, 16, 0, true).expect("16 clean");
    assert!(e_15_0 < threshold, "15 clean pairs must stay below 100");
    assert!(e_16_0 >= threshold, "16 clean pairs must reach >= 100");
    assert_eq!(
        betting_e_min_pairs_exact(&p0, &p1, &alpha, 0).expect("min clean"),
        16
    );

    // With one exceedance: 21 pairs (20 clean + 1 exceedance) < 100, 22 pairs (21 clean + 1) >= 100.
    let e_21_1 = betting_e_binary_exact(&p0, &p1, 21, 1, true).expect("21 pairs, 1 exc");
    let e_22_1 = betting_e_binary_exact(&p0, &p1, 22, 1, true).expect("22 pairs, 1 exc");
    assert!(e_21_1 < threshold, "21 pairs with 1 exceedance < 100");
    assert!(e_22_1 >= threshold, "22 pairs with 1 exceedance >= 100");
    assert_eq!(
        betting_e_min_pairs_exact(&p0, &p1, &alpha, 1).expect("min with 1 exc"),
        22
    );

    // General bounded paired differences product matches exact rational multiplication.
    let e_gen = betting_e_general_exact(&[r(1, 2), r(1, 4)], &[r(1, 2), r(-1, 2)], true)
        .expect("general betting e-process");
    assert_eq!(e_gen, &r(5, 4) * &r(7, 8));

    // Refused under an uncontrolled determinism class.
    assert_eq!(
        betting_e_binary_exact(&p0, &p1, 16, 0, false),
        Err(D8Error::UncontrolledDeterminism)
    );
    assert_eq!(
        betting_e_general_exact(&[r(1, 2)], &[r(1, 2)], false),
        Err(D8Error::UncontrolledDeterminism)
    );
}

#[test]
fn d8_nc_betting_nonpredictable_inflates() {
    // Negative control: choosing bet lambda_i after seeing d_i violates predictability and
    // causes the null crossing rate to explode far above alpha = 0.05.
    let seed = 0xD802_0001_u64;
    let alpha = 0.05;
    let res = nonpredictable_betting_simulation(alpha, 0.5, 2_000, 12, seed)
        .expect("nonpredictable betting simulation");
    assert!(
        res.empirical_rate > 0.99,
        "seed={seed}: hindsight bet must inflate null crossing rate to ~1.0 (got {:.4})",
        res.empirical_rate
    );
}

// ============================================================================
// Row 3: Error budget for retries (compendium-only)
// ============================================================================

#[test]
fn d8_level_series_telescopes() {
    let alpha = r(1, 20);
    // Known answer: alpha = 1/20, index 7 -> alpha_7 = 1/1120, spent = 7/160.
    assert_eq!(retry_level_exact(&alpha, 7).expect("alpha_7"), r(1, 1120));
    assert_eq!(
        retry_budget_spent_exact(&alpha, 7).expect("spent 7"),
        r(7, 160)
    );

    // Exact partial sums telescope to alpha * m / (m + 1) for every m up to 10^4.
    let mut sum = Rat::zero();
    for m in 1..=10_000u64 {
        let term = retry_level_exact(&alpha, m).expect("term");
        sum = &sum + &term;
        if m <= 25 || m == 100 || m == 1_000 || m == 10_000 {
            let expected = retry_budget_spent_exact(&alpha, m).expect("closed form");
            assert_eq!(sum, expected, "telescoping mismatch at m={m}");
            assert!(sum < alpha, "spent level must stay strictly below alpha");
        }
    }
    assert_eq!(sum, Rat::from_i128(10_000, 20 * 10_001));
}

#[test]
fn d8_fourteen_retries_51_percent() {
    // Negative control: constant alpha = 5% per retry over 14 independent null submissions gives
    // 1 - 0.95^14 = 0.512325... (~51.2%, tenfold inflation of the 5% budget).
    let alpha = r(1, 20);
    let fp = constant_retry_false_promotion_exact(&alpha, 14).expect("14 constant retries");
    assert!(
        fp > r(512, 1000) && fp < r(513, 1000),
        "expected 1 - 0.95^14 in (0.512, 0.513), got {:.6}",
        fp.to_f64()
    );
    // Contrast with telescoping series after 14 retries: spent = (1/20)*(14/15) = 7/150 < 0.05.
    let spent = retry_budget_spent_exact(&alpha, 14).expect("telescoped 14");
    assert_eq!(spent, r(7, 150));
    assert!(spent < alpha);
}

// ============================================================================
// Row 4: Race correction (compendium-only)
// ============================================================================

#[test]
fn d8_race_union_bound() {
    let alpha = r(1, 20);
    let n_arms = 8u64;
    let per_comp = race_per_comparison_level_exact(&alpha, n_arms).expect("8-way race level");
    assert_eq!(per_comp, r(1, 140));
    // Exact union bound: (N - 1) * (alpha / (N - 1)) == alpha.
    assert_eq!(&ri((n_arms - 1) as i64) * &per_comp, alpha);

    // Seeded null race of N = 8 keeps incumbent at least 1 - alpha (0.95) within binomial CI.
    let seed = 0xD804_0001_u64;
    let trials = 10_000;
    let sim = simulate_null_race(8, per_comp.to_f64(), trials, seed).expect("null race sim");
    let keep_rate = 1.0 - sim.empirical_rate;
    let tol = 3.5 * (0.05_f64 * 0.95 / (trials as f64)).sqrt();
    assert!(
        keep_rate >= 0.95 - tol,
        "seed={seed}: corrected 8-way null race keep rate {:.5} fell below 0.95 - 3.5*SE ({:.5})",
        keep_rate,
        0.95 - tol
    );
}

#[test]
fn d8_nc_race_uncorrected_level_inflates() {
    // Negative control: spending alpha = 0.05 per comparison in an 8-way null race drops
    // incumbent retention to (1 - 0.05)^7 ~= 0.698 << 0.95.
    let seed = 0xD804_0002_u64;
    let sim = simulate_null_race(8, 0.05, 10_000, seed).expect("uncorrected null race");
    let keep_rate = 1.0 - sim.empirical_rate;
    assert!(
        keep_rate < 0.75,
        "seed={seed}: uncorrected 8-way race must drop incumbent retention near 0.70 (got {:.4})",
        keep_rate
    );
}

// ============================================================================
// Row 5: Paired lower bound (compendium-only)
// ============================================================================

#[test]
fn d8_paired_lower_bound_t_1833() {
    // Known answer: n = 10 -> df = 9 -> t_{0.95, 9} = 1.8331129... (matches 1.833).
    let t9 = student_t_95(9).expect("t_{0.95, 9}");
    assert!(
        (t9 - 1.833_112_932_65).abs() < 1e-6,
        "expected t_95(9) ~= 1.833113, got {t9}"
    );
    assert!((t9 - 1.833).abs() < 2e-4);

    // Ten equal log-ratios (s = 0) admit exactly the common ratio.
    let equal_pairs = vec![(5.0, 2.0); 10];
    let eq_res = paired_lower_bound(&equal_pairs).expect("10 equal pairs");
    assert_eq!(eq_res.n, 10);
    assert!(eq_res.sample_std.abs() < 1e-14);
    assert!((eq_res.t_95 - 1.833_112_932_65).abs() < 1e-6);
    assert!((eq_res.geometric_mean_ratio - 2.5).abs() < 1e-12);
    assert!((eq_res.admitted_ratio - 2.5).abs() < 1e-12);

    // Law: for non-constant pairs, admitted ratio < geometric mean and tends to it as n grows.
    let block: [(f64, f64); 10] = [
        (2.1, 1.0),
        (2.4, 1.0),
        (1.8, 1.0),
        (2.7, 1.0),
        (2.0, 1.0),
        (2.3, 1.0),
        (1.9, 1.0),
        (2.6, 1.0),
        (2.2, 1.0),
        (2.5, 1.0),
    ];
    let b1 = paired_lower_bound(&block).expect("n=10");
    assert!(b1.admitted_ratio < b1.geometric_mean_ratio);

    let mut b4_pairs = Vec::with_capacity(40);
    let mut b64_pairs = Vec::with_capacity(640);
    for _ in 0..4 {
        b4_pairs.extend_from_slice(&block);
    }
    for _ in 0..64 {
        b64_pairs.extend_from_slice(&block);
    }
    let b4 = paired_lower_bound(&b4_pairs).expect("n=40");
    let b64 = paired_lower_bound(&b64_pairs).expect("n=640");
    assert!(b1.admitted_ratio < b4.admitted_ratio);
    assert!(b4.admitted_ratio < b64.admitted_ratio);
    assert!(b64.admitted_ratio < b64.geometric_mean_ratio);
    assert!(
        (b64.geometric_mean_ratio - b64.admitted_ratio)
            < 0.15 * (b1.geometric_mean_ratio - b1.admitted_ratio)
    );
}

#[test]
fn d8_paired_lower_bound_retains_reciprocal_extremes_and_constant_ratios() {
    let tiny = f64::from_bits(1);
    let pairs = [(tiny, 1.5), (1.5, tiny)].repeat(5);
    let bound = paired_lower_bound(&pairs).expect("finite endpoints despite extreme quotients");
    let log_size = 1.5_f64.ln() - tiny.ln();
    let expected_sd = log_size * (10.0_f64 / 9.0).sqrt();
    assert!(bound.mean_log_ratio.abs() < 1e-12);
    assert!((bound.sample_std - expected_sd).abs() < 1e-11);
    assert!((bound.geometric_mean_ratio - 1.0).abs() < 1e-12);
    assert!((bound.admitted_ratio.ln() + bound.t_95 * log_size / 3.0).abs() < 1e-11);
    let mut grouped = pairs;
    grouped.sort_by(|x, y| x.0.total_cmp(&y.0));
    let reordered = paired_lower_bound(&grouped).expect("same pairs grouped by sign");
    assert_eq!(reordered.geometric_mean_ratio, 1.0);
    assert_eq!(reordered.admitted_ratio, bound.admitted_ratio);

    // Both divisions round to the same smallest positive binary64 value.
    let distinct = [(tiny, 1.0), (tiny, 1.5)].repeat(5);
    let varying = paired_lower_bound(&distinct).expect("representable subnormal results");
    let sd = 0.5 * 1.5_f64.ln() * (10.0_f64 / 9.0).sqrt();
    assert!((varying.sample_std - sd).abs() < 1e-12);
    for (a, b) in [(1.0, 10.0), (5.0, 4.0), (tiny, 1.0), (f64::MAX, 1.0)] {
        let same = paired_lower_bound(&[(a, b); 10]).expect("constant A/B");
        assert_eq!(same.sample_std, 0.0);
        assert_eq!(same.geometric_mean_ratio, a / b);
        assert_eq!(same.admitted_ratio, a / b);
    }
}

#[test]
fn d8_paired_lower_bound_refuses_unrepresentable_results() {
    for pair in [(f64::MAX, 0.5), (f64::MIN_POSITIVE, f64::MAX), (0.0, 1.0)] {
        assert!(matches!(
            paired_lower_bound(&[pair; 10]),
            Err(D8Error::InvalidParameter(_))
        ));
    }
    // A finite geometric mean cannot redeem a lower endpoint below binary64.
    let pairs = [(f64::MAX, f64::from_bits(1)), (f64::from_bits(1), f64::MAX)].repeat(5);
    assert!(matches!(
        paired_lower_bound(&pairs),
        Err(D8Error::InvalidParameter(_))
    ));
}

#[test]
fn d8_paired_lower_bound_order_and_rounded_mean_precision() {
    // 1) 16-pair reversal invariance and non-dropped tiny squared deviations:
    // Neumaier drops the ten small residuals in forward order (ss = 262144.0)
    // and retains them in reversed order, flipping the A/A decision at the
    // truncated bound. Use platform-computed bounds rather than transcendental
    // last-bit goldens.
    let mut pairs = [
        (2.238_025_234_900_057_5e136_f64, 1.0),
        (9.796_935_406_473_272e-87_f64, 1.0),
    ]
    .repeat(2);
    pairs.extend([
        (1.480_741_569_130_244_2e25_f64, 1.0),
        (1.480_730_272_011_709_6e25_f64, 1.0),
    ]);
    pairs.extend(
        [
            (1.480_735_920_560_234_6e25_f64, 1.0),
            (1.480_735_920_560_171_5e25_f64, 1.0),
        ]
        .repeat(5),
    );
    let reversed: Vec<_> = pairs.iter().copied().rev().collect();
    let fwd = paired_lower_bound(&pairs).expect("forward 16-pair witness");
    let bwd = paired_lower_bound(&reversed).expect("reversed 16-pair witness");
    assert_eq!(fwd, bwd);
    let truncated_sd = (262_144.0_f64 / 15.0).sqrt();
    assert!(
        fwd.sample_std > truncated_sd,
        "small squared deviations must not be dropped into 262144.0 (got {})",
        fwd.sample_std
    );
    let truncated_lb = (fwd.mean_log_ratio - fwd.t_95 * truncated_sd / 4.0).exp();
    let arm_a = [1.0_f64; 16];
    let arm_b: Vec<f64> = pairs.iter().map(|&(b, _)| b).collect();
    let arm_b_rev: Vec<f64> = arm_b.iter().copied().rev().collect();
    assert_eq!(
        paired_lower_bound_95(&arm_a, &arm_b),
        paired_lower_bound_95(&arm_a, &arm_b_rev)
    );
    assert_eq!(
        evaluate_aa_campaign(&arm_a, &arm_b, 1.02),
        evaluate_aa_campaign(&arm_a, &arm_b_rev, 1.02)
    );
    assert!(evaluate_aa_campaign(&arm_a, &arm_b, truncated_lb).is_ok());
    assert!(evaluate_aa_campaign(&arm_a, &arm_b_rev, truncated_lb).is_ok());

    // 2) Adjacent binary logs spread (normal branch): the two logs differ by
    // 1 ULP while their rounded mean collapses to an endpoint; centering
    // residuals prevents sqrt(2)x sample_std inflation.
    let b0 = 2.0_f64.powi(865);
    let b1 = b0 * (1.0 + 2.0_f64.powi(-43));
    let log_step = b1.ln() - b0.ln();
    assert!(log_step > 0.0);
    let tight = [(b0, 1.0), (b1, 1.0)].repeat(5);
    let tight_rev: Vec<_> = tight.iter().copied().rev().collect();
    let tight_fwd = paired_lower_bound(&tight).expect("adjacent binary logs");
    let tight_bwd = paired_lower_bound(&tight_rev).expect("reversed adjacent binary logs");
    assert_eq!(tight_fwd, tight_bwd);
    let expected_sd = 0.5 * log_step * (10.0_f64 / 9.0).sqrt();
    assert!(
        (tight_fwd.sample_std - expected_sd).abs() <= 1e-12 * expected_sd,
        "rounded-mean spread inflation: got {} vs expected {}",
        tight_fwd.sample_std,
        expected_sd
    );
    assert!(tight_fwd.admitted_ratio <= tight_fwd.geometric_mean_ratio);

    // 3) Adjacent binary logs in the subnormal log-difference branch.
    let denom = 2.0_f64.powi(500);
    let num0 = 2.0_f64.powi(-540);
    let num1 = num0 * (1.0 + 2.0_f64.powi(-43));
    let sub_step = (num1.ln() - denom.ln()) - (num0.ln() - denom.ln());
    assert!(sub_step > 0.0);
    let sub_tight = [(num0, denom), (num1, denom)].repeat(5);
    let sub_tight_bound = paired_lower_bound(&sub_tight).expect("subnormal adjacent logs");
    let expected_sub_sd = 0.5 * sub_step * (10.0_f64 / 9.0).sqrt();
    assert!(
        (sub_tight_bound.sample_std - expected_sub_sd).abs() <= 1e-12 * expected_sub_sd,
        "subnormal rounded-mean spread inflation: got {} vs expected {}",
        sub_tight_bound.sample_std,
        expected_sub_sd
    );

    // 4) Constant subnormal mixed-scale reversal invariance on mean_log_ratio.
    let tiny = f64::from_bits(1);
    let sub_const = [(tiny, 1.0), (3.0 * tiny, 3.0)].repeat(5);
    let sub_const_rev: Vec<_> = sub_const.iter().copied().rev().collect();
    assert_eq!(
        paired_lower_bound(&sub_const).expect("constant subnormal fwd"),
        paired_lower_bound(&sub_const_rev).expect("constant subnormal rev")
    );

    // 5) Real Student-t(11) A/A control decision remains invariant and
    // distinguishable from a crossing arm.
    let arm_a_12 = [1.0_f64; 12];
    let arm_b_12 = [0.965_379_745_808_236_4, 1.227_238_181_596_214_1].repeat(6);
    let arm_b_12_rev: Vec<f64> = arm_b_12.iter().copied().rev().collect();
    assert_eq!(
        paired_lower_bound_95(&arm_a_12, &arm_b_12),
        paired_lower_bound_95(&arm_a_12, &arm_b_12_rev)
    );
    assert!(evaluate_aa_campaign(&arm_a_12, &arm_b_12, 1.02).is_ok());
    assert!(evaluate_aa_campaign(&arm_a_12, &arm_b_12_rev, 1.02).is_ok());
    let crossing: Vec<f64> = arm_b_12.iter().map(|x| x * 1.001).collect();
    assert!(evaluate_aa_campaign(&arm_a_12, &crossing, 1.02).is_err());
}

#[test]
fn d8_nc_paired_lower_bound_refuses_under_10() {
    // Negative control: fewer than ten pairs is refused.
    let nine_pairs = vec![(2.0, 1.0); 9];
    assert_eq!(
        paired_lower_bound(&nine_pairs),
        Err(D8Error::InsufficientPairs {
            n: 9,
            min_required: 10
        })
    );
    assert!(matches!(
        paired_lower_bound(&[]),
        Err(D8Error::InsufficientPairs {
            n: 0,
            min_required: 10
        })
    ));
}

// ============================================================================
// Row 6: Control-variate estimator
// ============================================================================

#[test]
fn d8_control_variate_variance() {
    // Exact rational variance formula check:
    // Var(Y_hi) = 4, n = 20, N = 200, rho = 4/5 -> (4/20) * (1 - 16/25 * (1 - 1/10))
    // = (1/5) * (1 - 144/250) = (1/5) * (106/250) = 53/625.
    let exact_var =
        control_variate_variance_exact(&ri(4), 20, 200, &r(4, 5)).expect("exact CV variance");
    assert_eq!(exact_var, r(53, 625));

    // Exact point estimate identity check when beta = 0 reduces to plain Y_hi_bar(n).
    let y_hi = [ri(2), ri(4), ri(6)];
    let y_lo_n = [ri(1), ri(2), ri(3)];
    let y_lo_big = [ri(1), ri(2), ri(3), ri(4), ri(5), ri(3)];
    assert_eq!(
        control_variate_estimate_exact(&y_hi, &y_lo_n, &y_lo_big, &Rat::zero()).expect("beta=0"),
        ri(4)
    );
    assert_eq!(
        control_variate_estimate_exact(&y_hi, &y_lo_n, &y_lo_big, &ri(2)).expect("beta=2"),
        ri(6)
    );

    // Seeded bivariate normal fixture verifying unbiasedness and empirical variance match.
    let seed = 0xD806_0001_u64;
    let mut rng = SplitMix64::new(seed);
    let rho = 0.8_f64;
    let sigma_perp = (1.0 - rho * rho).sqrt();
    let true_mu = 3.5_f64;
    let n = 20usize;
    let big_n = 200usize;
    let reps = 4_000usize;
    let beta_opt = rho; // Unit variances => optimal beta = rho.

    let mut ests = Vec::with_capacity(reps);
    for _ in 0..reps {
        let mut sum_hi = 0.0;
        let mut sum_lo_n = 0.0;
        let mut sum_lo_big = 0.0;
        for i in 0..big_n {
            let z1 = rng.next_standard_normal();
            let y_lo = z1;
            sum_lo_big += y_lo;
            if i < n {
                let z2 = rng.next_standard_normal();
                let y_hi = true_mu + rho * z1 + sigma_perp * z2;
                sum_hi += y_hi;
                sum_lo_n += y_lo;
            }
        }
        let est =
            (sum_hi / n as f64) - beta_opt * (sum_lo_n / n as f64 - sum_lo_big / big_n as f64);
        ests.push(est);
    }
    let emp_mean = ests.iter().sum::<f64>() / (reps as f64);
    let emp_var = ests
        .iter()
        .map(|&e| (e - emp_mean) * (e - emp_mean))
        .sum::<f64>()
        / ((reps - 1) as f64);
    let theory_var = (1.0 / n as f64) * (1.0 - rho * rho * (1.0 - (n as f64) / (big_n as f64)));
    assert!(
        (emp_mean - true_mu).abs() < 0.02,
        "seed={seed}: CV estimator biased: emp_mean={emp_mean}, true={true_mu}"
    );
    assert!(
        (emp_var - theory_var).abs() / theory_var < 0.08,
        "seed={seed}: CV empirical var {emp_var:.6} disagreed with formula {theory_var:.6}"
    );
}

#[test]
fn d8_saving_cap_values() {
    // Known answers: 1/(1 - 0.7^2) = 100/51 ~= 1.96; rho = 0.894 -> ~5.0; rho = 0.949 -> ~10.1.
    let s70 = control_variate_saving_cap_exact(&r(7, 10)).expect("rho=0.7");
    assert_eq!(s70, r(100, 51));
    assert!((s70.to_f64() - 1.96).abs() < 0.005);

    let s894 = control_variate_saving_cap_exact(&r(894, 1000)).expect("rho=0.894");
    assert_eq!(s894, Rat::from_i128(1_000_000, 200_764));
    assert!((s894.to_f64() - 5.0).abs() < 0.05);

    let s949 = control_variate_saving_cap_exact(&r(949, 1000)).expect("rho=0.949");
    assert_eq!(s949, Rat::from_i128(1_000_000, 99_399));
    assert!((s949.to_f64() - 10.1).abs() < 0.05);
}

#[test]
fn d8_nc_control_variate_wrong_sign_beta() {
    // Negative control: using +beta instead of -beta inflates variance above plain Monte Carlo.
    let seed = 0xD806_0002_u64;
    let mut rng = SplitMix64::new(seed);
    let rho = 0.85_f64;
    let sigma_perp = (1.0 - rho * rho).sqrt();
    let n = 20usize;
    let big_n = 200usize;
    let reps = 2_000usize;
    let mut bad_ests = Vec::with_capacity(reps);
    for _ in 0..reps {
        let mut sum_hi = 0.0;
        let mut sum_lo_n = 0.0;
        let mut sum_lo_big = 0.0;
        for i in 0..big_n {
            let z1 = rng.next_standard_normal();
            sum_lo_big += z1;
            if i < n {
                let z2 = rng.next_standard_normal();
                sum_hi += rho * z1 + sigma_perp * z2;
                sum_lo_n += z1;
            }
        }
        // Wrong sign (+rho instead of -rho): variance jumps to (1/n)*(1 + 3*rho^2*(1-n/N)).
        bad_ests
            .push((sum_hi / n as f64) + rho * (sum_lo_n / n as f64 - sum_lo_big / big_n as f64));
    }
    let mean = bad_ests.iter().sum::<f64>() / (reps as f64);
    let bad_var = bad_ests
        .iter()
        .map(|&e| (e - mean) * (e - mean))
        .sum::<f64>()
        / ((reps - 1) as f64);
    let plain_mc_var = 1.0 / (n as f64);
    assert!(
        bad_var > 2.0 * plain_mc_var,
        "seed={seed}: wrong-sign beta must inflate variance far above plain MC ({bad_var:.5} vs {plain_mc_var:.5})"
    );
}

// ============================================================================
// Row 7: Multilevel estimator
// ============================================================================

#[test]
fn d8_mlmc_telescoping_and_cost() {
    // Exact telescoping identity over 4 levels.
    let levels = [r(3, 2), r(11, 6), r(23, 12), r(47, 24)];
    assert_eq!(
        mlmc_telescoping_exact(&levels).expect("telescoping"),
        levels[3]
    );

    // Known answer: two levels (V, C) = (1, 1) and (1/100, 100) -> cost (1 + 1)^2 / eps^2 = 4 / eps^2.
    let vars = [ri(1), r(1, 100)];
    let costs = [ri(1), ri(100)];
    let eps_sq = r(1, 25);
    let total_cost = mlmc_total_cost_exact(&vars, &costs, &eps_sq).expect("MLMC cost");
    assert_eq!(total_cost, &ri(4) / &eps_sq);
    assert_eq!(total_cost, ri(100));

    // Verify optimal allocation achieves exact target variance eps^2 and exact minimum cost 4/eps^2.
    let alloc = mlmc_optimal_allocation_exact(&vars, &costs, &eps_sq).expect("optimal N_l");
    assert_eq!(alloc, vec![ri(50), r(1, 2)]);
    let achieved_var = &(&vars[0] / &alloc[0]) + &(&vars[1] / &alloc[1]);
    let achieved_cost = &(&alloc[0] * &costs[0]) + &(&alloc[1] * &costs[1]);
    assert_eq!(achieved_var, eps_sq);
    assert_eq!(achieved_cost, total_cost);
}

#[test]
fn d8_nc_mlmc_perturbed_allocation_costs_more() {
    // Negative control: any perturbed allocation achieving the same variance eps^2 has strictly
    // higher total cost than the Cauchy-Schwarz optimum.
    let vars = [ri(1), r(1, 100)];
    let costs = [ri(1), ri(100)];
    let eps_sq = r(1, 25);
    let opt_cost = mlmc_total_cost_exact(&vars, &costs, &eps_sq).expect("opt cost");

    // Perturbed allocation: N_0' = 40 (vs optimal 50), solve for N_1' to keep total variance == eps_sq.
    // 1/40 + (1/100)/N_1' = 1/25 => (1/100)/N_1' = 3/200 => N_1' = 2/3.
    let n0_bad = ri(40);
    let n1_bad = r(2, 3);
    let var_bad = &(&vars[0] / &n0_bad) + &(&vars[1] / &n1_bad);
    assert_eq!(var_bad, eps_sq);
    let cost_bad = &(&n0_bad * &costs[0]) + &(&n1_bad * &costs[1]);
    assert_eq!(cost_bad, r(320, 3));
    assert!(
        cost_bad > opt_cost,
        "perturbed allocation cost {cost_bad} must exceed optimal {opt_cost}"
    );
}

// ============================================================================
// Row 8: Doubly robust estimator
// ============================================================================

#[test]
fn d8_doubly_robust_unbiased_enumeration() {
    let p = r(1, 10);
    // Exact enumeration over Y in {0, 1}, A in {0, 1}: E[Z] == theta for every cheap model m.
    for theta in [r(0, 1), r(1, 4), r(3, 7), r(9, 10), r(1, 1)] {
        for m in [ri(-3), ri(0), r(1, 3), r(1, 2), ri(1), ri(7)] {
            let (ez, var_z) = doubly_robust_enumeration_exact(&theta, &m, &p).expect("DR enum");
            assert_eq!(ez, theta, "DR must be unbiased for theta={theta}, m={m}");

            // Exact variance identity: Var(Z) == Var(Y) + ((1-p)/p) * E[(Y - m)^2].
            let one = Rat::one();
            let var_y = &theta * &(&one - &theta);
            let e_sq_err =
                &(&theta * &(&(&one - &m) * &(&one - &m))) + &(&(&one - &theta) * &(&m * &m));
            let expected_var = &var_y + &(&(&(&one - &p) / &p) * &e_sq_err);
            assert_eq!(var_z, expected_var);
        }
    }
}

#[test]
fn d8_doubly_robust_variance_2_25() {
    let p = r(1, 10);
    // Perfect prediction (error = 0) adds variance 0.
    assert_eq!(
        doubly_robust_added_variance_exact(&Rat::zero(), &p).expect("perfect m"),
        Rat::zero()
    );
    // Constant prediction error 1/2 at p = 0.1 adds exact 9 * (1/4) = 9/4 = 2.25.
    let added = doubly_robust_added_variance_exact(&r(1, 2), &p).expect("err=1/2");
    assert_eq!(added, r(9, 4));

    // Also verified via full state enumeration at m = 1/2 (where |Y - 1/2| = 1/2 for all Y in {0,1}).
    let theta = r(2, 5);
    let (_, var_z) = doubly_robust_enumeration_exact(&theta, &r(1, 2), &p).expect("enum m=1/2");
    let var_y = &theta * &(&Rat::one() - &theta);
    assert_eq!(&var_z - &var_y, r(9, 4));
}

#[test]
fn d8_nc_doubly_robust_post_hoc_model_biases() {
    // Negative control: choosing m_i AFTER seeing Y_i and A_i (e.g. peeking to set m = Y when
    // audited A = 1 and m = 0 when unaudited A = 0) breaks unbiasedness: E[Z] = p * theta != theta.
    let theta = r(3, 5);
    let p = r(1, 10);
    let one = Rat::one();
    let zero = Rat::zero();

    let z_1_1 = doubly_robust_value_exact(&one, true, &one, &p).expect("A=1,Y=1,m=1");
    let z_1_0 = doubly_robust_value_exact(&zero, false, &one, &p).expect("A=0,Y=1,m=0");
    let z_0_1 = doubly_robust_value_exact(&zero, true, &zero, &p).expect("A=1,Y=0,m=0");
    let z_0_0 = doubly_robust_value_exact(&zero, false, &zero, &p).expect("A=0,Y=0,m=0");

    let biased_ez = &(&(&theta * &p) * &z_1_1)
        + &(&(&(&theta * &(&one - &p)) * &z_1_0)
            + &(&(&(&(&one - &theta) * &p) * &z_0_1)
                + &(&(&(&one - &theta) * &(&one - &p)) * &z_0_0)));
    assert_eq!(biased_ez, &p * &theta);
    assert_ne!(
        biased_ez, theta,
        "post-hoc choice of m_i must introduce bias"
    );
}

// ============================================================================
// Row 9: Kendall tau and its top-weighted form
// ============================================================================

#[test]
fn d8_kendall_small_cases() {
    let base = [ri(1), ri(2), ri(3), ri(4)];
    let rev = [ri(4), ri(3), ri(2), ri(1)];
    let swap = [ri(1), ri(3), ri(2), ri(4)];

    // Known answers: identical = 1, reversed = -1, one adjacent swap on n = 4 -> (5 - 1)/6 = 2/3.
    assert_eq!(kendall_tau_exact(&base, &base).expect("identical"), ri(1));
    assert_eq!(kendall_tau_exact(&base, &rev).expect("reversed"), ri(-1));
    assert_eq!(kendall_tau_exact(&base, &swap).expect("one swap"), r(2, 3));
    assert!(
        (kendall_tau_f64(&[1.0, 2.0, 3.0, 4.0], &[1.0, 3.0, 2.0, 4.0]) - 2.0 / 3.0).abs() < 1e-15
    );

    // Top-band sizing m = max(10, 3k): k = 2 -> m = 10, k = 5 -> m = 15.
    let xs: Vec<Rat> = (1..=20).map(ri).collect();
    let ys: Vec<Rat> = (1..=20).map(ri).collect();
    assert_eq!(kendall_top_band_indices(&xs, &ys, 2).len(), 10);
    assert_eq!(kendall_top_band_indices(&xs, &ys, 5).len(), 15);
    assert_eq!(
        kendall_tau_top_band_exact(&xs, &ys, 2).expect("top band"),
        ri(1)
    );

    // Law: bivariate normal population with known tau = (2/pi)*arcsin(rho) covered by bootstrap CI.
    let seed = 0xD809_0001_u64;
    let mut rng = SplitMix64::new(seed);
    let rho = 0.8_f64;
    let true_tau = (2.0 / PI) * rho.asin();
    let sigma_perp = (1.0 - rho * rho).sqrt();
    let n = 120usize;
    let mut fx = Vec::with_capacity(n);
    let mut fy = Vec::with_capacity(n);
    for _ in 0..n {
        let z1 = rng.next_standard_normal();
        let z2 = rng.next_standard_normal();
        fx.push(z1);
        fy.push(rho * z1 + sigma_perp * z2);
    }
    let (lo, hi) =
        kendall_tau_bootstrap_ci(&fx, &fy, 400, 0.05, seed ^ 0x55).expect("bootstrap CI");
    assert!(
        lo <= true_tau && true_tau <= hi,
        "seed={seed}: 95% bootstrap CI [{lo:.4}, {hi:.4}] missed population tau={true_tau:.4}"
    );
}

#[test]
fn d8_nc_kendall_promoted_only_biased() {
    // Negative control: computing tau on promoted top-k designs only gives tau = 1.0 (>= 0.7),
    // masking severe misordering across the full top band (m = 10, tau < 0.5).
    let cheap: Vec<Rat> = (1..=12).rev().map(ri).collect(); // 12, 11, ..., 1
    // Top 3 promoted agree perfectly (12, 11, 10), while ranks 4..=10 are reversed!
    let high: Vec<Rat> = [12, 11, 10, 3, 4, 5, 6, 7, 8, 9, 2, 1]
        .into_iter()
        .map(ri)
        .collect();

    let tau_promoted_only = kendall_tau_exact(&cheap[0..3], &high[0..3]).expect("promoted-only");
    let tau_top_band = kendall_tau_top_band_exact(&cheap, &high, 3).expect("top band m=10");

    assert_eq!(tau_promoted_only, ri(1));
    assert!(
        tau_top_band < r(1, 2),
        "true top-band tau ({tau_top_band}) must fall below 0.5 while promoted-only reads 1.0"
    );
}

// ============================================================================
// Row 10: Split-conformal survivor set
// ============================================================================

#[test]
fn d8_conformal_index_38_of_39() {
    let alpha = r(1, 20);
    // Known answer: n = 39, alpha = 0.05 -> ceil(40 * 0.95) = 38.
    assert_eq!(
        conformal_quantile_index_exact(39, &alpha).expect("38 of 39"),
        38
    );

    let residuals: Vec<Rat> = (1..=39).map(|i| r(i, 100)).collect();
    let qhat = conformal_qhat_exact(&residuals, &alpha).expect("qhat 38th");
    assert_eq!(qhat, r(38, 100));

    // Survivor selection: every design within 2 * qhat of the k-th best cheap score advances.
    let scores = [r(100, 100), r(90, 100), r(20, 100), r(10, 100)];
    // k = 2 -> 2nd best is 0.90; cutoff = 0.90 - 2*0.38 = 0.14 -> indices 0, 1, 2 advance; 3 (0.10) dropped.
    let survivors = conformal_survivors_exact(&scores, 2, &qhat).expect("survivors");
    assert_eq!(survivors, vec![0, 1, 2]);

    // Exchangeable calibration simulation: empirical coverage >= 1 - alpha within 3.5*SE.
    let seed = 0xD80A_0001_u64;
    let mut rng = SplitMix64::new(seed);
    let trials = 4_000usize;
    let mut covered = 0usize;
    for _ in 0..trials {
        let mut cal: Vec<f64> = (0..39).map(|_| rng.next_standard_normal().abs()).collect();
        cal.sort_by(|a, b| a.total_cmp(b));
        let q = cal[37]; // 38th smallest (0-based 37)
        let test_res = rng.next_standard_normal().abs();
        if test_res <= q {
            covered += 1;
        }
    }
    let cov = (covered as f64) / (trials as f64);
    let se = (0.95_f64 * 0.05 / (trials as f64)).sqrt();
    assert!(
        cov >= 0.95 - 3.5 * se,
        "seed={seed}: exchangeable conformal coverage {cov:.4} fell below 0.95 - 3.5*SE"
    );
}

#[test]
fn d8_conformal_needs_19() {
    let alpha = r(1, 20);
    // Known answer: n = 18 cannot support alpha = 0.05 because ceil(19 * 0.95) = 19 > 18.
    assert_eq!(
        conformal_quantile_index_exact(18, &alpha),
        Err(D8Error::InsufficientCalibrationSamples {
            n: 18,
            required_index: 19
        })
    );
    // n = 19 is the exact minimum for alpha = 0.05: ceil(20 * 0.95) = 19 <= 19.
    assert_eq!(
        conformal_quantile_index_exact(19, &alpha).expect("n=19 valid"),
        19
    );
}

#[test]
fn d8_conformal_promoted_only_undercovers() {
    // Negative control: when residuals correlate with the cheap score (small residuals on high
    // promoted scores, larger residuals elsewhere), calibrating q_hat on promoted designs only
    // severely under-covers fresh exchangeable draws from the full pool.
    let seed = 0xD80A_0002_u64;
    let mut rng = SplitMix64::new(seed);
    let trials = 2_000usize;
    let mut covered = 0usize;
    for _ in 0..trials {
        // Draw 100 pool designs: score s ~ Uniform(0, 1), residual scale = 0.1 + 2.0 * (1 - s).
        let mut pool: Vec<(f64, f64)> = (0..100)
            .map(|_| {
                let s = rng.next_open01();
                let scale = 0.1 + 2.0 * (1.0 - s);
                let res = rng.next_standard_normal().abs() * scale;
                (s, res)
            })
            .collect();
        // Calibrate ONLY on the top 39 promoted designs (largest cheap score s -> smallest noise).
        pool.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut promoted_res: Vec<f64> = pool[0..39].iter().map(|&(_, r)| r).collect();
        promoted_res.sort_by(|a, b| a.total_cmp(b));
        let q_promoted = promoted_res[37];

        // Fresh exchangeable test design from the full pool.
        let s_test = rng.next_open01();
        let res_test = rng.next_standard_normal().abs() * (0.1 + 2.0 * (1.0 - s_test));
        if res_test <= q_promoted {
            covered += 1;
        }
    }
    let cov = (covered as f64) / (trials as f64);
    assert!(
        cov < 0.80,
        "seed={seed}: promoted-only conformal calibration must under-cover well below 0.95 (got {cov:.4})"
    );
}

// ============================================================================
// Row 11: Reality band (compendium-only)
// ============================================================================

#[test]
fn d8_reality_band_index() {
    // Known answer: n = 20 at the 19th order statistic guarantees coverage 19/21.
    assert_eq!(
        reality_band_coverage_exact(20, 19).expect("19/21"),
        r(19, 21)
    );
    let residuals: Vec<Rat> = (1..=20).map(|i| r(i, 100)).collect();
    let band = reality_band_exact(&r(5, 2), &residuals, 19, true).expect("calibrated band");
    assert_eq!(band.n, 20);
    assert_eq!(band.order_stat_k, 19);
    assert_eq!(band.q_hat, r(19, 100));
    assert_eq!(band.coverage_level, r(19, 21));
    assert_eq!(band.lower, r(231, 100));
    assert_eq!(band.upper, r(269, 100));
}

#[test]
fn d8_nc_reality_band_uncalibrated_family_refused() {
    // Negative control: a band issued for a design outside the calibrated family is refused.
    let residuals: Vec<Rat> = (1..=20).map(|i| r(i, 100)).collect();
    assert_eq!(
        reality_band_exact(&r(5, 2), &residuals, 19, false),
        Err(D8Error::OutsideCalibratedFamily)
    );
}

// ============================================================================
// Row 12: Zero-failure bound
// ============================================================================

#[test]
fn d8_zero_failure_29956() {
    // Known answer: delta = 0.05, p* = 10^-4 -> exact n = 29,956 from (1 - p*)^n <= delta.
    let p_star = r(1, 10_000);
    let delta = r(1, 20);
    let n = zero_failure_min_episodes_exact(&p_star, &delta).expect("exact 29956");
    assert_eq!(n, 29_956);

    // Also verify small-n exact rational powers directly: p* = 1/10, delta = 1/20 -> n = 29.
    let n_small = zero_failure_min_episodes_exact(&r(1, 10), &delta).expect("exact 29");
    assert_eq!(n_small, 29);
    assert!(r(9, 10).powu(28) > delta);
    assert!(r(9, 10).powu(29) <= delta);

    // Upper-bound chain 1 - delta^(1/n) <= ln(1/delta)/n on independent seeds.
    let seeds: Vec<u64> = (1..=100u64).collect();
    let (exact_b, log_b) = zero_failure_upper_bounds(&seeds, 0.05).expect("independent seeds");
    assert!(exact_b > 0.0 && exact_b <= log_b);
}

#[test]
fn d8_nc_zero_failure_shared_seed_invalid() {
    // Negative control: dependent episodes (shared seed) are refused and cannot license the bound.
    let dup_seeds = vec![42u64; 100];
    assert_eq!(
        zero_failure_upper_bounds(&dup_seeds, 0.05),
        Err(D8Error::DependentSeeds {
            episodes: 100,
            unique_seeds: 1
        })
    );
}

// ============================================================================
// Row 13: Bounded-weight importance sampling
// ============================================================================

#[test]
fn d8_defensive_mixture_factor() {
    // Known answer: beta = 1/2 caps every weight at 2 and doubles the zero-failure bound.
    let beta = r(1, 2);
    let cap = defensive_mixture_bound_factor_exact(&beta).expect("factor=2");
    assert_eq!(cap, ri(2));

    // Unbiasedness by exact enumeration over a 4-state finite fixture + weight bound w_i <= 1/beta.
    let support = [
        (r(1, 10), r(0, 1), true), // q' puts 0 mass on this failure -> w = 1/beta = 2
        (r(2, 10), r(5, 10), true), // q' oversamples -> w < 1
        (r(3, 10), r(3, 10), false),
        (r(4, 10), r(2, 10), false),
    ];
    let true_fail_prob = r(3, 10);
    let (est_mean, max_w) =
        importance_sampling_expectation_exact(&support, &beta).expect("IS exact enumeration");
    assert_eq!(est_mean, true_fail_prob, "defensive IS must be unbiased");
    assert_eq!(max_w, cap, "worst-case weight must hit exact cap 1/beta");
    for (p_i, qp_i, _) in &support {
        let w = defensive_mixture_weight_exact(p_i, qp_i, &beta).expect("weight");
        assert!(!w.is_neg() && w <= cap);
    }
}

#[test]
fn d8_nc_importance_sampling_drops_beta() {
    // Negative control: dropping factor beta = 1/2 understates the zero-failure bound by 2x,
    // allowing a true failure rate p = ln(20)/n concentrated where q' = 0 to produce zero failures
    // with probability (1 - beta*p)^n ~= sqrt(0.05) = 22.4% >> 5%.
    let n = 1_000_usize;
    let delta = 0.05_f64;
    let beta = 0.5_f64;
    let wrong_bound = (1.0 / delta).ln() / (n as f64); // drops beta!
    let correct_bound = (1.0 / delta).ln() / (beta * (n as f64));
    assert!((correct_bound / wrong_bound - 2.0).abs() < 1e-12);

    // Under q = beta * p + (1 - beta) * q' with q'(fail) = 0, q(fail) = beta * wrong_bound.
    let prob_zero_failures_under_wrong_bound = (1.0 - beta * wrong_bound).powi(n as i32);
    assert!(
        prob_zero_failures_under_wrong_bound > 0.20
            && prob_zero_failures_under_wrong_bound > 4.0 * delta,
        "dropping beta lets false zero-failure rate jump to {:.4} >> delta={delta}",
        prob_zero_failures_under_wrong_bound
    );
}

// ============================================================================
// Row 14: Splitting variance (Estimated)
// ============================================================================

#[test]
fn d8_splitting_cv_7_percent() {
    // Known answer: L = 6, p_0 = 0.1, N = 10^4 -> CV^2 = 0.0054 (27/5000), CV ~= 7.35% (~7%).
    let cv_sq = splitting_cv_squared_exact(6, &r(1, 10), 10_000).expect("CV^2");
    assert_eq!(cv_sq, r(27, 5000));
    let cv = cv_sq.to_f64().sqrt();
    assert!((cv - 0.073_484_692).abs() < 1e-6);

    // Known-probability fixture: symmetric random walk starting at 1 hitting 8 before 0 (p = 1/8)
    // via 3 splitting levels (thresholds 2, 4, 8; p_0 = 1/2 per level).
    let seed = 0xD80E_0001_u64;
    let est = simulate_random_walk_splitting(3, 1_000, seed, false).expect("splitting walk");
    let expected_cv = splitting_cv_squared_exact(3, &r(1, 2), 1_000)
        .expect("walk CV^2")
        .to_f64()
        .sqrt();
    assert!(
        (est - 0.125).abs() <= 4.0 * 0.125 * expected_cv,
        "seed={seed}: splitting estimate {est:.5} outside 4*CV of exact 0.125 (CV={expected_cv:.4})"
    );

    let streams: Vec<u64> = (100..110).collect();
    verify_splitting_child_streams(&streams).expect("distinct child streams accepted");
}

#[test]
fn d8_nc_splitting_duplicate_streams() {
    // Negative control: children sharing the parent's RNG stream are duplicates — rejected by the
    // stream guard and collapsing every level to 0 or 1 in simulation (massive variance blowup).
    let dup_streams = [7u64, 7, 7, 7];
    assert_eq!(
        verify_splitting_child_streams(&dup_streams),
        Err(D8Error::DuplicateStreams {
            expected: 4,
            unique: 1
        })
    );

    // With duplicate streams, every trial in a level gets the identical outcome => product in {0, 1}.
    let mut ests = Vec::with_capacity(200);
    for s in 0..200u64 {
        let est = simulate_random_walk_splitting(3, 200, 0xD80E_1000 + s, true)
            .expect("dup-stream splitting");
        assert!(
            est == 0.0 || est == 1.0,
            "duplicate streams collapse to 0 or 1"
        );
        ests.push(est);
    }
    let mean = ests.iter().sum::<f64>() / (ests.len() as f64);
    let var =
        ests.iter().map(|&e| (e - mean) * (e - mean)).sum::<f64>() / ((ests.len() - 1) as f64);
    let emp_cv_sq = var / (mean * mean);
    let formula_cv_sq = splitting_cv_squared_exact(3, &r(1, 2), 200)
        .expect("formula CV^2")
        .to_f64();
    assert!(
        emp_cv_sq > 50.0 * formula_cv_sq,
        "duplicate child streams must explode CV^2 ({emp_cv_sq:.3} vs independent {formula_cv_sq:.4})"
    );
}

// ============================================================================
// Row 15: Unseen-mode mass (Good-Turing)
// ============================================================================

#[test]
fn d8_good_turing() {
    // Known answer: 3 singleton modes among 60 failures give 3/60 = 1/20 = 0.05.
    assert_eq!(
        good_turing_unseen_mass_exact(3, 60).expect("3/60"),
        r(1, 20)
    );
    assert_eq!(
        good_turing_unseen_mass_exact(0, 60).expect("0/60"),
        Rat::zero()
    );
}

#[test]
fn d8_nc_good_turing_not_a_bound() {
    // Negative control: reporting Good-Turing as an upper bound on unseen failure rate is refused,
    // and on a two-mode distribution where mode B has mass 0.40 yet was unseen in 60 draws of mode A
    // (or 3 singletons -> GT = 0.05), the true unseen mass 0.40 strictly exceeds 0.05.
    assert_eq!(
        good_turing_as_upper_bound(3, 60),
        Err(D8Error::GoodTuringNotABound)
    );
    let gt = good_turing_unseen_mass_exact(3, 60).expect("GT=0.05");
    let true_unseen_mass = r(2, 5); // 0.40
    assert!(true_unseen_mass > gt);
}

// ============================================================================
// Row 16: Probability of necessity and contrast
// ============================================================================

#[test]
fn d8_pn_planted_and_placebo() {
    // Planted cause: PN = 1, placebo flip rate rho_0 = 0 -> contrast = 1 -> NamedCause.
    assert_eq!(probability_of_necessity_exact(10, 10).expect("PN=1"), ri(1));
    let planted = attribution_contrast_exact(10, 0, 10).expect("planted cause");
    assert_eq!(planted.pn, ri(1));
    assert_eq!(planted.placebo_flip_rate, Rat::zero());
    assert_eq!(planted.contrast, ri(1));
    assert_eq!(planted.verdict, AttributionVerdict::NamedCause);

    // Placebo intervention: PN equals rho_0 -> contrast = 0 -> NotACause.
    let placebo = attribution_contrast_exact(2, 2, 10).expect("placebo");
    assert_eq!(placebo.pn, r(1, 5));
    assert_eq!(placebo.placebo_flip_rate, r(1, 5));
    assert_eq!(placebo.contrast, Rat::zero());
    assert_eq!(placebo.verdict, AttributionVerdict::NotACause);

    // Chaotic fixture: every nudge flips the outcome (rho_0 = 1) -> `chaotic: unattributable`.
    let chaotic = attribution_contrast_exact(10, 10, 10).expect("chaotic");
    assert_eq!(chaotic.verdict, AttributionVerdict::ChaoticUnattributable);
    assert_eq!(chaotic.verdict.as_str(), "chaotic: unattributable");
}

#[test]
fn d8_nc_pn_earliest_anomaly_not_cause() {
    // Negative control: an early benign anomaly (timestamp t = 1) rescues 0/10 failures (PN = 0),
    // while a later true cause (timestamp t = 5) rescues 10/10 (PN = 1, contrast = 1).
    let events = [
        ("early-benign-anomaly", 1u32, 0u64),
        ("planted-cause", 5, 10),
    ];
    let earliest = events
        .iter()
        .min_by_key(|&&(_, t, _)| t)
        .expect("earliest event");
    let earliest_rep = attribution_contrast_exact(earliest.2, 0, 10).expect("earliest report");
    let true_cause_rep = attribution_contrast_exact(events[1].2, 0, 10).expect("cause report");

    assert_eq!(earliest.0, "early-benign-anomaly");
    assert_eq!(earliest_rep.verdict, AttributionVerdict::NotACause);
    assert_eq!(true_cause_rep.verdict, AttributionVerdict::NamedCause);
}

// ============================================================================
// Row 17: Shapley summary
// ============================================================================

#[test]
fn d8_shapley_efficiency_and_counterexample() {
    // Case 1: either intervention alone prevents failure (OR of preventions => two but-for causes).
    // v(empty)=0, v({0})=1, v({1})=1, v({0,1})=1 -> phi = (1/2, 1/2).
    let v_either = [ri(0), ri(1), ri(1), ri(1)];
    let phi_either = shapley_values_exact(2, &v_either).expect("either-alone Shapley");
    assert_eq!(phi_either, vec![r(1, 2), r(1, 2)]);
    assert_eq!(&phi_either[0] + &phi_either[1], &v_either[3] - &v_either[0]);
    assert_eq!(
        shapley_but_for_causes(2, &v_either).expect("but-for either"),
        vec![0, 1]
    );

    // Case 2: only both together prevent failure (AND of preventions => zero but-for causes).
    // v(empty)=0, v({0})=0, v({1})=0, v({0,1})=1 -> phi = (1/2, 1/2) AGAIN!
    let v_both = [ri(0), ri(0), ri(0), ri(1)];
    let phi_both = shapley_values_exact(2, &v_both).expect("both-together Shapley");
    assert_eq!(phi_both, vec![r(1, 2), r(1, 2)]);
    assert_eq!(&phi_both[0] + &phi_both[1], &v_both[3] - &v_both[0]);
    assert_eq!(
        shapley_but_for_causes(2, &v_both).expect("but-for both"),
        Vec::<usize>::new()
    );

    // 3-player game with a negative Shapley value still satisfies exact efficiency.
    let v3 = [
        ri(0),
        r(1, 2),
        r(1, 2),
        r(9, 10),
        r(-1, 5),
        r(2, 5),
        r(2, 5),
        r(7, 10),
    ];
    let phi3 = shapley_values_exact(3, &v3).expect("3-player Shapley");
    let sum3 = phi3.iter().fold(Rat::zero(), |a, b| &a + b);
    assert_eq!(sum3, &v3[7] - &v3[0]);
    assert!(
        phi3[2].is_neg(),
        "player 2 hurts every coalition so phi_2 must be negative (got {})",
        phi3[2]
    );
}

#[test]
fn d8_nc_shapley_equal_not_equal_necessity() {
    // Negative control: equal Shapley vectors (1/2, 1/2) do NOT imply equal necessity (2 vs 0 but-for).
    let v_either = [ri(0), ri(1), ri(1), ri(1)];
    let v_both = [ri(0), ri(0), ri(0), ri(1)];
    let phi1 = shapley_values_exact(2, &v_either).expect("phi1");
    let phi2 = shapley_values_exact(2, &v_both).expect("phi2");
    let bf1 = shapley_but_for_causes(2, &v_either).expect("bf1");
    let bf2 = shapley_but_for_causes(2, &v_both).expect("bf2");

    assert_eq!(phi1, phi2);
    assert_ne!(bf1, bf2);
    assert_eq!(bf1.len(), 2);
    assert_eq!(bf2.len(), 0);
}

// ============================================================================
// Row 18: Value of sample information (EVSI)
// ============================================================================

#[test]
fn d8_evsi_limits() {
    // Verify special-function accuracy first (both series <= 2.5 and continued-fraction > 2.5 branches).
    assert!((erfc_f64(0.0) - 1.0).abs() < 1e-15);
    assert!((erfc_f64(4.0) - 1.541_725_790_028_002e-8).abs() < 1e-15);
    assert!((normal_cdf(0.0) - 0.5).abs() < 1e-15);
    assert!((normal_sf(1.959_963_984_540_054) - 0.025).abs() < 1e-13);
    assert!((normal_pdf(0.0) - 1.0 / (2.0 * PI).sqrt()).abs() < 1e-15);
    assert!((normal_quantile(0.95).expect("z_0.95") - 1.644_853_626_951_472_2).abs() < 1e-12);

    // Known answer: m = 0 gives s_tilde * phi(0) = s_tilde / sqrt(2*pi) ~= 0.39894228 * s_tilde.
    let e0_1 = evsi_normal(0.0, 1.0).expect("m=0, s=1");
    assert!((e0_1 - 1.0 / (2.0 * PI).sqrt()).abs() < 1e-12);
    assert!((e0_1 - 0.398_942_280_401_432_7).abs() < 1e-12);
    let e0_3 = evsi_normal(0.0, 3.0).expect("m=0, s=3");
    assert!((e0_3 - 3.0 * e0_1).abs() < 1e-12);

    // Value 0 when s_tilde = 0.
    assert_eq!(evsi_normal(0.0, 0.0).expect("s=0"), 0.0);
    assert_eq!(evsi_normal(2.5, 0.0).expect("s=0"), 0.0);

    // Strictly increasing in s_tilde and strictly decreasing in |m|; symmetric in m.
    let s_vals = [0.25, 0.5, 1.0, 2.0, 4.0];
    for w in s_vals.windows(2) {
        let a = evsi_normal(0.8, w[0]).expect("evsi a");
        let b = evsi_normal(0.8, w[1]).expect("evsi b");
        assert!(b > a, "EVSI must increase in s_tilde: {a} vs {b}");
    }
    let m_vals = [0.0, 0.25, 0.5, 1.0, 2.0, 4.0];
    for w in m_vals.windows(2) {
        let a = evsi_normal(w[0], 1.0).expect("evsi m a");
        let b = evsi_normal(w[1], 1.0).expect("evsi m b");
        assert!(b < a, "EVSI must decrease in |m|: {a} vs {b}");
    }
    assert!(
        (evsi_normal(-1.2, 1.5).expect("neg m") - evsi_normal(1.2, 1.5).expect("pos m")).abs()
            < 1e-15
    );
}

#[test]
fn d8_nc_evsi_not_a_verdict() {
    // Negative control: using EVSI as a verdict is refused, and even a losing candidate (m < 0)
    // has strictly positive EVSI (an informative experiment to run, never a passing verdict).
    assert_eq!(evsi_as_verdict(0.5, 1.0), Err(D8Error::EvsiNotAVerdict));
    let evsi_losing = evsi_normal(-0.5, 1.0).expect("EVSI for losing prior mean");
    assert!(evsi_losing > 0.19);
}

// ============================================================================
// Row 19: Disjoint-reading probe
// ============================================================================

#[test]
fn d8_probe_friction_laws() {
    let v_05 = r(1, 2);
    let v_10 = ri(1);
    let v_15 = r(3, 2);

    // Agree at 0.5 m/s (both 0.5) and imply opposite designs at 1.5 m/s (0.5 vs 0.9).
    assert_eq!(friction_law_mu1(&v_05), r(1, 2));
    assert_eq!(friction_law_mu2(&v_05), r(1, 2));
    assert_eq!(friction_law_mu1(&v_15), r(1, 2));
    assert_eq!(friction_law_mu2(&v_15), r(9, 10));

    // Probe at 0.5 m/s separates nothing even with zero reading error.
    assert!(
        !probe_separates_readings_exact(
            &friction_law_mu1(&v_05),
            &friction_law_mu2(&v_05),
            &Rat::zero()
        )
        .expect("probe at 0.5")
    );

    // Probe at 1.0 m/s reads 0.5 vs 0.7 -> separates iff reading error eps < 0.1.
    let r1 = friction_law_mu1(&v_10);
    let r2 = friction_law_mu2(&v_10);
    assert_eq!(r1, r(1, 2));
    assert_eq!(r2, r(7, 10));
    assert!(probe_separates_readings_exact(&r1, &r2, &r(99, 1000)).expect("eps=0.099 < 0.1"));
    assert!(!probe_separates_readings_exact(&r1, &r2, &r(1, 10)).expect("eps=0.1 touches at 0.6"));
    assert!(!probe_separates_readings_exact(&r1, &r2, &r(11, 100)).expect("eps=0.11 overlaps"));

    // Direct interval API check.
    assert!(
        probe_separates_intervals_exact((&r(4, 10), &r(59, 100)), (&r(61, 100), &r(8, 10)))
            .expect("disjoint intervals")
    );
}

#[test]
fn d8_nc_probe_omitted_third_law_defeats() {
    // Negative control: an omitted third law mu_3 that follows mu_1 up to 1.0 m/s and departs to
    // mu_2(1.5) = 0.9 at 1.5 m/s defeats the 1.0 m/s probe completely.
    let v_10 = ri(1);
    let v_15 = r(3, 2);

    assert_eq!(friction_law_mu3_omitted(&v_10), friction_law_mu1(&v_10));
    assert_eq!(friction_law_mu3_omitted(&v_15), friction_law_mu2(&v_15));
    assert!(
        !probe_separates_readings_exact(
            &friction_law_mu1(&v_10),
            &friction_law_mu3_omitted(&v_10),
            &Rat::zero()
        )
        .expect("mu_1 vs mu_3 at 1.0 m/s")
    );
    // Yet a probe at 1.5 m/s separates mu_1 from mu_3 cleanly.
    assert!(
        probe_separates_readings_exact(
            &friction_law_mu1(&v_15),
            &friction_law_mu3_omitted(&v_15),
            &r(1, 10)
        )
        .expect("mu_1 vs mu_3 at 1.5 m/s")
    );
}

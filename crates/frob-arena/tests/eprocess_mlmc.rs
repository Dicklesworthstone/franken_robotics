#![forbid(unsafe_code)]

//! Owned integration & negative-control test suite for `RCB-07D` (`frob-arena`):
//! - 1,000-trial A/A null calibration (`false_positive_rate <= alpha`) of ONS betting e-process,
//! - Strong-effect sequential stopping,
//! - Giles 2-level MLMC control variate variance reduction + planted biased/uncorrelated fast-tier
//!   negative control automatically triggering `MlmcScorecardTag::TierSensitive`.

use frob_arena::study::eprocess_mlmc::{
    EProcessVerdict, MlmcScorecardTag, OnsBettingEProcess, estimate_mlmc_two_level,
};

struct SplitMix64(u64);
impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn next_u01(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }
}

#[test]
fn ons_eprocess_passes_1000_trial_aa_null_calibration_and_detects_real_effect() {
    let alpha = 0.05;
    let mut rng = SplitMix64(2026_1218);
    let mut false_positives = 0usize;

    // 1,000-trial A/A null calibration: X_t ~ Bernoulli(0.5) under H0: E[X] <= 0.5
    for _ in 0..1000 {
        let mut ep = OnsBettingEProcess::new(alpha, 0.5).expect("ep");
        let mut rejected = false;
        for _ in 0..80 {
            let x = if rng.next_u01() < 0.5 { 1.0 } else { 0.0 };
            if ep.update(x) == Some(EProcessVerdict::RejectedNull) {
                rejected = true;
                break;
            }
        }
        if rejected {
            false_positives += 1;
        }
    }
    let fpr = (false_positives as f64) / 1000.0;
    assert!(
        fpr <= alpha,
        "1000-trial A/A null FPR {fpr} exceeded nominal alpha {alpha} ({false_positives}/1000)"
    );

    // Real effect (true win rate 0.85) rejects H0 quickly
    let mut ep_alt = OnsBettingEProcess::new(alpha, 0.5).expect("ep alt");
    let mut stopped_at = None;
    for step in 1..=100 {
        let x = if rng.next_u01() < 0.85 { 1.0 } else { 0.0 };
        if ep_alt.update(x) == Some(EProcessVerdict::RejectedNull) {
            stopped_at = Some(step);
            break;
        }
    }
    assert!(
        stopped_at.is_some(),
        "ONS betting e-process must reject H0 under 0.85 true advantage"
    );
}

#[test]
fn ons_paired_wealth_stays_serializable_through_the_full_compare_horizon() {
    use frob_core::canon::to_canonical;
    use frob_core::json::Json;

    // eval.compare uses half of its two-sided alpha for each arm.
    let mut winning = OnsBettingEProcess::new(0.025, 0.5).unwrap();
    let mut losing = winning.clone();
    for step in 1..=4096 {
        let expected = if step < 13 {
            EProcessVerdict::Continue
        } else {
            EProcessVerdict::RejectedNull
        };
        assert_eq!(winning.update(1.0), Some(expected));
        assert_eq!(losing.update(0.0), Some(EProcessVerdict::Continue));
        assert_eq!(losing.max_wealth(), 1.0);
        assert_eq!(winning.wealth(), winning.max_wealth());
        if step == 2230 {
            // The first two factors are 1 and 1.3060788438069004, then
            // lambda reaches 0.75 and each further win pays a factor 11/8.
            assert!((winning.wealth() / 1.796_308_434_758_066_8e308 - 1.0).abs() < 1e-13);
        } else if step >= 2231 {
            assert_eq!(winning.wealth(), f64::MAX);
        }
    }
    for arm in [&winning, &losing] {
        assert_eq!(arm.steps(), 4096);
        // The verdict writes the decimal string via Tree::Num -> Json::Num.
        let value = arm.max_wealth().to_string();
        let bytes = to_canonical(&Json::Num(&value)).unwrap();
        assert_eq!(bytes.as_str().parse::<f64>().unwrap(), arm.max_wealth());
    }
    let before = winning.clone();
    assert_eq!(winning.update(f64::NAN), None);
    assert_eq!(winning, before);
    assert_eq!(winning.update(0.5), Some(EProcessVerdict::RejectedNull));
    assert_eq!(winning.wealth(), f64::MAX);
    assert_eq!(winning.update(0.0), Some(EProcessVerdict::RejectedNull));
    assert_eq!(winning.wealth(), 0.625 * f64::MAX);
    assert_eq!(winning.max_wealth(), f64::MAX);
}

#[test]
fn mlmc_control_variate_activates_when_correlated_and_reverts_to_tier_sensitive_when_uncorrelated()
{
    // Correlated fast tier (`rho^2 ~ 0.99 >= 0.50`) activates MLMC control variate
    let paired_ref = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
    let paired_fast = [1.05, 1.98, 3.02, 3.95, 5.04, 5.99, 7.01, 7.96];
    let extra_fast = [4.4, 4.6, 4.5, 4.5];
    let ok = estimate_mlmc_two_level(&paired_ref, &paired_fast, &extra_fast, false).expect("mlmc");
    assert_eq!(ok.tag, MlmcScorecardTag::MlmcActive);
    assert!(ok.rho_squared >= 0.95);

    // Negative control (RCB-07D AC4/AC5): uncorrelated/broken fast tier (`rho^2 < 0.50`) MUST revert!
    let bad_fast = [5.0, -5.0, 5.0, -5.0, 5.0, -5.0, 5.0, -5.0];
    let reverted =
        estimate_mlmc_two_level(&paired_ref, &bad_fast, &extra_fast, false).expect("reverted");
    assert_eq!(reverted.tag, MlmcScorecardTag::TierSensitive);
    assert!(reverted.rho_squared < 0.50);
    // Estimate falls back to unbiased pure referee mean (4.5)
    assert!((reverted.estimate - 4.5).abs() <= 1e-12);

    // Explicit `--fixed-n` fallback honors FixedNFallback tag
    let fixed =
        estimate_mlmc_two_level(&paired_ref, &paired_fast, &extra_fast, true).expect("fixed");
    assert_eq!(fixed.tag, MlmcScorecardTag::FixedNFallback);
    assert!((fixed.estimate - 4.5).abs() <= 1e-12);
}

#[test]
fn scorecard_preserves_infeasible_denominator_and_qual_rejects_train_leakage() {
    use frob_arena::metrics::EpisodeOutcome;
    use frob_arena::qual::{QualificationError, evaluate_blinded_qualification};
    use frob_arena::registry::{ArenaTaskRegistry, RegisteredTask, RegistryError, SplitPartition};
    use frob_arena::scorecard::Scorecard;
    use frob_core::id::hash_blob;
    use frob_spec::{TaskId, VerdictKind};

    let mut reg = ArenaTaskRegistry::new();
    let tid1 = TaskId::from_digest(hash_blob(b"task-train"));
    let tid2 = TaskId::from_digest(hash_blob(b"task-leak"));
    reg.register(RegisteredTask {
        task_id: tid1,
        name: "cart-train".to_owned(),
        world_family: "threshold-lip".to_owned(),
        split: SplitPartition::Train,
        analytic_fixture: true,
    })
    .expect("register train");
    // Same world family cannot be registered under ConfirmHeldOut (GATE-ARENA-02)!
    assert!(matches!(
        reg.register(RegisteredTask {
            task_id: tid2,
            name: "cart-leak".to_owned(),
            world_family: "threshold-lip".to_owned(),
            split: SplitPartition::ConfirmHeldOut,
            analytic_fixture: true,
        }),
        Err(RegistryError::SplitLeakage { .. })
    ));

    // Denominator integrity (INV-ARENA-03): 2 Pass + 1 Fail + 1 Infeasible -> 2/4 = 0.50 (NOT 2/3!)
    let eps = [
        EpisodeOutcome {
            verdict: VerdictKind::Pass,
            margin: Some(0.2),
            time_to_verdict_s: 1.0,
            censored: false,
        },
        EpisodeOutcome {
            verdict: VerdictKind::Pass,
            margin: Some(0.1),
            time_to_verdict_s: 1.5,
            censored: false,
        },
        EpisodeOutcome {
            verdict: VerdictKind::Fail,
            margin: Some(-0.1),
            time_to_verdict_s: 2.0,
            censored: false,
        },
        EpisodeOutcome {
            verdict: VerdictKind::Infeasible,
            margin: None,
            time_to_verdict_s: 3.0,
            censored: true,
        },
    ];
    let held_out = Scorecard::build(
        "confirm-v1",
        &[("heldout-lip", SplitPartition::ConfirmHeldOut, &eps)],
        false,
    );
    assert_eq!(held_out.total_episodes, 4);
    assert_eq!(held_out.total_infeasible, 1);
    assert!((held_out.aggregate_pass_rate - 0.50).abs() < 1e-12);

    let qual_ok = evaluate_blinded_qualification(&held_out, 0.50).expect("blinded qual");
    assert!(qual_ok.qualified);

    // Negative control: Train split row inside confirmation scorecard is rejected (GATE-QUAL-01)
    let leaked = Scorecard::build(
        "leaked-v1",
        &[("train-lip", SplitPartition::Train, &eps)],
        false,
    );
    assert!(matches!(
        evaluate_blinded_qualification(&leaked, 0.50),
        Err(QualificationError::NonHeldOutRowLeakage { .. })
    ));

    // Negative control: tampering pub Scorecard fields (inflated aggregate_pass_rate = +inf / 1.0
    // or dropping infeasible cells from row.summary.total_episodes) cannot forge GATE-QUAL-01.
    let mut tampered = held_out.clone();
    tampered.aggregate_pass_rate = f64::INFINITY;
    tampered.rows[0].summary.total_episodes = 3; // attempted drop of 1 infeasible cell
    let tampered_verdict = evaluate_blinded_qualification(&tampered, 0.60).expect("recomputed");
    assert!(!tampered_verdict.qualified);
    assert!((tampered_verdict.confirmed_pass_rate - 0.50).abs() < 1e-12);

    // Negative control: zero-episode rows disguised by a nonzero top-level total_episodes fail closed.
    let mut empty_rows = Scorecard::build(
        "empty-rows",
        &[("heldout-empty", SplitPartition::ConfirmHeldOut, &[])],
        false,
    );
    empty_rows.total_episodes = 1;
    empty_rows.aggregate_pass_rate = 1.0;
    assert!(matches!(
        evaluate_blinded_qualification(&empty_rows, 0.50),
        Err(QualificationError::EmptyScorecard)
    ));
}

#[test]
fn ons_rejects_subnormal_alpha_and_mlmc_survives_extreme_finite_scales_without_nan_bypass() {
    // Subnormal alpha where 1.0 / alpha == inf must be rejected instead of silently creating an unreachable threshold.
    assert!(OnsBettingEProcess::new(1e-320, 0.5).is_none());

    // Extreme finite scale [1e160, -1e160]: uncorrelated fast tier must NOT overflow cov^2/(var_r*var_f) to NaN
    // and bypass the TierSensitive reversion guard.
    let big_ref = [1.0e160, -1.0e160, 1.0e160, -1.0e160];
    let uncorr_fast = [1.0e160, 1.0e160, -1.0e160, -1.0e160];
    let extra = [0.0, 0.0];
    let rev =
        estimate_mlmc_two_level(&big_ref, &uncorr_fast, &extra, false).expect("extreme scale MLMC");
    assert_eq!(rev.tag, MlmcScorecardTag::TierSensitive);
    assert!(rev.rho_squared.is_finite() && rev.rho_squared < 0.50);
    assert!(rev.estimate.is_finite());

    // Sum-overflow scale [1e308, 1e308] must keep mean_ref finite under safe_mean.
    let huge_const = [1.0e308, 1.0e308];
    let fixed = estimate_mlmc_two_level(&huge_const, &huge_const, &[], true).expect("huge fixed");
    assert_eq!(fixed.tag, MlmcScorecardTag::FixedNFallback);
    assert!(fixed.estimate.is_finite() && (fixed.estimate - 1.0e308).abs() <= 1.0e296);
}

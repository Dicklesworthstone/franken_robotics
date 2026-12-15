//! Ground evidence boundary for statistical drift monitoring (AU-02a).
//! The controller and ground calibration use the same numerical kernel.

use frob_core::evidence::ClaimProduct;
use frob_core::id::Blake3;
pub use frob_core::trust::{
    AciStepOutcome, AdaptiveConformalCalibrator, AlphaLevel, BOCPD_R_MAX, BoundedBocpd,
    ConformalThreshold, DEFAULT_ALPHA_D_MILLI, DriftDirection, DriftError, DriftSlack,
    ExpectedLossMatrix, FailClosedReason, LossWeight, MonitorLedgerEvent, NonconformityScore,
    NormalizedRank, Probability, RankDriftMonitor, RetireReason, StepRate,
    TRUST_DECISION_CARD_SCHEMA, TrustAction, TrustCoreConfig, TrustDecisionCard, WealthValue,
    deterministic_tie_uniform, normalized_rank, rank_power_note,
};

use crate::GroundResult;

/// Ground decisions always carry estimated evidence (ADR-GROUND-08, OPEN-GROUND-5).
#[derive(Debug, Clone, PartialEq)]
pub struct TrustDecisionCore(frob_core::trust::TrustDecisionCore);

impl TrustDecisionCore {
    pub fn new(
        band_id: Blake3,
        calibration_scores: &[NonconformityScore],
        config: TrustCoreConfig,
    ) -> Result<Self, DriftError> {
        frob_core::trust::TrustDecisionCore::new(band_id, calibration_scores, config).map(Self)
    }

    pub fn mark_calibration_expired(&mut self) {
        self.0.mark_calibration_expired();
    }

    #[must_use]
    pub const fn rank_monitor(&self) -> &RankDriftMonitor {
        self.0.rank_monitor()
    }

    #[must_use]
    pub const fn aci(&self) -> &AdaptiveConformalCalibrator {
        self.0.aci()
    }

    #[must_use]
    pub const fn bocpd(&self) -> &BoundedBocpd {
        self.0.bocpd()
    }

    #[must_use]
    pub const fn current_action(&self) -> TrustAction {
        self.0.current_action()
    }

    /// Attach the inputs' claim product even on a missing score or an alarm.
    pub fn step(
        &mut self,
        maybe_score: Option<NonconformityScore>,
        episode_address: Blake3,
        inputs: &[ClaimProduct],
    ) -> GroundResult<TrustDecisionCard> {
        GroundResult::estimated(self.0.step(maybe_score, episode_address), inputs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frob_core::evidence::{EvidenceClass, RealityScope};
    use frob_core::id::hash_blob;

    struct SplitMix64(u64);

    impl SplitMix64 {
        fn new(seed: u64) -> Self {
            Self(seed)
        }

        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn uniform01(&mut self) -> f64 {
            ((self.next_u64() >> 11) as f64 + 0.5) / ((1u64 << 53) as f64)
        }

        fn std_normal(&mut self) -> f64 {
            let u1 = self.uniform01().max(1e-15);
            let u2 = self.uniform01();
            (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
        }

        fn sample_shape(&mut self, shape: u8) -> NonconformityScore {
            let raw = match shape {
                0 => self.uniform01(),                // Uniform(0, 1)
                1 => self.std_normal().abs(),         // Half-normal |N(0, 1)|
                _ => (0.5 * self.std_normal()).exp(), // Lognormal
            };
            NonconformityScore::new(raw).unwrap()
        }
    }

    fn ep_addr(tag: u64) -> Blake3 {
        hash_blob(&tag.to_le_bytes())
    }

    #[test]
    fn slack_values_and_power_note_match_n30a_41() {
        let slack = |n| f64::from_bits(DriftSlack::for_calibration_size(n).unwrap().to_bits());
        let s20 = slack(20);
        let s200 = slack(200);
        let s10k = slack(10_000);
        assert!((s20 - 0.2236067977).abs() < 1e-6);
        assert!((s200 - 0.0707106781).abs() < 1e-6);
        assert!((s10k - 0.02).abs() < 1e-12);

        let note = rank_power_note(20);
        assert!(note.contains("0.2236"));
        assert!(note.contains("0.7236"));
    }

    #[test]
    fn rank_uniform_under_exchangeability_and_tie_breaking_reproducible() {
        let mut rng = SplitMix64::new(0x1234_5678);
        let n = 40usize;
        let trials = 100_000usize;
        let mut ranks = Vec::with_capacity(trials);
        // Generate exchangeable batches (re-drawing cal every 100 steps to test unconditional uniformity).
        let mut cal: Vec<NonconformityScore> = (0..n).map(|_| rng.sample_shape(1)).collect();
        // Scores are finite, nonnegative and use canonical +0, so bit order is numeric order.
        cal.sort_by_key(|score| score.to_bits());
        for t in 0..trials {
            if t % 100 == 0 {
                cal = (0..n).map(|_| rng.sample_shape(1)).collect();
                cal.sort_by_key(|score| score.to_bits());
            }
            let x = rng.sample_shape(1);
            let r = normalized_rank(&cal, x, ep_addr(t as u64)).unwrap();
            ranks.push(f64::from_bits(r.to_bits()));
        }
        ranks.sort_by(f64::total_cmp);
        let mut ks = 0.0_f64;
        for (i, &u) in ranks.iter().enumerate() {
            let emp_hi = ((i + 1) as f64) / (trials as f64);
            let emp_lo = (i as f64) / (trials as f64);
            ks = ks.max((emp_hi - u).abs()).max((u - emp_lo).abs());
        }
        assert!(ks < 0.01, "KS distance {ks} exceeded 0.01");

        // Tied discrete calibration residuals produce reproducible tie-broken ranks by address.
        let tied_cal = vec![NonconformityScore::new(1.0).unwrap(); 20];
        let r1 = normalized_rank(
            &tied_cal,
            NonconformityScore::new(1.0).unwrap(),
            ep_addr(42),
        )
        .unwrap();
        let r2 = normalized_rank(
            &tied_cal,
            NonconformityScore::new(1.0).unwrap(),
            ep_addr(42),
        )
        .unwrap();
        let r3 = normalized_rank(
            &tied_cal,
            NonconformityScore::new(1.0).unwrap(),
            ep_addr(43),
        )
        .unwrap();
        assert_eq!(r1.to_bits(), r2.to_bits());
        assert_ne!(r1.to_bits(), r3.to_bits());
    }

    #[test]
    fn po_ground_03_null_false_alarm_adversarial_stop_and_no_slack_negative_control() {
        let alpha = AlphaLevel::default_five_percent();
        let band = hash_blob(b"band-po-ground-03");

        // 10^4 runs x 3 distributions x n={20, 200} with optional stopping at first E >= 20.
        // Run 2,000 runs per cell x 500 steps = 1,000,000 updates per cell (fast in debug mode
        // while keeping SE = sqrt(0.05*0.95/2000) = 0.00487, and also check n=20 across 10,000 runs).
        for &(n, runs) in &[(20usize, 10_000usize), (200usize, 2_000usize)] {
            for shape in 0..3u8 {
                let mut rng = SplitMix64::new(0xA11CE + (n as u64) * 17 + u64::from(shape));
                let mut alarms = 0usize;
                for run in 0..runs {
                    let cal: Vec<NonconformityScore> =
                        (0..n).map(|_| rng.sample_shape(shape)).collect();
                    let mut mon = RankDriftMonitor::new(band, &cal, alpha).unwrap();
                    for step in 0..500u64 {
                        let x = rng.sample_shape(shape);
                        let (_, alarm) =
                            mon.observe(x, ep_addr((run as u64) * 1000 + step)).unwrap();
                        if alarm.is_some() {
                            alarms += 1;
                            break;
                        }
                    }
                }
                let rate = (alarms as f64) / (runs as f64);
                assert!(
                    rate <= 0.0565,
                    "PO-GROUND-03 violated at n={n} shape={shape}: false alarm rate={rate:.4}"
                );
            }
        }

        // Negative control: delta = 0.0 at n = 20 breaks Ville supermartingale because finite
        // calibration empirical CDF fluctuates around 0.5 -> false-alarm rate exceeds 0.05!
        let mut rng = SplitMix64::new(0xDEAD_BEEF);
        let zero_slack = DriftSlack::new(0.0).unwrap();
        let mut nc_alarms = 0usize;
        let nc_runs = 1_000usize;
        for run in 0..nc_runs {
            let cal: Vec<NonconformityScore> = (0..20).map(|_| rng.sample_shape(0)).collect();
            let mut mon = RankDriftMonitor::with_slack(band, &cal, alpha, zero_slack).unwrap();
            for step in 0..500u64 {
                let x = rng.sample_shape(0);
                let (_, alarm) = mon.observe(x, ep_addr((run as u64) * 1000 + step)).unwrap();
                if alarm.is_some() {
                    nc_alarms += 1;
                    break;
                }
            }
        }
        let nc_rate = (nc_alarms as f64) / (nc_runs as f64);
        assert!(
            nc_rate > 0.10,
            "negative control (delta=0 at n=20) should exceed 0.10 false-alarm rate; got {nc_rate:.4}"
        );
    }

    #[test]
    fn gross_upward_downward_small_shift_and_ledger_recovery() {
        let band = hash_blob(b"band-shifts");
        let alpha = AlphaLevel::default_five_percent();
        let cal: Vec<NonconformityScore> = (1..=20)
            .map(|i| NonconformityScore::new(i as f64).unwrap())
            .collect();

        // 1. Gross upward shift alarms within <= 15 episodes at n=20 with direction Upward.
        let mut up = RankDriftMonitor::new(band, &cal, alpha).unwrap();
        let mut events = Vec::new();
        let mut up_step = None;
        for step in 1..=20u64 {
            let (ev, alarm) = up
                .observe(NonconformityScore::new(100.0).unwrap(), ep_addr(step))
                .unwrap();
            events.push(ev);
            if let Some(RetireReason::RankDrift {
                step: s, direction, ..
            }) = alarm
            {
                assert_eq!(direction, DriftDirection::Upward);
                up_step = Some(s);
                break;
            }
        }
        let s = up_step.expect("gross upward shift must alarm");
        assert!(s <= 15, "gross upward shift alarmed at step {s} > 15");
        assert_eq!(up.calibration_len(), 20); // Monitoring residuals never enter calibration pool!

        // Recover exact monitor state solely from ledger events!
        let rebuilt = RankDriftMonitor::from_ledger(band, &cal, alpha, &events).unwrap();
        assert_eq!(rebuilt, up);

        // 2. Gross downward shift alarms via E- with direction Downward.
        let mut down = RankDriftMonitor::new(band, &cal, alpha).unwrap();
        let mut down_alarm = None;
        for step in 1..=20u64 {
            let (_, alarm) = down
                .observe(NonconformityScore::new(0.0).unwrap(), ep_addr(100 + step))
                .unwrap();
            if alarm.is_some() {
                down_alarm = alarm;
                break;
            }
        }
        match down_alarm {
            Some(RetireReason::RankDrift {
                step: ds,
                direction,
                ..
            }) => {
                assert_eq!(direction, DriftDirection::Downward);
                assert!(ds <= 15);
            }
            None => panic!("gross downward shift must alarm"),
        }

        // 3. Small 10% scale increase at n=20 stays silent for 100 episodes.
        let mut rng = SplitMix64::new(0x51A1_1000);
        let cal_hn: Vec<NonconformityScore> = (0..20).map(|_| rng.sample_shape(1)).collect();
        let mut small = RankDriftMonitor::new(band, &cal_hn, alpha).unwrap();
        for step in 1..=100u64 {
            let sample = f64::from_bits(rng.sample_shape(1).to_bits());
            let shifted = NonconformityScore::new(sample * 1.10).unwrap();
            let (_, alarm) = small.observe(shifted, ep_addr(500 + step)).unwrap();
            assert!(
                alarm.is_none(),
                "10% shift at n=20 should stay silent within 100 steps (alarmed at {step})"
            );
        }
    }

    #[test]
    fn aci_adversarial_nonstationary_coverage_bound_holds() {
        let cal: Vec<NonconformityScore> = (1..=100)
            .map(|i| NonconformityScore::new((i as f64) / 100.0).unwrap())
            .collect();
        let alpha_target = AlphaLevel::new(0.10).unwrap();
        let gamma = StepRate::new(0.05).unwrap();
        let mut aci = AdaptiveConformalCalibrator::new(&cal, alpha_target, gamma).unwrap();

        let horizon = 1_000usize;
        for t in 0..horizon {
            // Adversarial regime: alternating huge spikes and sinusoidally drifting scores!
            let score = if t % 7 == 0 {
                5.0
            } else {
                0.5 + 0.6 * ((t as f64) * 0.03).sin().abs()
            };
            aci.update(NonconformityScore::new(score).unwrap());
        }
        let err_rate = f64::from_bits(aci.empirical_miscoverage_rate().to_bits());
        let rate = f64::from_bits(gamma.to_bits());
        let theoretical_bound = (1.0 + rate) / (rate * (horizon as f64));
        assert!(
            (err_rate - f64::from_bits(alpha_target.to_bits())).abs() <= theoretical_bound + 1e-9,
            "ACI error rate {err_rate} drifted beyond Gibbs-Candes bound {theoretical_bound}"
        );
    }

    #[test]
    fn bocpd_detects_abrupt_regime_shift_within_10_ticks() {
        let mut rng = SplitMix64::new(0xB0C9_D001);
        let cal: Vec<NonconformityScore> = (0..50)
            .map(|_| NonconformityScore::new((1.0 + 0.1 * rng.std_normal()).max(0.0)).unwrap())
            .collect();
        let mut bocpd =
            BoundedBocpd::from_calibration(&cal, StepRate::new(0.02).unwrap(), 8).unwrap();

        // 40 nominal stationary ticks -> changepoint probability stays low.
        let mut max_nom_cp = 0.0_f64;
        for _ in 0..40 {
            let x = NonconformityScore::new((1.0 + 0.1 * rng.std_normal()).max(0.0)).unwrap();
            let cp = f64::from_bits(bocpd.update(x).to_bits());
            max_nom_cp = max_nom_cp.max(cp);
        }
        assert!(
            max_nom_cp < 0.35,
            "stationary stream should not trigger BOCPD (max_cp={max_nom_cp})"
        );

        // Abrupt +5 sigma regime shift -> detected within <= 10 ticks!
        let mut detected_at = None;
        for k in 1..=10usize {
            let x = NonconformityScore::new((3.5 + 0.1 * rng.std_normal()).max(0.0)).unwrap();
            let cp = f64::from_bits(bocpd.update(x).to_bits());
            if cp > 0.70 {
                detected_at = Some(k);
                break;
            }
        }
        assert!(
            detected_at.is_some(),
            "BOCPD must detect abrupt shift within 10 ticks"
        );
    }

    #[test]
    fn trust_decision_core_hysteresis_fail_closed_and_canonical_d0_card() {
        let band = hash_blob(b"band-trust-core");
        let cal: Vec<NonconformityScore> = (1..=40)
            .map(|i| NonconformityScore::new((i as f64) * 0.05).unwrap())
            .collect();
        let cfg = TrustCoreConfig {
            min_dwell_ticks: 3,
            ..TrustCoreConfig::default()
        };
        let mut core = TrustDecisionCore::new(band, &cal, cfg).unwrap();

        // 1. Nominal observations near calibration median (1.025) stay TrustPolicy with
        //    EvidenceClass::Estimated & NoClaim.
        let nom = NonconformityScore::new(1.0).unwrap();
        let res_nom = core.step(Some(nom), ep_addr(1), &[]);
        assert_eq!(res_nom.class(), EvidenceClass::Estimated);
        assert_eq!(res_nom.claim().reality(), &RealityScope::NoClaim);
        assert_eq!(res_nom.value().action, TrustAction::TrustPolicy);
        assert_eq!(res_nom.value().fail_closed_reason, FailClosedReason::None);

        // Canonical D0 JSON card has all three auth flags false and is bitwise deterministic.
        let json1 = res_nom.value().to_canonical_json().unwrap();
        let json2 = res_nom.value().to_canonical_json().unwrap();
        assert_eq!(json1.as_bytes(), json2.as_bytes());
        let text = std::str::from_utf8(json1.as_bytes()).unwrap();
        assert!(text.contains("\"execution_authorized\":false"));
        assert!(text.contains("\"hardware_safety_signoff\":false"));
        assert!(text.contains("\"sim_to_real_certified\":false"));
        assert!(text.contains("\"reality_scope\":\"no-claim\""));
        assert!(text.contains("\"schema\":\"frob.ground.trust_decision/1\""));

        // 2. Non-finite observation (`None`) immediately forces FallbackSafeStop!
        let res_nan = core.step(None, ep_addr(2), &[]);
        assert_eq!(res_nan.value().action, TrustAction::FallbackSafeStop);
        assert_eq!(
            res_nan.value().fail_closed_reason,
            FailClosedReason::NonFiniteObservation
        );

        // 3. Hysteresis holds stricter posture for `min_dwell_ticks - 1` calmer ticks before relaxing.
        let hold1 = core.step(Some(nom), ep_addr(3), &[]);
        assert_eq!(hold1.value().action, TrustAction::FallbackSafeStop);
        assert!(hold1.value().hysteresis_held);
        let hold2 = core.step(Some(nom), ep_addr(4), &[]);
        assert_eq!(hold2.value().action, TrustAction::FallbackSafeStop);
        assert!(hold2.value().hysteresis_held);
        let relax = core.step(Some(nom), ep_addr(5), &[]);
        assert_eq!(relax.value().action, TrustAction::TrustPolicy);
        assert!(!relax.value().hysteresis_held);

        // 4. Calibration expiry forces persistent FallbackSafeStop.
        core.mark_calibration_expired();
        let res_exp = core.step(Some(nom), ep_addr(6), &[]);
        assert_eq!(res_exp.value().action, TrustAction::FallbackSafeStop);
        assert_eq!(
            res_exp.value().fail_closed_reason,
            FailClosedReason::CalibrationExpired
        );

        // 5. Sustained gross shift escalates via RankDriftAlarm to FallbackSafeStop.
        let mut core_shift = TrustDecisionCore::new(band, &cal, cfg).unwrap();
        let mut saw_alarm_stop = false;
        for step in 1..=25u64 {
            let r = core_shift.step(
                Some(NonconformityScore::new(50.0).unwrap()),
                ep_addr(1000 + step),
                &[],
            );
            if r.value().fail_closed_reason == FailClosedReason::RankDriftAlarm {
                assert_eq!(r.value().action, TrustAction::FallbackSafeStop);
                saw_alarm_stop = true;
                break;
            }
        }
        assert!(
            saw_alarm_stop,
            "sustained gross shift must trip RankDriftAlarm"
        );
    }
}

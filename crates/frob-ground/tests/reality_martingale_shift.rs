#![forbid(unsafe_code)]

//! Owned integration & negative-control test suite for `RCB-17` (`frob-ground`):
//! Online Conformal Martingale exchangeability surveillance tripping `ShiftAbstainNoClaim`
//! (`reality: no-claim`) within `<= 20` episodes on a planted `+0.25` gravel shift while
//! staying calm under exchangeable calibration-like scores.

use frob_core::evidence::EvidenceClass;
use frob_ground::reality_crc::{ConformalMartingaleMonitor, RealityShiftVerdict};

#[test]
fn conformal_martingale_trips_within_20_episodes_on_gravel_shift_and_emits_no_claim() {
    // 50 calibration residuals uniformly spanning [0.00, 0.49]
    let cal: Vec<f64> = (0..50usize).map(|i| (i as f64) * 0.01).collect();

    // 1. Exchangeable stream: median-like scores stay ExchangeableCalibrated
    let mut calm_mon =
        ConformalMartingaleMonitor::new(&cal, 0.05, 0.35, 101).expect("calm monitor");
    for i in 0..20usize {
        let s = 0.02 + ((i * 7) % 45) as f64 * 0.01;
        let res = calm_mon.observe(s, &[]).expect("observe calm");
        assert_eq!(res.class(), EvidenceClass::Estimated);
        assert_eq!(
            res.value().verdict,
            RealityShiftVerdict::ExchangeableCalibrated
        );
    }
    assert!(calm_mon.tripped_at_episode().is_none());

    // 2. Planted +0.25 gravel shift (scores jump into [0.65, 0.85] >> calibration tail 0.49!)
    //    MUST trip within <= 20 episodes and emit `reality: no-claim`!
    let mut shift_mon =
        ConformalMartingaleMonitor::new(&cal, 0.05, 0.35, 202).expect("shift monitor");
    for i in 0..20usize {
        let shifted_score = 0.50 + 0.25 + ((i % 5) as f64) * 0.02;
        let res = shift_mon
            .observe(shifted_score, &[])
            .expect("observe shift");
        assert_eq!(res.class(), EvidenceClass::Estimated);
        if shift_mon.tripped_at_episode().is_some() {
            assert_eq!(
                res.value().verdict,
                RealityShiftVerdict::ShiftAbstainNoClaim
            );
            assert_eq!(res.value().reality_line, "no-claim");
        }
    }
    let trip = shift_mon
        .tripped_at_episode()
        .expect("planted +0.25 gravel shift MUST trip martingale within 20 episodes");
    assert!(
        trip <= 20,
        "martingale tripped too late at episode {trip} (> 20)"
    );
}

#[test]
fn conformal_martingale_trips_for_strict_alpha_below_1e12_and_rejects_underflowing_alpha() {
    let cal: Vec<f64> = (0..100usize).map(|i| (i as f64) * 0.01).collect();

    // Strict alpha = 1e-13 requires wealth >= 1e13; previous hard 1e12 cap prevented ever tripping.
    let mut strict =
        ConformalMartingaleMonitor::new(&cal, 1e-13, 0.35, 303).expect("strict monitor");
    for _ in 0..40 {
        strict.observe(2.0, &[]).expect("observe shifted");
    }
    assert!(
        strict.tripped_at_episode().is_some(),
        "strict alpha=1e-13 martingale must trip under persistent shift"
    );

    // Subnormal alpha whose reciprocal overflows f64 must be rejected at construction.
    assert!(ConformalMartingaleMonitor::new(&cal, 1e-320, 0.35, 404).is_none());
}

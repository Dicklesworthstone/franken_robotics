#![forbid(unsafe_code)]

//! Owned honesty & `reality: no-claim` enforcement test suite for `RCB-09` AC6/AC8 (`frob-ground`):
//! Verifies every `GroundResult<T>` carries `EvidenceClass::Estimated`, `NoAuthorization` flags
//! are statically single-inhabitant `False`, and uncalibrated / shifted reality evaluations emit
//! `reality: no-claim`.

use frob_core::auth::NoAuthorization;
use frob_core::evidence::{EvidenceClass, RealityScope};
use frob_ground::reality_crc::{ConformalMartingaleMonitor, RealityShiftVerdict};
use frob_ground::{GroundResult, OPEN_GROUND_5_DEFAULT_AUTHORITY};

#[test]
fn ground_enforces_estimated_class_no_claim_default_and_false_authorization() {
    assert_eq!(OPEN_GROUND_5_DEFAULT_AUTHORITY, "none");

    // Single-inhabitant NoAuthorization guarantees all three flags are statically false
    let auth = NoAuthorization::VALUE;
    assert!(!auth.execution_authorized.as_bool());
    assert!(!auth.hardware_safety_signoff.as_bool());
    assert!(!auth.sim_to_real_certified.as_bool());

    // Uncalibrated GroundResult defaults strictly to EvidenceClass::Estimated + RealityScope::NoClaim
    let res = GroundResult::estimated("uncalibrated-band", &[]);
    assert_eq!(res.class(), EvidenceClass::Estimated);
    assert_eq!(*res.claim().reality(), RealityScope::NoClaim);

    // Distribution shift forces immediate `reality: no-claim` abstention
    let cal: Vec<f64> = (0..40usize).map(|i| (i as f64) * 0.01).collect();
    let mut mon = ConformalMartingaleMonitor::new(&cal, 0.05, 0.3, 7).expect("mon");
    let mut abstained = false;
    for _ in 0..15 {
        let r = mon.observe(0.95, &[]).expect("obs");
        if r.value().verdict == RealityShiftVerdict::ShiftAbstainNoClaim {
            assert_eq!(r.value().reality_line, "no-claim");
            abstained = true;
            break;
        }
    }
    assert!(abstained, "shift must force reality: no-claim abstention");
}

#[test]
fn ground_operational_modules_emit_estimated_seals_datasets_bands_and_reality_lines() {
    use frob_core::id::hash_blob;
    use frob_core::qty::Ratio;
    use frob_ground::band::RealityBand;
    use frob_ground::dataset::admit_dataset_bytes;
    use frob_ground::reality::format_reality_line;
    use frob_ground::score::score_coverage;
    use frob_ground::seal::seal_calibration;
    use frob_ground::status::{CalibrationStatus, evaluate_calibration_status};

    let ds = admit_dataset_bytes("gravel-run-01", b"imu,enc,contact\n0,0,1\n", 12);
    assert_eq!(ds.class(), EvidenceClass::Estimated);
    assert_eq!(ds.value().episode_count, 12);

    let seal = seal_calibration(ds.value().content_digest, hash_blob(b"cart-60mm"));
    assert_eq!(seal.class(), EvidenceClass::Estimated);
    assert!(!seal.value().authorization.sim_to_real_certified.as_bool());

    let cov = score_coverage(11, 12);
    assert_eq!(cov.class(), EvidenceClass::Estimated);
    assert!(cov.value().empirical_coverage.value() > 0.9);

    let band = RealityBand::uncalibrated("gravel");
    assert!(!band.value().active);
    let st = evaluate_calibration_status(0, false);
    assert_eq!(*st.value(), CalibrationStatus::UncalibratedNoClaim);

    let cal: Vec<f64> = (0..25usize).map(|i| (i as f64) * 0.01).collect();
    let mut mon = ConformalMartingaleMonitor::new(&cal, 0.05, 0.3, 11).expect("mon");
    let mut saw_no_claim = false;
    for _ in 0..15 {
        let obs = mon.observe(0.99, &[]).expect("obs");
        let line = format_reality_line(obs.value());
        assert_eq!(line.class(), EvidenceClass::Estimated);
        if !line.value().calibrated {
            assert_eq!(line.value().line, "reality: no-claim");
            saw_no_claim = true;
            break;
        }
    }
    assert!(saw_no_claim);
    let cal_band = RealityBand::calibrated("tile", Ratio::new(0.04), 30);
    assert!(cal_band.value().active);
}

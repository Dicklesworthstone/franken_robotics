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

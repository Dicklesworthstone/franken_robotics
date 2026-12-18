#![forbid(unsafe_code)]

//! End-to-end writer (`frob-lemma`) -> independent std-only auditor (`frob-cert` / `frob-verify`)
//! -> doorway claim issuer (`frob-lemma::issue`) round-trip & tamper-rejection tests
//! (`RCB-07E`, `RCB-T07`, `GATE-LEMMA-04`).
//!
//! Lives strictly inside `frob-conformance` (`CERT_ALLOWED_DEPENDENTS`) so `frob-lemma`
//! never imports `frob-cert` (`cert.writer-links-reader`).

use frob_cert::{Verdict, audit_bytes_with_query, limits::COMPILED_LIMITS};
use frob_core::evidence::{DetClass, EvidenceClass, FlagSet, TierMeet};
use frob_core::proof::{OrderedPorts, PortId, Ratio};
use frob_lemma::bundle::mission::{
    FarkasBundleInput, FarkasContext, FarkasRhs, ForceAuthority, write_farkas_bundle,
};
use frob_lemma::issue::{
    AuditorAcceptAttestation, issue_certified_proof_claim, issue_proved_proof_claim,
};
use frob_mission::exact::{FarkasSearchOutcome, search_exact_farkas_1d};

#[test]
fn farkas_bundle_write_audit_accept_tamper_reject_and_doorway_issue_pass() {
    // 1. Construct a strictly infeasible 1D force-box equation:
    //    1 * f_0 = 50 N with 0 <= f_0 <= 20 N (exceeds capacity by 30 N).
    //    In inequality form: f_0 <= 20 and -f_0 <= -50.
    let a_col = [Ratio::new(1, 1).expect("1"), Ratio::new(-1, 1).expect("-1")];
    let b = [
        Ratio::new(20, 1).expect("20"),
        Ratio::new(-50, 1).expect("-50"),
    ];
    let rhs = Ratio::new(50, 1).expect("50");
    let cert_y = match search_exact_farkas_1d(&a_col, &b, 16) {
        FarkasSearchOutcome::Refuted(w) => {
            assert!(w.y_dot_b.numer() < 0);
            w.dual_y[0]
        }
        other => panic!("expected strict Farkas refutation, got {other:?}"),
    };
    assert!(cert_y.numer() > 0);
    // Negative control: tight 0-eval budget returns UnknownBudgetExhausted honestly
    assert!(matches!(
        search_exact_farkas_1d(&a_col, &b, 0),
        FarkasSearchOutcome::UnknownBudgetExhausted { .. }
    ));

    // 2. Serialize canonical frob.cert/1 bundle through independent writer frob-lemma
    let ports = OrderedPorts::new(vec![PortId::new("wheel.front_tread").expect("port")])
        .expect("ordered ports");
    let input = FarkasBundleInput {
        context: FarkasContext {
            model: "m:threshold-cart-underpowered".to_owned(),
            ports,
            authority: ForceAuthority::IndependentNormalForce,
            class: EvidenceClass::Certified,
        },
        matrix: vec![vec![Ratio::new(1, 1).expect("1")]],
        capacities_newton: vec![Ratio::new(20, 1).expect("20")],
        force_floors_newton: vec![Ratio::new(0, 1).expect("0")],
        multipliers: vec![cert_y],
        rhs: FarkasRhs::Fixed {
            rhs_newton: vec![rhs],
        },
    };
    let written = write_farkas_bundle(&input).expect("write_farkas_bundle");

    // 3. Independently verify with zero-dependency std-only frob-cert auditor
    let report = audit_bytes_with_query(
        &written.bundle_bytes,
        Some(&written.query_bytes),
        COMPILED_LIMITS,
        false,
    );
    assert_eq!(report.verdict, Verdict::Accept);
    assert_eq!(report.schema.as_deref(), Some("frob.cert/1"));
    assert_eq!(report.kind.as_deref(), Some("lp-farkas"));

    // 4. Mint audited Certified claim strictly via frob-lemma::issue doorway
    let att = AuditorAcceptAttestation {
        bundle_digest: written.bundle_digest,
        query_digest: written.query_digest,
        merkle_root: written.merkle_root,
        auditor_version: frob_cert::AUDITOR_VERSION.to_owned(),
        equations_reviewed: false,
    };
    let certified =
        issue_certified_proof_claim(&att, TierMeet::Static, DetClass::D0Exact, FlagSet::new());
    assert_eq!(certified.claim.class(), EvidenceClass::Certified);
    assert!(!certified.authorization.execution_authorized.as_bool());

    // Without equations_reviewed, Proved doorway must conservatively clamp to Certified
    let clamped =
        issue_proved_proof_claim(&att, TierMeet::Static, DetClass::D0Exact, FlagSet::new());
    assert_eq!(clamped.claim.class(), EvidenceClass::Certified);

    // 5. Negative control 1: flipping 1 byte inside written bundle bytes MUST be rejected
    let mut tampered = written.bundle_bytes.clone();
    let mid = tampered.len() / 2;
    tampered[mid] ^= 0x01;
    let bad_report = audit_bytes_with_query(
        &tampered,
        Some(&written.query_bytes),
        COMPILED_LIMITS,
        false,
    );
    assert!(bad_report.verdict.is_reject());

    // 6. Negative control 2: forged infeasibility bundle on a FEASIBLE system (rhs = 10 <= 20)
    //    MUST be rejected by zero-dep frob-cert!
    let mut forged_input = input;
    forged_input.rhs = FarkasRhs::Fixed {
        rhs_newton: vec![Ratio::new(10, 1).expect("10")],
    };
    let forged = write_farkas_bundle(&forged_input).expect("writer emits candidate");
    let forged_report = audit_bytes_with_query(
        &forged.bundle_bytes,
        Some(&forged.query_bytes),
        COMPILED_LIMITS,
        false,
    );
    assert!(
        forged_report.verdict.is_reject(),
        "forged refutation on feasible system must be rejected, got {:?}",
        forged_report.verdict
    );
}

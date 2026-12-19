//! One gate row per group, law and scalar. Focused tests cover all
//! boundaries plus random inputs even when the complete run is deferred.

use super::*;
use frob_lie::testkit::{
    Boundary, Case, FULL_CASES, Group, LawId, LawReport, LawSpec, MutationId, RefusalKind, Scalar,
    boundaries, run_law, with_mutation,
};
use std::io::Write as _;

const LAWS: [LawId; 8] = [
    LawId::GroupAxioms,
    LawId::Retraction,
    LawId::RoundTrip,
    LawId::Adjoint,
    LawId::CoadjointPair,
    LawId::Pairing,
    LawId::FreeBody,
    LawId::Jacobians,
];
type Body = fn(Case) -> operations::Verdict;
const GROUPS: [(Group, Body); 7] = [
    (Group::Se2, operations::se2),
    (Group::Extended(2), operations::extended::<2>),
    (Group::Extended(3), operations::extended::<3>),
    (Group::Extended(4), operations::extended::<4>),
    (Group::Extended(6), operations::extended::<6>),
    (Group::Product, operations::product),
    (Group::DynProduct, operations::dynamic),
];

fn cuts(group: Group) -> &'static [(Boundary, RefusalKind)] {
    use Boundary::*;
    use RefusalKind::ChartCut as Cut;
    match group {
        Group::Se2 => &[(PlanarCut, Cut), (PlanarBefore, Cut), (PlanarAfter, Cut)],
        _ => &[
            (HalfTurn(0), Cut),
            (HalfTurn(1), Cut),
            (HalfTurn(2), Cut),
            (DiagonalHalfTurn, Cut),
            (ZeroTie(0, false), Cut),
            (ZeroTie(0, true), Cut),
            (ZeroTie(1, false), Cut),
            (ZeroTie(1, true), Cut),
            (ZeroTie(2, false), Cut),
            (ZeroTie(2, true), Cut),
            (NearPi(30, false), Cut),
            (NearPi(30, true), Cut),
        ],
    }
}

fn measure(group: Group, law: LawId, scalar: Scalar, body: Body, full: bool) -> LawReport {
    let mut spec = LawSpec::new(law, group, scalar);
    if full {
        spec.threads = 8;
        spec = spec.configured().expect("Marrow lane");
    } else {
        spec.cases = 256;
    }
    if law == LawId::RoundTrip {
        let declared = cuts(group);
        let count = declared
            .iter()
            .take_while(|(b, _)| boundaries(group).take(spec.cases as usize).any(|v| v == *b))
            .count();
        spec.expected_refusals = &declared[..count];
    }
    let report = run_law(spec, body).unwrap();
    if full || !report.passed() {
        let line = report
            .line(
                option_env!("FROB_GIT_REV").unwrap_or("unlabelled"),
                option_env!("RUSTUP_TOOLCHAIN").unwrap_or("unlabelled"),
            )
            .unwrap();
        writeln!(std::io::stdout().lock(), "marrow_pose {line}").expect("write law receipt");
    }
    report
}

fn family(select: impl Fn(Group) -> bool, full: bool) {
    let mut failures = Vec::new();
    for (g, body) in GROUPS {
        if !select(g) {
            continue;
        }
        for law in LAWS {
            let report = measure(g, law, Scalar::F64, body, full);
            if !report.passed() {
                failures.push((g, law, report.first_failure));
            }
        }
        for law in [LawId::GroupAxioms, LawId::Retraction] {
            let report = measure(g, law, Scalar::F32, oracle::single, full);
            if !report.passed() {
                failures.push((g, law, report.first_failure));
            }
        }
    }
    assert!(failures.is_empty(), "Marrow discrepancies {failures:?}");
}

#[test]
fn se2_laws_all() {
    family(|g| g == Group::Se2, false);
}
#[test]
fn extended_pose_laws_all() {
    family(|g| matches!(g, Group::Extended(_)), false);
}
#[test]
fn product_laws_all() {
    family(|g| matches!(g, Group::Product | Group::DynProduct), false);
}
#[test]
fn extended_pose_n1_matches_se3() {
    assert!(
        measure(
            Group::Extended(1),
            LawId::GroupAxioms,
            Scalar::F64,
            operations::host,
            false
        )
        .passed()
    );
}

#[test]
#[ignore = "E0 full replay via marrow_laws.sh --milestone m1 --groups se2"]
fn pose_campaign_se2() {
    family(|g| g == Group::Se2, true);
}

#[test]
#[ignore = "E0 full replay via marrow_laws.sh --milestone m1 --groups se23"]
fn pose_campaign_se23() {
    let report = measure(
        Group::Extended(1),
        LawId::GroupAxioms,
        Scalar::F64,
        operations::host,
        true,
    );
    assert!(report.passed());
    assert_eq!(report.partial(), report.cases < FULL_CASES);
    family(|g| g == Group::Extended(2), true);
}

#[test]
#[ignore = "E0 full replay via marrow_laws.sh --milestone m1 --groups sek3"]
fn pose_campaign_sek3() {
    family(|g| matches!(g, Group::Extended(3 | 4 | 6)), true);
}

#[test]
#[ignore = "E0 full replay via marrow_laws.sh --milestone m1 --groups product"]
fn pose_campaign_product() {
    family(|g| matches!(g, Group::Product | Group::DynProduct), true);
}

#[test]
fn se2_dexp_planted_sign_is_caught() {
    let mut spec = LawSpec::new(LawId::Jacobians, Group::Se2, Scalar::F64);
    spec.cases = 64;
    let clean = run_law(spec, operations::se2).unwrap();
    assert!(clean.passed());
    let index = with_mutation(MutationId::Se2AdSign, |ops| {
        let result = run_law(LawSpec { ops, ..spec }, operations::se2).unwrap();
        let (i, failure) = result.first_failure.expect("planted sign must be detected");
        assert!(matches!(
            failure,
            frob_lie::testkit::Failure::Discrepancy(_)
        ));
        assert!((i as usize) < boundaries(Group::Se2).count());
        i
    });
    assert!(run_law(spec, operations::se2).unwrap().passed());
    writeln!(
        std::io::stdout().lock(),
        "marrow_se2_control law=246 first={index}"
    )
    .expect("control receipt");
}

#[test]
fn se2_pure_translation_body_column_is_a_second_catcher() {
    let x = Se2Tangent::new(0., [2., -4.]);
    // At ω=0, X²=0 and dexp(0,v) e_ω = (1,J v/2).
    let y = Se2Tangent::new(1., [0.; 2]);
    let expected = Se2Tangent::new(1., [2., 1.]);
    assert_eq!(Se2::dexp(x).unwrap().apply_to(y), expected);
    with_mutation(MutationId::Se2AdSign, |ops| {
        let mutant = Se2::dexp_with_ops(x, ops).unwrap().apply_to(y);
        assert_eq!(mutant.linear, [-2., -1.]);
        assert_ne!(mutant, expected);
    });
    writeln!(
        std::io::stdout().lock(),
        "marrow_se2_translation original=2,1 mutant=-2,-1"
    )
    .expect("independent pure-translation control receipt");
}

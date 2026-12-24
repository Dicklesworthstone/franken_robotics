#![deny(unsafe_code)]

//! Appendix D.9 law tests, known answers, and negative controls (`N12-49`).
//!
//! Covers all 14 rows of `registries/compendium/d9.toml`:
//! - The 5 thesis-backed rows exercise `frob_conformance::thesis::*` directly (no
//!   duplicate implementation in `compendium::d9`).
//! - The 9 remaining rows exercise `frob_conformance::compendium::d9::*`.
//!
//! Includes all 17 named unit tests from `N12-49`'s test plan plus 14 dedicated
//! `d9_nc_*` negative control tests (one per row). Every test emits a
//! `frob.testevidence/1` record when `FROB_TEST_EVIDENCE_DIR` is set so
//! `scripts/e2e/compendium_laws.sh` logs one `assert` line per row and control.

use std::cmp::Ordering;

use frob_conformance::compendium::d9::{
    D9Error, EstimandLabel, FieldStorageKind, MissionOutcome, RateArmInput, RunRegime,
    ThroughputCell, ThroughputUnit, bucket_bounds, bucket_breakeven, bucket_caps,
    check_population_claim_suite_size, check_tenfold_estimand_label, compare_rmt_and_rate_ratios,
    format_throughput_row, mean_dropping_unresolved, mixing_ratio, narrow_band_scene_memory,
    padding_overhead, rate_ratio, recovery_ratio, restricted_mean_time,
    restricted_mean_time_and_ratio, scene_memory, smallest_suite_for_population_claim,
    units_of_throughput, verify_dense_scene_memory_quote,
};
use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::thesis::{
    Lever, Speedup, check_speed_claim, completion_cap, compose, compute_per_decision,
    format_decimal_rounded, general_bound, q_int, q_ratio, residual_ceiling, step_share_ceiling,
    turn_cap,
};
use frob_core::testkit::evidence::{
    EvidenceKind, EvidenceRecord, EvidenceStatus, emit_if_configured,
};

fn emit_law(
    test_name: &str,
    row_name: &str,
    oracle: &str,
    passed: bool,
    observed: String,
    expected: String,
    unit: Option<&str>,
) {
    let mut rec = EvidenceRecord::new(
        EvidenceKind::Law,
        format!("D.9:{row_name}"),
        if passed {
            EvidenceStatus::Pass
        } else {
            EvidenceStatus::Fail
        },
    );
    rec.crate_name = "frob-conformance".to_owned();
    rec.test_name = test_name.to_owned();
    rec.site = Some(oracle.to_owned());
    rec.observed = Some(observed);
    rec.expected = Some(expected);
    rec.unit = unit.map(str::to_owned);
    rec.determinism = Some("D0".to_owned());
    emit_if_configured(&rec);
}

fn emit_nc(
    test_name: &str,
    row_name: &str,
    oracle: &str,
    caught: bool,
    observed: String,
    expected: String,
    unit: Option<&str>,
) {
    let mut rec = EvidenceRecord::new(
        EvidenceKind::Nc,
        format!("D.9:{row_name}"),
        if caught {
            EvidenceStatus::Caught
        } else {
            EvidenceStatus::Missed
        },
    );
    rec.crate_name = "frob-conformance".to_owned();
    rec.test_name = test_name.to_owned();
    rec.site = Some(oracle.to_owned());
    rec.observed = Some(observed);
    rec.expected = Some(expected);
    rec.unit = unit.map(str::to_owned);
    rec.determinism = Some("D0".to_owned());
    emit_if_configured(&rec);
}

fn qr(num: i64, den: i64) -> frob_conformance::thesis::Q {
    q_ratio(num, den).expect("valid rational")
}

// ============================================================================
// Row 1: Restricted mean time and the ratio
// ============================================================================

#[test]
fn d9_rmt_example_30() {
    let outcomes = vec![
        MissionOutcome::Resolved(ri(10)),
        MissionOutcome::Resolved(ri(20)),
        MissionOutcome::Unresolved,
    ];
    let h = ri(60);
    let arm = restricted_mean_time(&outcomes, &h, RunRegime::Warm).expect("valid RMT");

    assert_eq!(arm.rmt, ri(30));
    assert_eq!(arm.deadline, h);
    assert_eq!(arm.outcomes, outcomes);
    assert_eq!(arm.unresolved_count, 1);
    assert_eq!(arm.total_count, 3);
    assert!(arm.rmt <= arm.deadline, "law: RMT <= H");

    // Law: R is invariant under a common positive rescaling of times and H.
    let rival = vec![
        MissionOutcome::Resolved(ri(45)),
        MissionOutcome::Unresolved,
        MissionOutcome::Resolved(ri(55)),
    ];
    let base_ratio =
        restricted_mean_time_and_ratio(&rival, RunRegime::Warm, &outcomes, RunRegime::Warm, &h)
            .expect("base ratio");

    let scale = r(7, 3);
    let scaled_h = &h * &scale;
    let scale_slice = |xs: &[MissionOutcome]| -> Vec<MissionOutcome> {
        xs.iter()
            .map(|m| match m {
                MissionOutcome::Resolved(t) => MissionOutcome::Resolved(t * &scale),
                MissionOutcome::Unresolved => MissionOutcome::Unresolved,
            })
            .collect()
    };
    let scaled_ratio = restricted_mean_time_and_ratio(
        &scale_slice(&rival),
        RunRegime::Warm,
        &scale_slice(&outcomes),
        RunRegime::Warm,
        &scaled_h,
    )
    .expect("scaled ratio");

    assert_eq!(base_ratio.ratio, scaled_ratio.ratio);
    assert_eq!(base_ratio.ratio, r(160, 90));

    // Cold and warm runs are separate results and cannot be mixed.
    let mismatch =
        restricted_mean_time_and_ratio(&rival, RunRegime::Cold, &outcomes, RunRegime::Warm, &h);
    assert!(matches!(mismatch, Err(D9Error::RegimeMismatch { .. })));

    emit_law(
        "d9_rmt_example_30",
        "Restricted mean time and the ratio",
        "frob_conformance::compendium::d9::restricted_mean_time_and_ratio",
        true,
        format!("rmt={}, ratio={}", arm.rmt, base_ratio.ratio),
        "rmt=30, ratio=16/9".to_owned(),
        Some("s"),
    );
}

#[test]
fn d9_unresolved_costs_h() {
    let h = ri(60);
    // An unresolved mission and a resolved mission exceeding H both cost exactly H.
    let with_unresolved = vec![MissionOutcome::Resolved(ri(12)), MissionOutcome::Unresolved];
    let with_over_deadline = vec![
        MissionOutcome::Resolved(ri(12)),
        MissionOutcome::Resolved(ri(95)),
    ];
    let r1 = restricted_mean_time(&with_unresolved, &h, RunRegime::Cold).expect("r1");
    let r2 = restricted_mean_time(&with_over_deadline, &h, RunRegime::Cold).expect("r2");

    assert_eq!(r1.rmt, ri(36));
    assert_eq!(r2.rmt, ri(36));
    assert_eq!(r1.unresolved_count, 1);
    assert_eq!(r2.unresolved_count, 1);
    assert!(r1.rmt <= h);

    // Every-unresolved arm achieves the upper bound RMT == H.
    let all_unresolved = vec![MissionOutcome::Unresolved; 4];
    let r_max = restricted_mean_time(&all_unresolved, &h, RunRegime::Cold).expect("r_max");
    assert_eq!(r_max.rmt, h);

    emit_law(
        "d9_unresolved_costs_h",
        "Restricted mean time and the ratio",
        "frob_conformance::compendium::d9::restricted_mean_time_and_ratio",
        true,
        format!("rmt={}, all_unresolved={}", r1.rmt, r_max.rmt),
        "rmt=36, all_unresolved=60".to_owned(),
        Some("s"),
    );
}

#[test]
fn d9_nc_rmt_drops_unresolved() {
    let outcomes = vec![
        MissionOutcome::Resolved(ri(10)),
        MissionOutcome::Resolved(ri(20)),
        MissionOutcome::Unresolved,
    ];
    let h = ri(60);
    let true_rmt = restricted_mean_time(&outcomes, &h, RunRegime::Warm)
        .expect("true RMT")
        .rmt;
    let dropped_mean = mean_dropping_unresolved(&outcomes, &h).expect("dropped mean");

    // Dropping the unresolved mission fabricates 15 instead of 30 (2x false speedup).
    assert_eq!(true_rmt, ri(30));
    assert_eq!(dropped_mean, ri(15));
    let caught = dropped_mean != true_rmt && dropped_mean < true_rmt;
    assert!(caught, "dropping unresolved missions must diverge from RMT");

    emit_nc(
        "d9_nc_rmt_drops_unresolved",
        "Restricted mean time and the ratio",
        "frob_conformance::compendium::d9::restricted_mean_time_and_ratio",
        caught,
        format!("dropped_mean={dropped_mean}"),
        format!("true_rmt={true_rmt}"),
        Some("s"),
    );
}

// ============================================================================
// Row 2: Completion cap (frob_conformance::thesis::completion_cap)
// ============================================================================

#[test]
fn d9_completion_cap() {
    // KA: q = 1/8 caps R at 8, so a ten-fold claim is unreachable.
    let cap_eighth = completion_cap(&qr(1, 8)).expect("completion cap at q=1/8");
    assert_eq!(cap_eighth, q_int(8));
    assert!(cap_eighth < q_int(10));

    // Exhaustive check on small finite samples (n = 1..=5, all binary unresolved masks with k >= 1):
    // for any rival times <= H and any candidate resolved times >= 0, R = RMT_rival / RMT_cand <= 1/q.
    let h = ri(100);
    let mut checked_samples = 0usize;
    for n in 1usize..=5 {
        for mask in 1usize..(1usize << n) {
            let mut cand = Vec::with_capacity(n);
            let mut k = 0i64;
            for bit in 0..n {
                if ((mask >> bit) & 1) == 1 {
                    cand.push(MissionOutcome::Unresolved);
                    k += 1;
                } else {
                    // Best possible resolved time (t = 0) gives tightest RMT_cand = q*H.
                    cand.push(MissionOutcome::Resolved(Rat::zero()));
                }
            }
            // Worst possible rival (all unresolved => RMT_rival = H) maximizes R.
            let rival = vec![MissionOutcome::Unresolved; n];
            let report =
                restricted_mean_time_and_ratio(&rival, RunRegime::Warm, &cand, RunRegime::Warm, &h)
                    .expect("valid sample");
            let cap_thesis = completion_cap(&qr(k, n as i64)).expect("cap");
            let cap_rat = r(n as i64, k);
            assert_eq!(cap_thesis, qr(n as i64, k));
            assert!(
                report.ratio <= cap_rat,
                "n={n}, k={k}: ratio {} exceeded 1/q = {cap_rat}",
                report.ratio
            );
            // Worst-case rival + zero-time resolved candidate attains the exact cap 1/q.
            assert_eq!(report.ratio, cap_rat);
            checked_samples += 1;
        }
    }
    assert_eq!(checked_samples, 1 + 3 + 7 + 15 + 31);

    emit_law(
        "d9_completion_cap",
        "Completion cap",
        "frob_conformance::thesis::completion_cap",
        true,
        format!("q=1/8 -> cap={cap_eighth}, exhaustive_samples={checked_samples}"),
        "cap=8, all 57 finite samples <= 1/q".to_owned(),
        Some("ratio"),
    );
}

#[test]
fn d9_nc_completion_cap_exceeded() {
    let cap = completion_cap(&qr(1, 8)).expect("cap at q=1/8");
    let refusal = check_speed_claim(&q_int(10), &cap);
    let caught = refusal.is_err();
    assert!(caught, "claimed R=10 above 1/q=8 must be refused");

    emit_nc(
        "d9_nc_completion_cap_exceeded",
        "Completion cap",
        "frob_conformance::thesis::completion_cap",
        caught,
        format!("{refusal:?}"),
        "Err(thesis.claim-exceeds-ceiling)".to_owned(),
        Some("ratio"),
    );
}

// ============================================================================
// Row 3: Rate ratio
// ============================================================================

#[test]
fn d9_rate_ratio_differs_from_rmt_ratio() {
    // 25-mission case matching the ten-fold chapter:
    // H = 500; rival resolves all 25 at t = 250 (makespan = 6250, RMT = 250);
    // candidate resolves 24 at t = 5 and misses 1 (makespan = 620, RMT = 124/5 = 24.8).
    // R_rmt = 250 / (124/5) = 625/62 ≈ 10.081 (>= 10),
    // R_rate = (24/620) / (25/6250) = 300/31 ≈ 9.677 (< 10).
    let h = ri(500);
    let rival_outcomes = vec![MissionOutcome::Resolved(ri(250)); 25];
    let mut cand_outcomes = vec![MissionOutcome::Resolved(ri(5)); 24];
    cand_outcomes.push(MissionOutcome::Unresolved);

    let both = compare_rmt_and_rate_ratios(&rival_outcomes, &cand_outcomes, &h, RunRegime::Warm)
        .expect("dual estimand comparison");

    assert_eq!(
        both.restricted_mean_time_ratio.estimand,
        EstimandLabel::RestrictedMeanTimeRatio
    );
    assert_eq!(both.rate_ratio.estimand, EstimandLabel::RateRatio);
    assert_eq!(both.restricted_mean_time_ratio.ratio, r(625, 62));
    assert_eq!(both.rate_ratio.rate_ratio, r(300, 31));
    assert_ne!(
        both.restricted_mean_time_ratio.ratio,
        both.rate_ratio.rate_ratio
    );
    // Check 3-decimal rounding matches the chapter values 10.081 and 9.677 exactly.
    assert_eq!(format_decimal_rounded(&qr(625, 62), 3), "10.081");
    assert_eq!(format_decimal_rounded(&qr(300, 31), 3), "9.677");

    // Standalone `rate_ratio` oracle returns inputs and exact value.
    let direct = rate_ratio(
        RateArmInput {
            accepted: 25,
            makespan: ri(6250),
        },
        RateArmInput {
            accepted: 24,
            makespan: ri(620),
        },
    )
    .expect("direct rate_ratio");
    assert_eq!(direct.rate_ratio, r(300, 31));
    assert_eq!(direct.rival.accepted, 25);
    assert_eq!(direct.candidate.accepted, 24);
    assert_eq!(direct.rival.makespan, ri(6250));
    assert_eq!(direct.candidate.makespan, ri(620));

    emit_law(
        "d9_rate_ratio_differs_from_rmt_ratio",
        "Rate ratio",
        "frob_conformance::compendium::d9::rate_ratio",
        true,
        format!(
            "R_rmt={} (10.081), R_rate={} (9.677)",
            both.restricted_mean_time_ratio.ratio, both.rate_ratio.rate_ratio
        ),
        "R_rmt=625/62 (10.081), R_rate=300/31 (9.677)".to_owned(),
        Some("ratio"),
    );
}

#[test]
fn d9_nc_rate_ratio_as_rmt() {
    let rate_rep = rate_ratio(
        RateArmInput {
            accepted: 25,
            makespan: ri(6250),
        },
        RateArmInput {
            accepted: 24,
            makespan: ri(620),
        },
    )
    .expect("rate ratio");
    // Reporting the rate ratio under the ten-fold / restricted-time name must be refused.
    let res = check_tenfold_estimand_label(rate_rep.estimand);
    let caught = matches!(
        res,
        Err(D9Error::WrongEstimandForTenfold {
            claimed: EstimandLabel::RateRatio
        })
    );
    assert!(caught, "rate ratio reported under RMT name must fail");
    assert!(check_tenfold_estimand_label(EstimandLabel::RestrictedMeanTimeRatio).is_ok());

    emit_nc(
        "d9_nc_rate_ratio_as_rmt",
        "Rate ratio",
        "frob_conformance::compendium::d9::rate_ratio",
        caught,
        format!("{res:?}"),
        "Err(WrongEstimandForTenfold { claimed: RateRatio })".to_owned(),
        None,
    );
}

// ============================================================================
// Row 4: Smallest suite for a population claim
// ============================================================================

#[test]
fn d9_suite_sizes_32_46_49() {
    let base = r(10, 11);
    let cases = [
        (r(1, 20), 32u32, "0.05"),
        (r(1, 80), 46u32, "0.0125"),
        (r(1, 100), 49u32, "0.01"),
    ];

    for (alpha, expected_n, label) in cases {
        let rep = smallest_suite_for_population_claim(&alpha).expect("suite size");
        assert_eq!(rep.alpha, alpha);
        assert_eq!(rep.min_families, expected_n, "alpha={label}");
        let exact_n = base.powu(expected_n);
        let exact_prev = base.powu(expected_n - 1);
        assert_eq!(rep.power_at_min, exact_n);
        assert_eq!(rep.power_at_prev.as_ref(), Some(&exact_prev));
        assert!(exact_prev > alpha, "(10/11)^({}) > {label}", expected_n - 1);
        assert!(exact_n <= alpha, "(10/11)^({expected_n}) <= {label}");
    }

    emit_law(
        "d9_suite_sizes_32_46_49",
        "Smallest suite for a population claim",
        "frob_conformance::compendium::d9::smallest_suite_for_population_claim",
        true,
        "alpha=0.05->32, alpha=0.0125->46, alpha=0.01->49".to_owned(),
        "32, 46, 49 (exact integer powers of 10/11)".to_owned(),
        Some("families"),
    );
}

#[test]
fn d9_nc_population_claim_24_families() {
    let alpha = r(1, 20); // 0.05
    let res = check_population_claim_suite_size(24, &alpha);
    let caught = matches!(
        res,
        Err(D9Error::InsufficientSuiteForPopulationClaim {
            n_families: 24,
            min_families: 32,
            ..
        })
    );
    assert!(
        caught,
        "population claim on 24 families at alpha=0.05 must be refused"
    );
    assert!(check_population_claim_suite_size(32, &alpha).is_ok());

    emit_nc(
        "d9_nc_population_claim_24_families",
        "Smallest suite for a population claim",
        "frob_conformance::compendium::d9::smallest_suite_for_population_claim",
        caught,
        format!("{res:?}"),
        "Err(InsufficientSuiteForPopulationClaim { n_families: 24, min_families: 32 })".to_owned(),
        Some("families"),
    );
}

// ============================================================================
// Row 5: Recovery ratio
// ============================================================================

#[test]
fn d9_recovery_ratio_log_scale() {
    let share = |b: i64, w: i64, f: i64, p: u32, q: u32| {
        recovery_ratio(&ri(b), &ri(w), &ri(f))
            .expect("F beats B")
            .cmp_share(p, q)
            .expect("share in (0, 1]")
    };

    // Exact equality: B/F = 2^5 and B/W = 2^4 give r = 4/5.
    assert_eq!(share(32, 2, 1, 4, 5), Ordering::Equal);
    // T_F = 0.10*T_B: r_T >= 0.8 iff T_W <= 10^(-4/5)*T_B = 0.1584...*T_B.
    assert_eq!(share(10_000, 1_584, 1_000, 4, 5), Ordering::Greater);
    assert_eq!(share(10_000, 1_585, 1_000, 4, 5), Ordering::Less);
    // The scale of the measure drops out.
    assert_eq!(share(50_000, 7_920, 5_000, 4, 5), Ordering::Greater);
    assert_eq!(share(50_000, 7_925, 5_000, 4, 5), Ordering::Less);

    // F is 50 times faster than B and 10 times faster than W: under half of the gain is recovered.
    // The linear share (B - W)/(B - F), used before, is 40/49 here and called this a tie.
    assert_eq!(share(1_000, 200, 20, 1, 2), Ordering::Less);
    assert!(r(1_000 - 200, 1_000 - 20) > r(4, 5));
    // The end points: W = B recovers nothing, W = F everything, W faster than F more than everything.
    assert_eq!(share(100, 100, 10, 1, 100), Ordering::Less);
    assert_eq!(share(100, 10, 10, 1, 1), Ordering::Equal);
    assert_eq!(share(100, 8, 10, 1, 1), Ordering::Greater);
    // Measures of zero, as for an arm that uses no GPU.
    assert_eq!(share(50, 0, 5, 4, 5), Ordering::Greater);
    assert_eq!(share(50, 5, 0, 1, 2), Ordering::Less);

    // Recovering 0.8 of the gain and being ten times slower than F need B/F >= 10^5.
    assert_eq!(share(99_999, 10, 1, 4, 5), Ordering::Less);
    assert_eq!(share(100_000, 10, 1, 4, 5), Ordering::Equal);

    let rep = recovery_ratio(&ri(32), &ri(2), &ri(1)).expect("valid");
    assert!(rep.cmp_share(0, 5).is_err() && rep.cmp_share(6, 5).is_err());

    emit_law(
        "d9_recovery_ratio_log_scale",
        "Recovery ratio",
        "frob_conformance::compendium::d9::recovery_ratio",
        true,
        "r(32,2,1)=4/5; r(10000,1584,1000)>4/5>r(10000,1585,1000)".to_owned(),
        "r_T=4/5 at B/F=2^5, B/W=2^4; threshold 10^(-4/5)*T_B".to_owned(),
        None,
    );
}

#[test]
fn d9_nc_recovery_ratio_non_beating() {
    let eq_err = recovery_ratio(&ri(100), &ri(50), &ri(100));
    let worse_err = recovery_ratio(&ri(100), &ri(50), &ri(120));
    let caught = matches!(eq_err, Err(D9Error::SystemDoesNotBeatBaseline { .. }))
        && matches!(worse_err, Err(D9Error::SystemDoesNotBeatBaseline { .. }));
    assert!(caught, "T_F >= T_B must be refused as undefined");

    emit_nc(
        "d9_nc_recovery_ratio_non_beating",
        "Recovery ratio",
        "frob_conformance::compendium::d9::recovery_ratio",
        caught,
        format!("eq={eq_err:?}, worse={worse_err:?}"),
        "Err(SystemDoesNotBeatBaseline) for both T_F == T_B and T_F > T_B".to_owned(),
        None,
    );
}

// ============================================================================
// Row 6: General speed-up bound (frob_conformance::thesis::general_bound)
// ============================================================================

#[test]
fn d9_speedup_bound_values_and_limits() {
    // KA: f = 0.5, r = 10, h = 0 => 1/0.55 = 20/11 ≈ 1.818; r -> inf => 2.
    let res_fin = general_bound(&qr(1, 2), &Speedup::Finite(q_int(10)), &q_int(0))
        .expect("finite general bound");
    assert_eq!(res_fin.ceiling, qr(20, 11));
    assert_eq!(format_decimal_rounded(&res_fin.ceiling, 3), "1.818");
    assert_eq!(res_fin.unremovable, qr(1, 2));
    assert!(res_fin.tenfold_unreachable_in_this_stage);

    let res_inf =
        general_bound(&qr(1, 2), &Speedup::Infinite, &q_int(0)).expect("infinite r limit");
    assert_eq!(res_inf.ceiling, q_int(2));
    assert!(res_fin.ceiling < res_inf.ceiling);

    // Law: monotone increasing in f and r, decreasing in h.
    let f_lo = general_bound(&qr(2, 5), &Speedup::Finite(q_int(5)), &qr(1, 20)).expect("f_lo");
    let f_hi = general_bound(&qr(4, 5), &Speedup::Finite(q_int(5)), &qr(1, 20)).expect("f_hi");
    assert!(f_hi.ceiling > f_lo.ceiling, "monotone increasing in f");

    let r_lo = general_bound(&qr(4, 5), &Speedup::Finite(q_int(2)), &qr(1, 20)).expect("r_lo");
    let r_hi = general_bound(&qr(4, 5), &Speedup::Finite(q_int(20)), &qr(1, 20)).expect("r_hi");
    assert!(r_hi.ceiling > r_lo.ceiling, "monotone increasing in r");

    let h_lo = general_bound(&qr(4, 5), &Speedup::Finite(q_int(10)), &q_int(0)).expect("h_lo");
    let h_hi = general_bound(&qr(4, 5), &Speedup::Finite(q_int(10)), &qr(1, 10)).expect("h_hi");
    assert!(h_hi.ceiling < h_lo.ceiling, "monotone decreasing in h");

    // At an unremovable share of exactly 1/10 the ceiling reaches 10 only for an infinite r.
    for finite in [10, 40, 1_000_000] {
        let edge = general_bound(&qr(23, 25), &Speedup::Finite(q_int(finite)), &qr(1, 50))
            .expect("u = 1/10, finite r");
        assert_eq!(edge.unremovable, qr(1, 10));
        assert!(edge.ceiling < q_int(10));
        assert!(
            edge.tenfold_unreachable_in_this_stage,
            "r = {finite} stays below ten at u = 1/10"
        );
    }
    let edge_inf = general_bound(&qr(23, 25), &Speedup::Infinite, &qr(1, 50)).expect("u = 1/10");
    assert_eq!(edge_inf.ceiling, q_int(10));
    assert!(!edge_inf.tenfold_unreachable_in_this_stage);

    emit_law(
        "d9_speedup_bound_values_and_limits",
        "General speed-up bound",
        "frob_conformance::thesis::general_bound",
        true,
        format!("r=10 -> {}, r=inf -> {}", res_fin.ceiling, res_inf.ceiling),
        "20/11 (1.818), 2, monotone in (f,r,-h)".to_owned(),
        Some("ratio"),
    );
}

#[test]
fn d9_pilot_ceiling_1_46() {
    // Pilot run: total 842.8 us, untouched residual 575.7 us => ceiling 8428/5757 ≈ 1.464.
    let total = qr(8428, 10);
    let untouched = qr(5757, 10);
    let pilot_cap = residual_ceiling(&total, &untouched).expect("pilot residual ceiling");
    assert_eq!(pilot_cap, qr(8428, 5757));
    assert_eq!(format_decimal_rounded(&pilot_cap, 2), "1.46");

    // Cross-check with general_bound at f = (8428 - 5757) / 8428, r = Infinite, h = 0.
    let f_improved = qr(8428 - 5757, 8428);
    let gb =
        general_bound(&f_improved, &Speedup::Infinite, &q_int(0)).expect("pilot general_bound");
    assert_eq!(gb.ceiling, pilot_cap);
    assert!(gb.tenfold_unreachable_in_this_stage);

    // Warm (1.345x) and cold (1.088x) observations sit below 1.464x, while 10x is refused.
    assert!(check_speed_claim(&qr(1345, 1000), &pilot_cap).is_ok());
    assert!(check_speed_claim(&qr(1088, 1000), &pilot_cap).is_ok());
    assert!(check_speed_claim(&q_int(10), &pilot_cap).is_err());

    emit_law(
        "d9_pilot_ceiling_1_46",
        "General speed-up bound",
        "frob_conformance::thesis::general_bound",
        true,
        format!(
            "pilot_ceiling={} ({})",
            pilot_cap,
            format_decimal_rounded(&pilot_cap, 2)
        ),
        "8428/5757 (1.46)".to_owned(),
        Some("ratio"),
    );
}

#[test]
fn d9_nc_overlapping_partial_speedups() {
    // Multiplying a pruning ratio by a speedup measured on work already removed must be refused.
    let levers = vec![
        Lever {
            name: "cheap_pruning".to_owned(),
            fraction_of_remaining: qr(1, 2),
            speedup: Speedup::Infinite,
            removes_work: true,
            measured_on_removed_work: false,
        },
        Lever {
            name: "gpu_on_unpruned_set".to_owned(),
            fraction_of_remaining: qr(4, 5),
            speedup: Speedup::Finite(q_int(5)),
            removes_work: false,
            measured_on_removed_work: true,
        },
    ];
    let res = compose(&levers);
    let caught = res
        .as_ref()
        .is_err_and(|e| e.code == frob_conformance::thesis::calc::CODE_COMPOSE_REMOVED_WORK);
    assert!(
        caught,
        "multiplying overlapping partial speedups must be refused"
    );

    emit_nc(
        "d9_nc_overlapping_partial_speedups",
        "General speed-up bound",
        "frob_conformance::thesis::general_bound",
        caught,
        format!("{res:?}"),
        "Err(thesis.compose-removed-work)".to_owned(),
        None,
    );
}

// ============================================================================
// Row 7: Engine-only ceiling (frob_conformance::thesis::step_share_ceiling)
// ============================================================================

#[test]
fn d9_engine_only_ceiling() {
    let at_half = step_share_ceiling(&qr(1, 2)).expect("s=0.5");
    let at_nine_tenths = step_share_ceiling(&qr(9, 10)).expect("s=0.9");
    assert_eq!(at_half, q_int(2));
    assert_eq!(at_nine_tenths, q_int(10));
    assert!(step_share_ceiling(&q_int(0)).expect("s=0") == q_int(1));
    assert!(step_share_ceiling(&q_int(1)).is_err());

    emit_law(
        "d9_engine_only_ceiling",
        "Engine-only ceiling",
        "frob_conformance::thesis::step_share_ceiling",
        true,
        format!("s=1/2 -> {at_half}, s=9/10 -> {at_nine_tenths}"),
        "2, 10".to_owned(),
        Some("ratio"),
    );
}

#[test]
fn d9_nc_engine_only_above_ceiling() {
    let cap = step_share_ceiling(&qr(1, 2)).expect("cap at s=0.5");
    let res = check_speed_claim(&q_int(3), &cap);
    let caught = res.is_err();
    assert!(
        caught,
        "claimed 3x engine-only training speedup at s=0.5 must be refused"
    );

    emit_nc(
        "d9_nc_engine_only_above_ceiling",
        "Engine-only ceiling",
        "frob_conformance::thesis::step_share_ceiling",
        caught,
        format!("{res:?}"),
        "Err(thesis.claim-exceeds-ceiling)".to_owned(),
        Some("ratio"),
    );
}

// ============================================================================
// Row 8: One design per turn (frob_conformance::thesis::turn_cap)
// ============================================================================

#[test]
fn d9_one_design_per_turn() {
    // KA: T_train = 410 s, t = 30 s => (410 + 30) / 30 = 44/3 ≈ 14.667 <= 14.7.
    let cap = turn_cap(&q_int(410), &q_int(30)).expect("turn cap");
    assert_eq!(cap, qr(44, 3));
    assert_eq!(format_decimal_rounded(&cap, 1), "14.7");
    assert!(turn_cap(&q_int(410), &q_int(0)).is_err());

    emit_law(
        "d9_one_design_per_turn",
        "One design per turn",
        "frob_conformance::thesis::turn_cap",
        true,
        format!(
            "turn_cap(410,30)={cap} ({})",
            format_decimal_rounded(&cap, 1)
        ),
        "44/3 (14.7)".to_owned(),
        Some("ratio"),
    );
}

#[test]
fn d9_nc_one_design_per_turn_exceeded() {
    let cap = turn_cap(&q_int(410), &q_int(30)).expect("turn cap");
    let res = check_speed_claim(&q_int(15), &cap);
    let caught = res.is_err();
    assert!(
        caught,
        "claimed 15x per-turn gain above 44/3 must be refused"
    );

    emit_nc(
        "d9_nc_one_design_per_turn_exceeded",
        "One design per turn",
        "frob_conformance::thesis::turn_cap",
        caught,
        format!("{res:?}"),
        "Err(thesis.claim-exceeds-ceiling)".to_owned(),
        Some("ratio"),
    );
}

// ============================================================================
// Row 9: Compute per decision (frob_conformance::thesis::compute_per_decision)
// ============================================================================

#[test]
fn d9_compute_per_decision() {
    // KA: C = c_T = 400, c = 4, f = 0.1 => 400/44 = 100/11 ≈ 9.09; f = 0 => 100.
    let c_inc = q_int(400);
    let cheap = q_int(4);
    let c_train = q_int(400);
    let at_tenth = compute_per_decision(&c_inc, &cheap, &c_train, &qr(1, 10)).expect("f=0.1");
    let at_zero = compute_per_decision(&c_inc, &cheap, &c_train, &q_int(0)).expect("f=0");

    assert_eq!(at_tenth, qr(100, 11));
    assert_eq!(format_decimal_rounded(&at_tenth, 2), "9.09");
    assert_eq!(at_zero, q_int(100));

    // Law: strictly decreasing in f over [0, 1].
    let fs = [q_int(0), qr(1, 20), qr(1, 10), qr(1, 4), qr(1, 2), q_int(1)];
    let mut prev = None;
    for f in &fs {
        let val = compute_per_decision(&c_inc, &cheap, &c_train, f).expect("valid f");
        if let Some(p) = prev {
            assert!(val < p, "compute_per_decision must strictly decrease in f");
        }
        prev = Some(val);
    }

    emit_law(
        "d9_compute_per_decision",
        "Compute per decision",
        "frob_conformance::thesis::compute_per_decision",
        true,
        format!("f=0.1 -> {at_tenth} (9.09), f=0 -> {at_zero}"),
        "100/11 (9.09), 100, decreasing in f".to_owned(),
        Some("ratio"),
    );
}

#[test]
fn d9_nc_compute_per_decision_exceeded() {
    let cap = compute_per_decision(&q_int(400), &q_int(4), &q_int(400), &qr(1, 10)).expect("cap");
    let res = check_speed_claim(&q_int(10), &cap);
    let caught = res.is_err();
    assert!(
        caught,
        "claimed 10x compute ratio above 100/11 must be refused"
    );

    emit_nc(
        "d9_nc_compute_per_decision_exceeded",
        "Compute per decision",
        "frob_conformance::thesis::compute_per_decision",
        caught,
        format!("{res:?}"),
        "Err(thesis.claim-exceeds-ceiling)".to_owned(),
        Some("ratio"),
    );
}

// ============================================================================
// Row 10: Padding overhead
// ============================================================================

#[test]
fn d9_padding_bounds_exhaustive() {
    // Exhaustive check on integer-length cohorts (size 2 and 3 over 1..=6) for p = 1, 2, 3:
    // exact 1/r <= Omega_p <= r^(-p), with Omega_1 == 1/r identically.
    let mut checked = 0usize;
    for p in 1u32..=3 {
        for a in 1i64..=6 {
            for b in a..=6 {
                let rep2 = padding_overhead(&[ri(a), ri(b)], p).expect("2-cohort");
                assert!(rep2.lower_bound <= rep2.omega_p);
                assert!(rep2.omega_p <= rep2.upper_bound);
                if p == 1 {
                    assert_eq!(rep2.omega_p, rep2.lower_bound);
                }
                if a == b {
                    assert_eq!(rep2.omega_p, Rat::one());
                }
                checked += 1;

                for c in b..=6 {
                    let rep3 = padding_overhead(&[ri(a), ri(b), ri(c)], p).expect("3-cohort");
                    assert!(rep3.lower_bound <= rep3.omega_p);
                    assert!(rep3.omega_p <= rep3.upper_bound);
                    if p == 1 {
                        assert_eq!(rep3.omega_p, rep3.lower_bound);
                    }
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 3 * (21 + 56));

    emit_law(
        "d9_padding_bounds_exhaustive",
        "Padding overhead",
        "frob_conformance::compendium::d9::padding_overhead",
        true,
        format!("checked={checked} cohorts across p=1,2,3"),
        "all 231 cohorts satisfy 1/r <= Omega_p <= r^-p".to_owned(),
        Some("ratio"),
    );
}

#[test]
fn d9_padding_example_1_6() {
    // KA: lengths {8, 16} equally likely, p = 2:
    // r = 12/16 = 3/4 (0.75), Omega_2 = 256/160 = 8/5 (1.6),
    // lower = 4/3 (1.333..), upper = 16/9 (1.778..).
    let lengths = vec![ri(8), ri(16)];
    let rep = padding_overhead(&lengths, 2).expect("padding overhead");

    assert_eq!(rep.lengths, lengths);
    assert_eq!(rep.exponent_p, 2);
    assert_eq!(rep.l_max, ri(16));
    assert_eq!(rep.mean_length, ri(12));
    assert_eq!(rep.fill_ratio_r, r(3, 4));
    assert_eq!(rep.omega_p, r(8, 5));
    assert_eq!(rep.lower_bound, r(4, 3));
    assert_eq!(rep.upper_bound, r(16, 9));
    assert!(rep.lower_bound < rep.omega_p && rep.omega_p < rep.upper_bound);

    emit_law(
        "d9_padding_example_1_6",
        "Padding overhead",
        "frob_conformance::compendium::d9::padding_overhead",
        true,
        format!(
            "r={}, Omega_2={}, bounds=[{}, {}]",
            rep.fill_ratio_r, rep.omega_p, rep.lower_bound, rep.upper_bound
        ),
        "r=3/4, Omega_2=8/5 (1.6), bounds=[4/3, 16/9]".to_owned(),
        Some("ratio"),
    );
}

#[test]
fn d9_nc_padding_cubic_as_linear() {
    // NC: assuming Omega_3 = 1/r for cubic stages underestimates cubic padding overhead.
    let rep = padding_overhead(&[ri(8), ri(16)], 3).expect("cubic padding");
    // True cubic overhead: 16^3 / ((8^3 + 16^3)/2) = 4096 / 2304 = 16/9 ≈ 1.778,
    // whereas linear 1/r = 4/3 ≈ 1.333 strictly under-estimates it.
    assert_eq!(rep.omega_p, r(16, 9));
    assert_eq!(rep.lower_bound, r(4, 3));
    let caught = rep.omega_p > rep.lower_bound;
    assert!(
        caught,
        "cubic Omega_3 must strictly exceed linear 1/r on non-uniform cohorts"
    );

    emit_nc(
        "d9_nc_padding_cubic_as_linear",
        "Padding overhead",
        "frob_conformance::compendium::d9::padding_overhead",
        caught,
        format!(
            "naive_1_over_r={}, true_omega_3={}",
            rep.lower_bound, rep.omega_p
        ),
        "true_omega_3=16/9 > naive_1_over_r=4/3".to_owned(),
        Some("ratio"),
    );
}

// ============================================================================
// Row 11: Bucket bounds
// ============================================================================

#[test]
fn d9_bucket_caps_and_breakeven() {
    // KA: q = 1.25 = 5/4 => linear cap 5/4 (1.25), cubic cap 125/64 (1.953125).
    let q = r(5, 4);
    let caps = bucket_caps(&q).expect("bucket caps");
    assert_eq!(caps.bucket_ratio_q, q);
    assert_eq!(caps.linear_cap, r(5, 4));
    assert_eq!(caps.cubic_cap, r(125, 64));
    assert_eq!(format_decimal_rounded(&qr(125, 64), 3), "1.953");

    // Two-bucket fixture where savings exceed extra launch cost:
    // N = 1000, tau = 1, Omega = 8/5 (1.6), Omega_b = 6/5 (1.2), B = 2, c_L = 100
    // saved = 1000 * 1 * 2/5 = 400 > (2 - 1) * 100 = 100 => finer plan wins.
    let rep = bucket_bounds(&q, &ri(1000), &ri(1), &r(8, 5), &r(6, 5), 2, &ri(100))
        .expect("bucket bounds");
    assert_eq!(rep.caps, caps);
    assert_eq!(rep.breakeven.saved_compute, ri(400));
    assert_eq!(rep.breakeven.extra_launch_cost, ri(100));
    assert!(rep.breakeven.finer_plan_wins);
    assert_eq!(rep.breakeven.buckets_b, 2);

    // Exact tie (saved == extra_launch_cost) does NOT strictly win.
    let tie = bucket_breakeven(&ri(250), &ri(1), &r(8, 5), &r(6, 5), 2, &ri(100)).expect("tie");
    assert_eq!(tie.saved_compute, ri(100));
    assert_eq!(tie.extra_launch_cost, ri(100));
    assert!(!tie.finer_plan_wins);

    emit_law(
        "d9_bucket_caps_and_breakeven",
        "Bucket bounds",
        "frob_conformance::compendium::d9::bucket_bounds",
        true,
        format!(
            "q=5/4 -> linear={}, cubic={}, saved={} > launch={}",
            caps.linear_cap,
            caps.cubic_cap,
            rep.breakeven.saved_compute,
            rep.breakeven.extra_launch_cost
        ),
        "linear=5/4, cubic=125/64 (1.953), 400 > 100 wins".to_owned(),
        Some("ratio"),
    );
}

#[test]
fn d9_nc_more_buckets_always_better() {
    // NC: assuming more buckets are always better fails when extra launch cost exceeds savings.
    // B = 8 buckets, N = 100, tau = 1, Omega = 8/5, Omega_b = 11/10 => saved = 50 < 7 * 100 = 700.
    let rep = bucket_breakeven(&ri(100), &ri(1), &r(8, 5), &r(11, 10), 8, &ri(100))
        .expect("breakeven losing fixture");
    assert_eq!(rep.saved_compute, ri(50));
    assert_eq!(rep.extra_launch_cost, ri(700));
    let caught = !rep.finer_plan_wins;
    assert!(
        caught,
        "more buckets must lose when (B-1)*c_L exceeds saved compute"
    );

    emit_nc(
        "d9_nc_more_buckets_always_better",
        "Bucket bounds",
        "frob_conformance::compendium::d9::bucket_bounds",
        caught,
        format!(
            "finer_plan_wins={}, saved={}, extra_launch={}",
            rep.finer_plan_wins, rep.saved_compute, rep.extra_launch_cost
        ),
        "finer_plan_wins=false (saved=50 < extra_launch=700)".to_owned(),
        None,
    );
}

// ============================================================================
// Row 12: Mixing ratio
// ============================================================================

#[test]
fn d9_mixing_ratio_limits() {
    // KA: D = 8, c_L = 100, tau = 1, Omega = 1.2 (6/5):
    // W = 1 => 808 / 109.6 = 1010/137 ≈ 7.37;
    // W = 1,000 => 8,800 / 9,700 = 88/97 ≈ 0.907.
    let cl = ri(100);
    let tau = ri(1);
    let omega = r(6, 5);

    let w1 = mixing_ratio(8, 1, &cl, &tau, &omega).expect("W=1");
    assert_eq!(w1.designs_d, 8);
    assert_eq!(w1.worlds_per_design_w, 1);
    assert_eq!(w1.launch_cost_cl, cl);
    assert_eq!(w1.step_cost_tau, tau);
    assert_eq!(w1.padding_omega, omega);
    assert_eq!(w1.gain, r(1010, 137));
    assert_eq!(format_decimal_rounded(&qr(1010, 137), 2), "7.37");
    assert_eq!(w1.small_w_limit, ri(8));
    assert_eq!(w1.large_w_limit, r(5, 6));

    let w1000 = mixing_ratio(8, 1_000, &cl, &tau, &omega).expect("W=1000");
    assert_eq!(w1000.gain, r(88, 97));
    assert_eq!(format_decimal_rounded(&qr(88, 97), 3), "0.907");
    assert!(w1000.gain < Rat::one(), "occupancy gain vanishes by W=1000");

    // Limits: small W*tau approaches D = 8; huge W*tau approaches 1/Omega = 5/6.
    let tiny_tau = r(1, 1_000_000);
    let near_small_limit = mixing_ratio(8, 1, &cl, &tiny_tau, &omega).expect("small W*tau");
    assert!(near_small_limit.gain < ri(8));
    assert!(&ri(8) - &near_small_limit.gain < r(1, 1000));

    let near_large_limit = mixing_ratio(8, 1_000_000, &cl, &tau, &omega).expect("large W*tau");
    assert!(near_large_limit.gain > r(5, 6));
    assert!(&near_large_limit.gain - &r(5, 6) < r(1, 1000));

    // Monotone decreasing in W (since Omega * D > 1).
    assert!(w1.gain > w1000.gain);
    assert!(w1000.gain > near_large_limit.gain);

    emit_law(
        "d9_mixing_ratio_limits",
        "Mixing ratio",
        "frob_conformance::compendium::d9::mixing_ratio",
        true,
        format!(
            "W=1 -> {} (7.37), W=1000 -> {} (0.907)",
            w1.gain, w1000.gain
        ),
        "W=1 -> 1010/137 (7.37), W=1000 -> 88/97 (0.907), limits D=8 and 1/Omega=5/6".to_owned(),
        Some("ratio"),
    );
}

#[test]
fn d9_nc_mixing_always_faster() {
    // NC: claiming mixed batch always speeds up fails at W = 1,000 where gain = 88/97 < 1.
    let rep = mixing_ratio(8, 1_000, &ri(100), &ri(1), &r(6, 5)).expect("W=1000");
    let caught = rep.gain < Rat::one();
    assert!(
        caught,
        "mixed batch must be slower than sequential at W=1000"
    );

    emit_nc(
        "d9_nc_mixing_always_faster",
        "Mixing ratio",
        "frob_conformance::compendium::d9::mixing_ratio",
        caught,
        format!("gain_at_W1000={}", rep.gain),
        "gain < 1 (88/97)".to_owned(),
        Some("ratio"),
    );
}

// ============================================================================
// Row 13: Units of throughput
// ============================================================================

#[test]
fn d9_units_of_throughput() {
    // KA: h = 1/400 s, control period = 1/50 s => d = 8;
    // 10^6 world-steps/s = 125,000 env-steps/s; 1 world-second = 400 world-steps.
    let h = r(1, 400);
    let ctrl = r(1, 50);
    let ws_per_s = ri(1_000_000);
    let rep = units_of_throughput(&h, &ctrl, &ws_per_s).expect("units of throughput");

    assert_eq!(rep.step_size_h_s, h);
    assert_eq!(rep.control_period_s, ctrl);
    assert_eq!(rep.world_steps_per_s, ws_per_s);
    assert_eq!(rep.decimation_d, ri(8));
    assert_eq!(rep.env_steps_per_s, ri(125_000));
    assert_eq!(rep.world_steps_per_world_second, ri(400));

    // Homogeneous row formats cleanly.
    let row = format_throughput_row(&[
        ThroughputCell {
            label: "rival".to_owned(),
            value: ri(100_000),
            unit: ThroughputUnit::EnvStepsPerSecond,
        },
        ThroughputCell {
            label: "frob".to_owned(),
            value: rep.env_steps_per_s.clone(),
            unit: ThroughputUnit::EnvStepsPerSecond,
        },
    ])
    .expect("homogeneous row");
    assert!(row.contains("env-steps/s"));
    assert!(!row.contains("world-steps/s"));

    emit_law(
        "d9_units_of_throughput",
        "Units of throughput",
        "frob_conformance::compendium::d9::units_of_throughput",
        true,
        format!(
            "d={}, env_steps/s={}, world_steps/world_s={}",
            rep.decimation_d, rep.env_steps_per_s, rep.world_steps_per_world_second
        ),
        "d=8, env_steps/s=125000, world_steps/world_s=400".to_owned(),
        Some("steps/s"),
    );
}

#[test]
fn d9_nc_mixed_throughput_units() {
    // NC: a table row mixing world-steps/s and env-steps/s is rejected by the report formatter.
    let res = format_throughput_row(&[
        ThroughputCell {
            label: "frob".to_owned(),
            value: ri(1_000_000),
            unit: ThroughputUnit::WorldStepsPerSecond,
        },
        ThroughputCell {
            label: "rival".to_owned(),
            value: ri(125_000),
            unit: ThroughputUnit::EnvStepsPerSecond,
        },
    ]);
    let caught = matches!(
        res,
        Err(D9Error::MixedThroughputUnits {
            first: ThroughputUnit::WorldStepsPerSecond,
            other: ThroughputUnit::EnvStepsPerSecond,
        })
    );
    assert!(
        caught,
        "mixed throughput units in one table row must be rejected"
    );

    emit_nc(
        "d9_nc_mixed_throughput_units",
        "Units of throughput",
        "frob_conformance::compendium::d9::units_of_throughput",
        caught,
        format!("{res:?}"),
        "Err(MixedThroughputUnits)".to_owned(),
        None,
    );
}

// ============================================================================
// Row 14: Scene memory
// ============================================================================

#[test]
fn d9_scene_memory_75_mb() {
    // KA: 10 m x 10 m x 3 m at 2 cm (1/50 m) => 37,500,000 samples, 75,000,000 bytes (75 MB).
    let dims = [ri(10), ri(10), ri(3)];
    let spacing = r(2, 100);
    let rep = scene_memory(dims.clone(), &spacing).expect("scene memory");

    assert_eq!(rep.dims_m, dims);
    assert_eq!(rep.spacing_m, spacing);
    assert_eq!(rep.volume_m3, ri(300));
    assert_eq!(rep.samples, ri(37_500_000));
    assert_eq!(rep.bytes, ri(75_000_000));
    assert_eq!(rep.megabytes_decimal, ri(75));
    assert_eq!(rep.storage_kind, FieldStorageKind::Dense);

    // Narrow-band representation at 2 cm saves factor 1..=5 and is explicitly tagged.
    let nb5 = narrow_band_scene_memory(dims, &spacing, &ri(5)).expect("narrow band 5x");
    assert_eq!(nb5.bytes, ri(15_000_000));
    assert_eq!(nb5.megabytes_decimal, ri(15));
    assert_eq!(
        nb5.storage_kind,
        FieldStorageKind::NarrowBand {
            saving_factor: ri(5)
        }
    );

    emit_law(
        "d9_scene_memory_75_mb",
        "Scene memory",
        "frob_conformance::compendium::d9::scene_memory",
        true,
        format!(
            "samples={}, bytes={} ({} MB)",
            rep.samples, rep.bytes, rep.megabytes_decimal
        ),
        "samples=37500000, bytes=75000000 (75 MB)".to_owned(),
        Some("bytes"),
    );
}

#[test]
fn d9_nc_narrow_band_quoted_as_dense() {
    let dims = [ri(10), ri(10), ri(3)];
    let spacing = r(2, 100);
    let nb = narrow_band_scene_memory(dims.clone(), &spacing, &ri(5)).expect("narrow band");
    // NC: quoting the narrow-band figure (15 MB) as the dense one (75 MB) must be rejected.
    let res = verify_dense_scene_memory_quote(&nb.bytes, dims.clone(), &spacing);
    let caught = matches!(
        res,
        Err(D9Error::NarrowBandQuotedAsDense {
            ref quoted_bytes,
            ref dense_bytes,
        }) if *quoted_bytes == ri(15_000_000) && *dense_bytes == ri(75_000_000)
    );
    assert!(
        caught,
        "narrow-band figure quoted as dense memory must be rejected"
    );
    assert!(verify_dense_scene_memory_quote(&ri(75_000_000), dims, &spacing).is_ok());

    emit_nc(
        "d9_nc_narrow_band_quoted_as_dense",
        "Scene memory",
        "frob_conformance::compendium::d9::scene_memory",
        caught,
        format!("{res:?}"),
        "Err(NarrowBandQuotedAsDense { quoted=15000000, dense=75000000 })".to_owned(),
        Some("bytes"),
    );
}

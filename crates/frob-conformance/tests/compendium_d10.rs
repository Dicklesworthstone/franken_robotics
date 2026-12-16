#![deny(unsafe_code)]

//! Appendix D.10 law tests, known answers, and negative controls (`N12-50`).
//!
//! Covers all 4 rows of `registries/compendium/d10.toml` with all 16 named unit tests from
//! `N12-50`'s test plan. Every test emits a `frob.testevidence/1` record when
//! `FROB_TEST_EVIDENCE_DIR` is set so `scripts/e2e/compendium_laws.sh` logs one `assert` line
//! per row and per negative control.

use std::f64::consts::{FRAC_PI_4, FRAC_PI_6};

use frob_conformance::compendium::d10::{
    AllocationError, DimError, QtyF, QtyQ, RainflowCounter, StackModel, ToleranceSpec, Unit,
    allocate_tolerances, basquin_cycles_to_failure, cumulative_fatigue_damage,
    equal_tolerances_for_stack, evaluate_allocation_cost, evaluate_tolerance_stack,
    is_two_bar_angle_optimal, rainflow_whole_history_bruteforce,
    rainflow_windows_dropping_residues, two_bar_truss_volume,
    two_spring_central_difference_sensitivity, two_spring_compliance,
    two_spring_compliance_sensitivity, two_spring_wrong_sign_sensitivity,
};
use frob_conformance::compendium::rat::{r, ri};
use frob_core::testkit::evidence::{
    EvidenceKind, EvidenceRecord, EvidenceStatus, emit_if_configured,
};

#[allow(clippy::too_many_arguments)]
fn emit_law(
    test_name: &str,
    row_name: &str,
    oracle: &str,
    passed: bool,
    observed: String,
    expected: String,
    tolerance: Option<&str>,
    unit: Option<&str>,
) {
    let mut rec = EvidenceRecord::new(
        EvidenceKind::Law,
        format!("D.10:{row_name}"),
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
    rec.tolerance = tolerance.map(str::to_owned);
    rec.unit = unit.map(str::to_owned);
    rec.determinism = Some("D0".to_owned());
    emit_if_configured(&rec);
}

#[allow(clippy::too_many_arguments)]
fn emit_nc(
    test_name: &str,
    row_name: &str,
    oracle: &str,
    caught: bool,
    observed: String,
    expected: String,
    tolerance: Option<&str>,
    unit: Option<&str>,
) {
    let mut rec = EvidenceRecord::new(
        EvidenceKind::Nc,
        format!("D.10:{row_name}"),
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
    rec.tolerance = tolerance.map(str::to_owned);
    rec.unit = unit.map(str::to_owned);
    rec.determinism = Some("D0".to_owned());
    emit_if_configured(&rec);
}

fn mpa_q(v: i64) -> QtyQ {
    QtyQ::new(ri(v), Unit::StressMpa)
}

fn cycles_q(v: i64) -> QtyQ {
    QtyQ::new(ri(v), Unit::Cycles)
}

// ============================================================================
// Row 1: Compliance sensitivity
// ============================================================================

#[test]
fn d10_compliance_sensitivity_two_springs() {
    let load = QtyQ::new(ri(1), Unit::ForceN);
    let k1 = QtyQ::new(ri(4), Unit::StiffnessNPerMm);
    let k2 = QtyQ::new(ri(5), Unit::StiffnessNPerMm);
    let rho1 = QtyQ::new(r(1, 2), Unit::Dimensionless);
    let rho2 = QtyQ::new(r(3, 4), Unit::Dimensionless);
    let p = 3u32;

    let res = two_spring_compliance_sensitivity(&load, &k1, &k2, &rho1, &rho2, p)
        .expect("exact two-spring compliance sensitivity");

    // Analytic closed form under unit load F = 1, p = 3:
    // c = 1/(rho1^3 * k1) + 1/(rho2^3 * k2)
    // dc/drho1 = -3 / (rho1^4 * k1), dc/drho2 = -3 / (rho2^4 * k2).
    let expected_c = &(&ri(1) / &(&rho1.value.powu(3) * &k1.value))
        + &(&ri(1) / &(&rho2.value.powu(3) * &k2.value));
    let expected_dc1 = &ri(-3) / &(&rho1.value.powu(4) * &k1.value);
    let expected_dc2 = &ri(-3) / &(&rho2.value.powu(4) * &k2.value);

    assert_eq!(res.compliance, QtyQ::new(expected_c, Unit::ComplianceNmm));
    assert_eq!(
        res.sensitivities[0],
        QtyQ::new(expected_dc1.clone(), Unit::ComplianceNmm)
    );
    assert_eq!(
        res.sensitivities[1],
        QtyQ::new(expected_dc2.clone(), Unit::ComplianceNmm)
    );
    assert!(res.sensitivities[0].value.is_neg());
    assert!(res.sensitivities[1].value.is_neg());
    // Explicit numbers: rho1=1/2, k1=4 => -3 / ((1/16)*4) = -12.
    assert_eq!(expected_dc1, ri(-12));

    emit_law(
        "d10_compliance_sensitivity_two_springs",
        "Compliance sensitivity",
        "frob_conformance::compendium::d10::two_spring_compliance_sensitivity",
        true,
        format!(
            "dc/drho1={}, dc/drho2={}",
            res.sensitivities[0].value, res.sensitivities[1].value
        ),
        format!("analytic -3/(rho_e^4 * k_e) = ({expected_dc1}, {expected_dc2})"),
        None,
        Some("N*mm"),
    );
}

#[test]
fn d10_sensitivity_matches_central_difference() {
    let load = QtyQ::new(ri(3), Unit::ForceN);
    let k1 = QtyQ::new(ri(7), Unit::StiffnessNPerMm);
    let k2 = QtyQ::new(ri(11), Unit::StiffnessNPerMm);
    let rho1 = QtyQ::new(r(2, 3), Unit::Dimensionless);
    let rho2 = QtyQ::new(r(4, 5), Unit::Dimensionless);
    // The central difference's truncation error is h^2 |c'''(rho)| / 6 with c = (F^2 / k) rho^-3: at rho = 2/3 and
    // F^2 / k = 9/7 that is about 1.46e-6 at h = 1e-4 (above `tol`) and 1.46e-8 at h = 1e-5. The arithmetic is exact,
    // so the step, not rounding, sets the error.
    let h = QtyQ::new(r(1, 100_000), Unit::Dimensionless);
    let tol = r(1, 1_000_000);

    let analytic = two_spring_compliance_sensitivity(&load, &k1, &k2, &rho1, &rho2, 3)
        .expect("analytic sensitivity");
    for (idx, expected) in analytic.sensitivities[..2].iter().enumerate() {
        let cd =
            two_spring_central_difference_sensitivity(&load, &k1, &k2, &rho1, &rho2, 3, idx, &h)
                .expect("central difference");
        let err = (&cd.value - &expected.value).abs();
        assert!(
            err < tol,
            "element {idx} central difference {cd:?} diverged from analytic {expected:?} by {err}"
        );
    }

    emit_law(
        "d10_sensitivity_matches_central_difference",
        "Compliance sensitivity",
        "frob_conformance::compendium::d10::two_spring_compliance_sensitivity",
        true,
        "central difference at h=1e-5 agrees within 1e-6 N*mm for both springs".into(),
        "|CD - analytic| < 1e-6 N*mm".into(),
        Some("1e-6 N*mm"),
        Some("N*mm"),
    );
}

#[test]
fn d10_wrong_sign_sensitivity_caught() {
    let load = QtyQ::new(ri(1), Unit::ForceN);
    let k1 = QtyQ::new(ri(4), Unit::StiffnessNPerMm);
    let k2 = QtyQ::new(ri(5), Unit::StiffnessNPerMm);
    let rho1 = QtyQ::new(r(1, 2), Unit::Dimensionless);
    let rho2 = QtyQ::new(r(3, 4), Unit::Dimensionless);
    let alpha = r(1, 200);

    let base = two_spring_compliance_sensitivity(&load, &k1, &k2, &rho1, &rho2, 3)
        .expect("base compliance");
    let wrong = two_spring_wrong_sign_sensitivity(&load, &k1, &k2, &rho1, &rho2, 3)
        .expect("wrong-sign sensitivity");

    // True gradient descent step: rho' = rho - alpha * (dc/drho) increases rho and decreases c.
    let rho1_good = QtyQ::new(
        &rho1.value - &(&alpha * &base.sensitivities[0].value),
        Unit::Dimensionless,
    );
    let c_good = two_spring_compliance(&load, &k1, &k2, &rho1_good, &rho2, 3).expect("c_good");
    assert!(
        c_good.value < base.compliance.value,
        "following true negative sensitivity must decrease compliance"
    );

    // Wrong-sign descent step: rho_bad = rho - alpha * (+p * ...) decreases rho and INCREASES c!
    let rho1_bad = QtyQ::new(
        &rho1.value - &(&alpha * &wrong[0].value),
        Unit::Dimensionless,
    );
    let c_bad = two_spring_compliance(&load, &k1, &k2, &rho1_bad, &rho2, 3).expect("c_bad");
    assert!(
        c_bad.value > base.compliance.value,
        "following wrong-sign sensitivity (+p...) must increase compliance"
    );

    emit_nc(
        "d10_wrong_sign_sensitivity_caught",
        "Compliance sensitivity",
        "frob_conformance::compendium::d10::two_spring_compliance_sensitivity",
        true,
        format!(
            "c_bad={} > c_base={} > c_good={}",
            c_bad.value, base.compliance.value, c_good.value
        ),
        "wrong-sign sensitivity (+p...) increases compliance when followed".into(),
        None,
        Some("N*mm"),
    );
}

// ============================================================================
// Row 2: Two-bar truss
// ============================================================================

#[test]
fn d10_two_bar_minimum_at_45() {
    let load = QtyF::new(1000.0, Unit::ForceN);
    let span = QtyF::new(200.0, Unit::LengthMm);
    let sigma = QtyF::new(100.0, Unit::StressMpa);

    let at_45 = two_bar_truss_volume(&load, &span, &sigma, &QtyF::new(FRAC_PI_4, Unit::AngleRad))
        .expect("45 deg truss");

    // Exact derivation checks at 45 degrees:
    // V_min = (F * w) / sigma = 1000 * 200 / 100 = 2000 mm^3.
    assert!((at_45.total_volume.value - 2000.0).abs() < 1e-12);
    assert!((at_45.volume_ratio_to_opt.value - 1.0).abs() < 1e-12);
    assert!(is_two_bar_angle_optimal(&QtyF::new(FRAC_PI_4, Unit::AngleRad), 1e-9).unwrap());

    // Verify 1/(sin theta * cos theta) = 2/sin(2*theta) and strict minimality over (5 deg, 85 deg).
    for deg in 5..=85 {
        let rad = f64::from(deg).to_radians();
        let res = two_bar_truss_volume(&load, &span, &sigma, &QtyF::new(rad, Unit::AngleRad))
            .expect("truss at angle");
        let formula_vol = (load.value * span.value) / (2.0 * sigma.value * rad.sin() * rad.cos());
        let formula_2t = (load.value * span.value) / (sigma.value * (2.0 * rad).sin());
        assert!((res.total_volume.value - formula_vol).abs() < 1e-9);
        assert!((res.total_volume.value - formula_2t).abs() < 1e-9);
        if deg == 45 {
            assert!((res.total_volume.value - at_45.total_volume.value).abs() < 1e-12);
        } else {
            assert!(
                res.total_volume.value > at_45.total_volume.value,
                "angle {deg} deg must have strictly larger volume than 45 deg"
            );
        }
    }

    emit_law(
        "d10_two_bar_minimum_at_45",
        "Two-bar truss",
        "frob_conformance::compendium::d10::two_bar_truss_volume",
        true,
        format!(
            "V(45 deg)={:.6} mm^3, strict minimum across 5..=85 deg",
            at_45.total_volume.value
        ),
        "V(theta) = F*w/(2*sigma*sin(theta)*cos(theta)), unique minimum at 45 deg".into(),
        Some("1e-9 mm^3"),
        Some("mm^3"),
    );
}

#[test]
fn d10_two_bar_ratio_30_vs_45() {
    let load = QtyF::new(1000.0, Unit::ForceN);
    let span = QtyF::new(200.0, Unit::LengthMm);
    let sigma = QtyF::new(100.0, Unit::StressMpa);

    let at_30 = two_bar_truss_volume(&load, &span, &sigma, &QtyF::new(FRAC_PI_6, Unit::AngleRad))
        .expect("30 deg truss");
    let at_45 = two_bar_truss_volume(&load, &span, &sigma, &QtyF::new(FRAC_PI_4, Unit::AngleRad))
        .expect("45 deg truss");

    let ratio = at_30.total_volume.value / at_45.total_volume.value;
    let expected = 2.0 / 3.0_f64.sqrt(); // 1.1547005383792515
    assert!((ratio - expected).abs() < 1e-12);
    assert!((at_30.volume_ratio_to_opt.value - expected).abs() < 1e-12);

    emit_law(
        "d10_two_bar_ratio_30_vs_45",
        "Two-bar truss",
        "frob_conformance::compendium::d10::two_bar_truss_volume",
        true,
        format!("V(30 deg)/V(45 deg) = {ratio:.12}"),
        format!("2/sqrt(3) = {expected:.12}"),
        Some("1e-9"),
        Some("1"),
    );
}

#[test]
fn d10_nc_two_bar_stopped_at_30() {
    let theta_30 = QtyF::new(FRAC_PI_6, Unit::AngleRad);
    let load = QtyF::new(1000.0, Unit::ForceN);
    let span = QtyF::new(200.0, Unit::LengthMm);
    let sigma = QtyF::new(100.0, Unit::StressMpa);

    let at_30 = two_bar_truss_volume(&load, &span, &sigma, &theta_30).expect("30 deg truss");
    let expected_ratio = 2.0 / 3.0_f64.sqrt();
    assert!((at_30.volume_ratio_to_opt.value - expected_ratio).abs() < 1e-12);

    let optimal = is_two_bar_angle_optimal(&theta_30, 1e-6).expect("optimality check");
    assert!(
        !optimal,
        "sizing stopped at 30 deg has 2/sqrt(3) times least volume and must be reported as not optimal"
    );

    emit_nc(
        "d10_nc_two_bar_stopped_at_30",
        "Two-bar truss",
        "frob_conformance::compendium::d10::two_bar_truss_volume",
        true,
        format!(
            "theta=30 deg: ratio={:.6}, optimal=false",
            at_30.volume_ratio_to_opt.value
        ),
        "theta=30 deg has 2/sqrt(3) excess volume and is reported as not optimal".into(),
        Some("1e-6"),
        Some("1"),
    );
}

// ============================================================================
// Row 3: Cumulative fatigue damage
// ============================================================================

#[test]
fn d10_damage_half_plus_sixteenth() {
    // Basquin m = 3, reference S_ref = 100 MPa at N_ref = 2_000_000 cycles.
    // Block 1: 1_000_000 cycles at 100 MPa => D1 = 1/2 = 0.5.
    // Block 2: 1_000 cycles at 500 MPa (5x amplitude => N = 16_000) => D2 = 1/16 = 0.0625.
    // Total D = 9/16 = 0.5625; Block 2 carries (1/16)/(9/16) = 1/9 = 11.11% of damage from ~0.1% of cycles.
    let ref_s = mpa_q(100);
    let ref_n = cycles_q(2_000_000);
    let blocks = [
        (cycles_q(1_000_000), mpa_q(100)),
        (cycles_q(1_000), mpa_q(500)),
    ];

    let est = cumulative_fatigue_damage(&blocks, &ref_s, &ref_n, 3).expect("fatigue damage");
    assert_eq!(est.evidence_class, "Estimated");
    assert_eq!(
        est.block_damages[0],
        QtyQ::new(r(1, 2), Unit::Dimensionless)
    );
    assert_eq!(
        est.block_damages[1],
        QtyQ::new(r(1, 16), Unit::Dimensionless)
    );
    assert_eq!(est.total_damage, QtyQ::new(r(9, 16), Unit::Dimensionless));
    assert!(!est.failure_predicted);

    let damage_share = &est.block_damages[1].value / &est.total_damage.value;
    assert_eq!(
        damage_share,
        r(1, 9),
        "0.0625 / 0.5625 must equal exact 1/9 (11.1%)"
    );
    let cycle_share = &ri(1_000) / &ri(1_001_000);
    assert_eq!(cycle_share, r(1, 1001));

    // Confirm failure prediction flips at D = 1.
    let fail_blocks = [(cycles_q(2_000_000), mpa_q(100))];
    let fail_est = cumulative_fatigue_damage(&fail_blocks, &ref_s, &ref_n, 3).expect("D=1");
    assert_eq!(fail_est.total_damage.value, ri(1));
    assert!(fail_est.failure_predicted);

    emit_law(
        "d10_damage_half_plus_sixteenth",
        "Cumulative fatigue damage",
        "frob_conformance::compendium::d10::cumulative_fatigue_damage",
        true,
        "D = 1/2 + 1/16 = 9/16 (0.5625); high-load share = 1/9 (11.1%) from 1/1001 cycles [Estimated]".into(),
        "0.5 + 0.0625 = 0.5625, share 1/9, Estimated".into(),
        None,
        Some("1"),
    );
}

#[test]
fn d10_basquin_life_scaling() {
    // Five times the stress amplitude divides cycle capacity by 5^3 = 125 for m = 3.
    let ref_s = mpa_q(100);
    let ref_n = cycles_q(2_000_000);

    let base = basquin_cycles_to_failure(&mpa_q(100), &ref_s, &ref_n, 3).expect("base N(S)");
    let five_x = basquin_cycles_to_failure(&mpa_q(500), &ref_s, &ref_n, 3).expect("5x N(5S)");

    assert_eq!(base.evidence_class, "Estimated");
    assert_eq!(five_x.evidence_class, "Estimated");
    assert_eq!(base.cycles_to_failure, cycles_q(2_000_000));
    assert_eq!(five_x.cycles_to_failure, cycles_q(16_000));
    assert_eq!(
        &base.cycles_to_failure.value / &five_x.cycles_to_failure.value,
        ri(125),
        "5x amplitude with m=3 must divide cycle capacity by 125"
    );

    emit_law(
        "d10_basquin_life_scaling",
        "Cumulative fatigue damage",
        "frob_conformance::compendium::d10::cumulative_fatigue_damage",
        true,
        "N(100 MPa)=2000000, N(500 MPa)=16000, ratio=125 [Estimated]".into(),
        "N(S)/N(5S) = 5^3 = 125".into(),
        None,
        Some("cycles"),
    );
}

#[test]
fn d10_rainflow_residue_window_split() {
    // Residue KA: history [0, 10, 0] split into [0, 10] and [10, 0] holds 1 full cycle of range 10.
    let whole = [mpa_q(0), mpa_q(10), mpa_q(0)];
    let w1 = [mpa_q(0), mpa_q(10)];
    let w2 = [mpa_q(10), mpa_q(0)];

    let (whole_bins, whole_res) =
        rainflow_whole_history_bruteforce(&whole).expect("whole-history rainflow");
    assert_eq!(whole_bins.len(), 1);
    assert_eq!(whole_bins[0].range, mpa_q(10));
    assert_eq!(whole_bins[0].count, cycles_q(1));
    assert_eq!(whole_res, vec![mpa_q(0), mpa_q(10), mpa_q(0)]);

    let mut counter = RainflowCounter::new();
    counter.feed_window(&w1).expect("window 1");
    assert_eq!(counter.residue(), vec![mpa_q(0), mpa_q(10)]);
    counter.feed_window(&w2).expect("window 2");
    assert_eq!(counter.residue(), vec![mpa_q(0), mpa_q(10), mpa_q(0)]);

    let streamed_bins = counter.finalize_bins();
    assert_eq!(streamed_bins, whole_bins);
    assert_eq!(streamed_bins.len(), 1);
    assert_eq!(streamed_bins[0].range, mpa_q(10));
    assert_eq!(streamed_bins[0].count, cycles_q(1));

    emit_law(
        "d10_rainflow_residue_window_split",
        "Cumulative fatigue damage",
        "frob_conformance::compendium::d10::cumulative_fatigue_damage",
        true,
        "[0,10]+[10,0] with carried residue -> 1 cycle of range 10 MPa".into(),
        "1 full cycle of range 10 MPa".into(),
        None,
        Some("cycles"),
    );
}

#[test]
fn d10_rainflow_windows_equal_whole_history() {
    // Deterministic seeded PRNG (xorshift64) testing 60 varied load histories across both
    // disjoint and overlapping multi-window splits against the independent whole-history batch counter.
    let mut state: u64 = 0x05EE_DD10_2026_1130;
    let mut next_u64 = || -> u64 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };

    for trial in 0..60 {
        let len = 5 + (next_u64() as usize % 45);
        let history: Vec<QtyQ> = (0..len)
            .map(|_| {
                let raw = (next_u64() % 21) as i64 - 10;
                mpa_q(raw)
            })
            .collect();

        let (batch_bins, batch_res) =
            rainflow_whole_history_bruteforce(&history).expect("batch rainflow");

        // Split into 2..=6 disjoint windows.
        let n_win = 2 + (next_u64() as usize % 5);
        let mut disjoint_counter = RainflowCounter::new();
        let mut overlap_counter = RainflowCounter::new();
        let chunk = (len / n_win).max(1);
        let mut pos = 0usize;
        while pos < len {
            let end = (pos + chunk).min(len);
            disjoint_counter
                .feed_window(&history[pos..end])
                .expect("disjoint window");
            let ov_end = (end + 1).min(len);
            overlap_counter
                .feed_window(&history[pos..ov_end])
                .expect("overlap window");
            pos = end;
        }

        assert_eq!(
            disjoint_counter.finalize_bins(),
            batch_bins,
            "disjoint window rainflow mismatch on trial {trial}"
        );
        assert_eq!(
            disjoint_counter.residue(),
            batch_res,
            "disjoint window residue mismatch on trial {trial}"
        );
        assert_eq!(
            overlap_counter.finalize_bins(),
            batch_bins,
            "overlapping window rainflow mismatch on trial {trial}"
        );
        assert_eq!(
            overlap_counter.residue(),
            batch_res,
            "overlapping window residue mismatch on trial {trial}"
        );
    }

    emit_law(
        "d10_rainflow_windows_equal_whole_history",
        "Cumulative fatigue damage",
        "frob_conformance::compendium::d10::cumulative_fatigue_damage",
        true,
        "60/60 random load histories exact match (disjoint + overlapping windows vs batch)".into(),
        "windowed rainflow with carried residues == whole-history batch count".into(),
        None,
        Some("cycles"),
    );
}

#[test]
fn d10_dropped_residue_counts_none() {
    let w1 = [mpa_q(0), mpa_q(10)];
    let w2 = [mpa_q(10), mpa_q(0)];
    let windows: [&[QtyQ]; 2] = [&w1, &w2];

    let dropped_bins =
        rainflow_windows_dropping_residues(&windows).expect("dropped-residue counter");
    assert!(
        dropped_bins.is_empty(),
        "dropping residues at window ends on [0, 10] + [10, 0] must count zero cycles"
    );

    // Contrast with carried-residue counter on the exact same windows.
    let mut carried = RainflowCounter::new();
    carried.feed_window(&w1).expect("w1");
    carried.feed_window(&w2).expect("w2");
    let carried_bins = carried.finalize_bins();
    assert_eq!(carried_bins.len(), 1);
    assert_eq!(carried_bins[0].count, cycles_q(1));
    assert_ne!(dropped_bins, carried_bins);

    emit_nc(
        "d10_dropped_residue_counts_none",
        "Cumulative fatigue damage",
        "frob_conformance::compendium::d10::cumulative_fatigue_damage",
        true,
        "dropped-residue counter returned 0 cycles vs carried-residue 1 cycle of range 10 MPa"
            .into(),
        "dropping residues at window ends counts none".into(),
        None,
        Some("cycles"),
    );
}

// ============================================================================
// Row 4: Tolerance stacks and allocation
// ============================================================================

#[test]
fn d10_tolerance_statistical_allocation() {
    let specs = [
        ToleranceSpec {
            sensitivity: QtyF::new(1.0, Unit::Dimensionless),
            cost_weight: QtyF::new(1.0, Unit::CostWeight),
        },
        ToleranceSpec {
            sensitivity: QtyF::new(1.0, Unit::Dimensionless),
            cost_weight: QtyF::new(8.0, Unit::CostWeight),
        },
    ];
    let limit = QtyF::new(0.1, Unit::LengthMm);

    let alloc =
        allocate_tolerances(StackModel::Statistical, &specs, &limit).expect("statistical alloc");

    // Exact closed form: t1 = 0.1 / sqrt(5) ~ 0.04472136 mm, t2 = 2 * t1 ~ 0.08944272 mm,
    // optimal cost = 50 * sqrt(5) ~ 111.80339887.
    let t1_exact = 0.1 / 5.0_f64.sqrt();
    let t2_exact = 2.0 * t1_exact;
    let cost_exact = 50.0 * 5.0_f64.sqrt();

    assert!((alloc.tolerances[0].value - t1_exact).abs() < 1e-12);
    assert!((alloc.tolerances[1].value - t2_exact).abs() < 1e-12);
    assert!((alloc.tolerances[0].value - 0.0447).abs() < 1e-4);
    assert!((alloc.tolerances[1].value - 0.0894).abs() < 1e-4);
    assert!((alloc.tolerances[1].value / alloc.tolerances[0].value - 2.0).abs() < 1e-12);
    assert!((alloc.achieved_stack.value - limit.value).abs() < 1e-12);
    assert!((alloc.total_cost.value - cost_exact).abs() < 1e-9);

    // Numerical optimality law: no feasible perturbation on the stack boundary lowers cost.
    for delta in [-1e-3, -1e-4, -1e-5, 1e-5, 1e-4, 1e-3] {
        let t1_p = t1_exact + delta;
        let t2_p = (limit.value * limit.value - t1_p * t1_p).sqrt();
        let pert = [
            QtyF::new(t1_p, Unit::LengthMm),
            QtyF::new(t2_p, Unit::LengthMm),
        ];
        let st = evaluate_tolerance_stack(StackModel::Statistical, &specs, &pert).unwrap();
        assert!((st.value - limit.value).abs() < 1e-12);
        let c_p = evaluate_allocation_cost(&specs, &pert).unwrap();
        assert!(
            c_p.value > alloc.total_cost.value,
            "feasible perturbation delta={delta} must strictly increase cost ({} vs {})",
            c_p.value,
            alloc.total_cost.value
        );
    }

    emit_law(
        "d10_tolerance_statistical_allocation",
        "Tolerance stacks and allocation",
        "frob_conformance::compendium::d10::allocate_tolerances",
        true,
        format!(
            "t=({:.6}, {:.6}) mm, ratio=2.0, stack={:.6} mm, cost={:.4}",
            alloc.tolerances[0].value,
            alloc.tolerances[1].value,
            alloc.achieved_stack.value,
            alloc.total_cost.value
        ),
        "0.0447 mm and 0.0894 mm (1:2 ratio), stack=0.1 mm, cost=111.8034".into(),
        Some("1e-6 mm"),
        Some("mm"),
    );
}

#[test]
fn d10_tolerance_worst_case_allocation() {
    // Weights 1 and 8 with equal sensitivities: t_i proportional to (k_i / |a_i|)^(1/2) => ratio 1 : 2*sqrt(2).
    let specs = [
        ToleranceSpec {
            sensitivity: QtyF::new(1.0, Unit::Dimensionless),
            cost_weight: QtyF::new(1.0, Unit::CostWeight),
        },
        ToleranceSpec {
            sensitivity: QtyF::new(1.0, Unit::Dimensionless),
            cost_weight: QtyF::new(8.0, Unit::CostWeight),
        },
    ];
    let limit = QtyF::new(0.1, Unit::LengthMm);

    let alloc =
        allocate_tolerances(StackModel::WorstCase, &specs, &limit).expect("worst-case alloc");

    let expected_ratio = 2.0 * 2.0_f64.sqrt(); // sqrt(8)
    let ratio = alloc.tolerances[1].value / alloc.tolerances[0].value;
    assert!((ratio - expected_ratio).abs() < 1e-12);
    assert!((alloc.achieved_stack.value - limit.value).abs() < 1e-12);

    // Feasible perturbations along t1 + t2 = 0.1 must strictly increase cost.
    for delta in [-1e-3, -1e-4, 1e-4, 1e-3] {
        let pert = [
            QtyF::new(alloc.tolerances[0].value + delta, Unit::LengthMm),
            QtyF::new(alloc.tolerances[1].value - delta, Unit::LengthMm),
        ];
        let st = evaluate_tolerance_stack(StackModel::WorstCase, &specs, &pert).unwrap();
        assert!((st.value - limit.value).abs() < 1e-12);
        let c_p = evaluate_allocation_cost(&specs, &pert).unwrap();
        assert!(c_p.value > alloc.total_cost.value);
    }

    emit_law(
        "d10_tolerance_worst_case_allocation",
        "Tolerance stacks and allocation",
        "frob_conformance::compendium::d10::allocate_tolerances",
        true,
        format!(
            "t2/t1={ratio:.12}, stack={:.6} mm, cost={:.4}",
            alloc.achieved_stack.value, alloc.total_cost.value
        ),
        format!("ratio 1 : 2*sqrt(2) = {expected_ratio:.12}, stack=0.1 mm"),
        Some("1e-6 mm"),
        Some("mm"),
    );
}

#[test]
fn d10_equal_tolerances_cost_more() {
    let specs = [
        ToleranceSpec {
            sensitivity: QtyF::new(1.0, Unit::Dimensionless),
            cost_weight: QtyF::new(1.0, Unit::CostWeight),
        },
        ToleranceSpec {
            sensitivity: QtyF::new(1.0, Unit::Dimensionless),
            cost_weight: QtyF::new(8.0, Unit::CostWeight),
        },
    ];
    let limit = QtyF::new(0.1, Unit::LengthMm);

    let opt = allocate_tolerances(StackModel::Statistical, &specs, &limit).expect("optimal alloc");
    let equal =
        equal_tolerances_for_stack(StackModel::Statistical, &specs, &limit).expect("equal alloc");

    // Equal tolerances: 0.1 / sqrt(2) ~ 0.0707 mm each, cost 90*sqrt(2) ~ 127.2792 vs 111.8034.
    assert!((equal.tolerances[0].value - 0.07071067811865475).abs() < 1e-12);
    assert!((equal.tolerances[1].value - 0.07071067811865475).abs() < 1e-12);
    assert!((equal.achieved_stack.value - limit.value).abs() < 1e-12);
    assert!((equal.total_cost.value - 90.0 * 2.0_f64.sqrt()).abs() < 1e-9);
    assert!(
        equal.total_cost.value > opt.total_cost.value + 15.0,
        "equal tolerances ({}) must cost strictly more than optimal allocation ({})",
        equal.total_cost.value,
        opt.total_cost.value
    );

    emit_nc(
        "d10_equal_tolerances_cost_more",
        "Tolerance stacks and allocation",
        "frob_conformance::compendium::d10::allocate_tolerances",
        true,
        format!(
            "equal(0.0707 mm) cost={:.2} > optimal(0.0447, 0.0894 mm) cost={:.2}",
            equal.total_cost.value, opt.total_cost.value
        ),
        "equal tolerances cost 127.3 > optimal 111.8".into(),
        Some("1e-6 mm"),
        Some("cost/mm"),
    );
}

#[test]
fn d10_zero_sensitivity_flagged() {
    let specs = [
        ToleranceSpec {
            sensitivity: QtyF::new(1.0, Unit::Dimensionless),
            cost_weight: QtyF::new(1.0, Unit::CostWeight),
        },
        ToleranceSpec {
            sensitivity: QtyF::new(0.0, Unit::Dimensionless),
            cost_weight: QtyF::new(4.0, Unit::CostWeight),
        },
    ];
    let limit = QtyF::new(0.1, Unit::LengthMm);

    for model in [StackModel::Statistical, StackModel::WorstCase] {
        let err = allocate_tolerances(model, &specs, &limit).expect_err(
            "zero first-order sensitivity must be flagged rather than dividing by zero",
        );
        match err {
            AllocationError::ZeroFirstOrderSensitivity { index, guidance } => {
                assert_eq!(index, 1);
                assert!(
                    guidance.contains("second-order"),
                    "guidance must note need for second-order term, got: {guidance}"
                );
            }
            other => panic!("expected ZeroFirstOrderSensitivity, got {other:?}"),
        }
    }

    emit_law(
        "d10_zero_sensitivity_flagged",
        "Tolerance stacks and allocation",
        "frob_conformance::compendium::d10::allocate_tolerances",
        true,
        "ZeroFirstOrderSensitivity(index=1, second-order guidance) on both Statistical and WorstCase".into(),
        "zero first-order sensitivity flagged as needing second-order term".into(),
        None,
        None,
    );
}

// ============================================================================
// Cross-cutting AC4: Dimensional homogeneity across all 4 oracles
// ============================================================================

#[test]
fn d10_dimensions_homogeneous() {
    // 1. Adding stress to cycle count is refused.
    let stress = mpa_q(100);
    let cyc = cycles_q(1_000);
    assert_eq!(
        stress.try_add(&cyc),
        Err(DimError::UnitMismatch {
            op: "add",
            lhs: Unit::StressMpa,
            rhs: Unit::Cycles,
        })
    );

    // 2. Adding length to cost weight is refused.
    let len = QtyF::new(0.1, Unit::LengthMm);
    let weight = QtyF::new(8.0, Unit::CostWeight);
    assert_eq!(
        len.try_add(&weight),
        Err(DimError::UnitMismatch {
            op: "add",
            lhs: Unit::LengthMm,
            rhs: Unit::CostWeight,
        })
    );

    // 3. Every oracle checks input units and stamps output units:
    // Row 1 refuses wrong load unit.
    let r1_err = two_spring_compliance_sensitivity(
        &QtyQ::new(ri(1), Unit::LengthMm), // wrong: expected ForceN
        &QtyQ::new(ri(4), Unit::StiffnessNPerMm),
        &QtyQ::new(ri(5), Unit::StiffnessNPerMm),
        &QtyQ::new(r(1, 2), Unit::Dimensionless),
        &QtyQ::new(r(1, 2), Unit::Dimensionless),
        3,
    )
    .expect_err("Row 1 must refuse LengthMm as ForceN");
    assert!(matches!(
        r1_err,
        DimError::UnexpectedUnit {
            field: "load",
            expected: Unit::ForceN,
            found: Unit::LengthMm,
        }
    ));

    // Row 2 refuses wrong stress unit.
    let r2_err = two_bar_truss_volume(
        &QtyF::new(1000.0, Unit::ForceN),
        &QtyF::new(200.0, Unit::LengthMm),
        &QtyF::new(100.0, Unit::Cycles), // wrong: expected StressMpa
        &QtyF::new(FRAC_PI_4, Unit::AngleRad),
    )
    .expect_err("Row 2 must refuse Cycles as StressMpa");
    assert!(matches!(
        r2_err,
        DimError::UnexpectedUnit {
            field: "sigma_allow",
            expected: Unit::StressMpa,
            found: Unit::Cycles,
        }
    ));

    // Row 3 refuses swapped Cycles / StressMpa arguments.
    let r3_err = cumulative_fatigue_damage(
        &[(mpa_q(100), cycles_q(1000))], // swapped!
        &mpa_q(100),
        &cycles_q(2_000_000),
        3,
    )
    .expect_err("Row 3 must refuse StressMpa where Cycles is required");
    assert!(matches!(
        r3_err,
        DimError::UnexpectedUnit {
            field: "cycle_count",
            expected: Unit::Cycles,
            found: Unit::StressMpa,
        }
    ));

    // Row 4 refuses CostWeight passed as stack_limit (LengthMm).
    let valid_specs = [ToleranceSpec {
        sensitivity: QtyF::new(1.0, Unit::Dimensionless),
        cost_weight: QtyF::new(1.0, Unit::CostWeight),
    }];
    let r4_err = allocate_tolerances(
        StackModel::Statistical,
        &valid_specs,
        &QtyF::new(0.1, Unit::CostWeight),
    )
    .expect_err("Row 4 must refuse CostWeight as LengthMm");
    assert!(matches!(
        r4_err,
        AllocationError::Dim(DimError::UnexpectedUnit {
            field: "stack_limit",
            expected: Unit::LengthMm,
            found: Unit::CostWeight,
        })
    ));

    // Verify outputs of all 4 oracles carry expected physical units.
    let out1 = two_spring_compliance_sensitivity(
        &QtyQ::new(ri(1), Unit::ForceN),
        &QtyQ::new(ri(4), Unit::StiffnessNPerMm),
        &QtyQ::new(ri(5), Unit::StiffnessNPerMm),
        &QtyQ::new(r(1, 2), Unit::Dimensionless),
        &QtyQ::new(r(1, 2), Unit::Dimensionless),
        3,
    )
    .unwrap();
    assert_eq!(out1.compliance.unit, Unit::ComplianceNmm);
    assert_eq!(out1.total_displacement.unit, Unit::LengthMm);
    assert_eq!(out1.sensitivities[0].unit, Unit::ComplianceNmm);

    let out2 = two_bar_truss_volume(
        &QtyF::new(1000.0, Unit::ForceN),
        &QtyF::new(200.0, Unit::LengthMm),
        &QtyF::new(100.0, Unit::StressMpa),
        &QtyF::new(FRAC_PI_4, Unit::AngleRad),
    )
    .unwrap();
    assert_eq!(out2.bar_force.unit, Unit::ForceN);
    assert_eq!(out2.bar_length.unit, Unit::LengthMm);
    assert_eq!(out2.bar_area.unit, Unit::AreaMm2);
    assert_eq!(out2.total_volume.unit, Unit::VolumeMm3);

    let out3 = cumulative_fatigue_damage(
        &[(cycles_q(1000), mpa_q(100))],
        &mpa_q(100),
        &cycles_q(2_000_000),
        3,
    )
    .unwrap();
    assert_eq!(out3.total_damage.unit, Unit::Dimensionless);

    let out4 = allocate_tolerances(
        StackModel::Statistical,
        &valid_specs,
        &QtyF::new(0.1, Unit::LengthMm),
    )
    .unwrap();
    assert_eq!(out4.tolerances[0].unit, Unit::LengthMm);
    assert_eq!(out4.achieved_stack.unit, Unit::LengthMm);
    assert_eq!(out4.total_cost.unit, Unit::CostPerMm);

    // Same-unit addition works cleanly.
    assert_eq!(
        mpa_q(100).try_add(&mpa_q(50)).unwrap(),
        QtyQ::new(ri(150), Unit::StressMpa)
    );
    assert_eq!(
        QtyF::new(0.1, Unit::LengthMm)
            .try_add(&QtyF::new(0.2, Unit::LengthMm))
            .unwrap()
            .unit,
        Unit::LengthMm
    );

    emit_law(
        "d10_dimensions_homogeneous",
        "Compliance sensitivity",
        "frob_conformance::compendium::d10::two_spring_compliance_sensitivity",
        true,
        "all 4 D.10 oracles carry units; StressMpa+Cycles and LengthMm+CostWeight refused".into(),
        "every oracle dimensioned; incompatible unit additions refused".into(),
        None,
        None,
    );
}

#![deny(unsafe_code)]

//! Unit and conformance tests for the analytic exposure-integration pilot
//! (`N20a-25`, `PILOT-SENSE-01`, §20.7, `KILL-EXPOSURE`).

use std::fs;

use frob_core::id::hash_blob;

use frob_conformance::e2e::json::{JsonValue, parse_strict};

use frob_conformance::pilots::exposure::{
    CellMetrics, DEFAULT_EXPOSURES_MS, DEFAULT_PHASES, EXPOSURE_COST_LIMIT, EXPOSURE_KILL_GATE,
    EXPOSURE_PILOT_ID, EXPOSURE_PROTOCOL_PATH, ExposureSweepConfig, FourSampleMode,
    MovingBarFixture, NoiseScales, PilotVerdict, band_width_px, candidate_cost_estimate,
    evaluate_falsifier, expected_mixed_count, render_receipt_json, run_pilot, sample_cell,
};
use frob_conformance::pilots::{
    PilotStatus, check_printout_matches, effective_status, fundable_bead_at, load_register,
    workspace_root,
};

#[test]
fn band_width_formula() {
    let fixture = MovingBarFixture::default();
    let b_01 = band_width_px(fixture.focal_px, 0.1, 0.010, fixture.z1_m);
    let b_10 = band_width_px(fixture.focal_px, 1.0, 0.010, fixture.z1_m);
    let b_30 = band_width_px(fixture.focal_px, 3.0, 0.010, fixture.z1_m);

    assert!((b_01 - 0.6).abs() < 1.0e-12, "expected 0.6 px, got {b_01}");
    assert!((b_10 - 6.0).abs() < 1.0e-12, "expected 6.0 px, got {b_10}");
    assert!(
        (b_30 - 18.0).abs() < 1.0e-12,
        "expected 18.0 px, got {b_30}"
    );
}

#[test]
fn midpoint_never_mixed() {
    let cfg = ExposureSweepConfig::default();
    let static_cell = sample_cell(
        &cfg.fixture,
        0.0,
        10.0,
        DEFAULT_PHASES,
        FourSampleMode::Honest,
    );
    assert_eq!(static_cell.midpoint_mixed_px, 0.0);
    assert_eq!(static_cell.midpoint_mask_fraction, 0.0);

    for &exp_ms in &cfg.exposures_ms {
        for &v in &cfg.speeds_m_s {
            let cell = sample_cell(
                &cfg.fixture,
                v,
                exp_ms,
                DEFAULT_PHASES,
                FourSampleMode::Honest,
            );
            assert_eq!(
                cell.midpoint_mixed_px, 0.0,
                "midpoint sampler must produce zero mixed pixels at v={v}, t={exp_ms}ms"
            );
            assert_eq!(cell.midpoint_mask_fraction, 0.0);
        }
    }
}

#[test]
fn four_sample_mixed_count() {
    let fixture = MovingBarFixture::default();
    let cell = sample_cell(&fixture, 1.0, 10.0, DEFAULT_PHASES, FourSampleMode::Honest);
    let expected = expected_mixed_count(6.0, 4);
    assert!(
        (expected - 9.0).abs() < 1.0e-12,
        "expected 2 * 6 * 3/4 = 9.0, got {expected}"
    );
    assert!(
        (cell.four_sample_mixed_px - 9.0).abs() <= 1.0,
        "expected 9 +/- 1 mixed pixels per row at v=1 m/s, t=10 ms; got {}",
        cell.four_sample_mixed_px
    );
    // Averaged over 64 uniform sub-pixel phases, two edges with B=6 yields 9.000 exactly.
    assert!(
        (cell.four_sample_mixed_px - 9.0).abs() < 1.0e-9,
        "expected exact phase-averaged 9.0 mixed pixels, got {}",
        cell.four_sample_mixed_px
    );
}

#[test]
fn static_scene_no_difference() {
    let fixture = MovingBarFixture::default();
    for &exp_ms in &DEFAULT_EXPOSURES_MS {
        let cell = sample_cell(
            &fixture,
            0.0,
            exp_ms,
            DEFAULT_PHASES,
            FourSampleMode::Honest,
        );
        assert_eq!(cell.band_width_px, 0.0);
        assert_eq!(cell.midpoint_depth_error_m, 0.0);
        assert_eq!(cell.four_sample_depth_error_m, 0.0);
        assert_eq!(cell.midpoint_mixed_px, 0.0);
        assert_eq!(cell.four_sample_mixed_px, 0.0);
        assert_eq!(cell.depth_error_diff_m, 0.0);
        assert_eq!(cell.mask_fraction_diff, 0.0);
    }
}

fn synthetic_cell(depth_diff: f64, mask_diff: f64) -> CellMetrics {
    CellMetrics {
        speed_m_s: 1.0,
        exposure_ms: 8.0,
        band_width_px: 4.8,
        expected_four_mixed_px: 7.2,
        midpoint_depth_error_m: depth_diff,
        midpoint_mixed_px: 0.0,
        midpoint_mask_fraction: 0.0,
        four_sample_depth_error_m: 0.0,
        four_sample_mixed_px: mask_diff * 640.0,
        four_sample_mask_fraction: mask_diff,
        two_sample_mixed_px: mask_diff * 640.0 * (2.0 / 3.0),
        depth_error_diff_m: depth_diff,
        mask_fraction_diff: mask_diff,
    }
}

#[test]
fn falsifier_rule_table() {
    let noise = NoiseScales::default();

    // Both depth error difference and mask fraction difference strictly below noise -> do not build.
    let below_both = vec![
        synthetic_cell(noise.sigma_z_m * 0.25, noise.static_mask_variation * 0.25),
        synthetic_cell(noise.sigma_z_m * 0.99, noise.static_mask_variation * 0.99),
    ];
    let verdict_below = evaluate_falsifier(&below_both, &noise);
    assert_eq!(verdict_below, PilotVerdict::DoNotBuild);
    assert_eq!(verdict_below.as_str(), "do not build");
    assert_eq!(verdict_below.register_status(), PilotStatus::FalsifierHolds);

    // Depth difference exceeds sigma_z while mask stays below variation -> build.
    let depth_exceeds = vec![
        synthetic_cell(noise.sigma_z_m * 0.1, noise.static_mask_variation * 0.1),
        synthetic_cell(noise.sigma_z_m * 1.05, noise.static_mask_variation * 0.1),
    ];
    let verdict_depth = evaluate_falsifier(&depth_exceeds, &noise);
    assert_eq!(verdict_depth, PilotVerdict::Build);
    assert_eq!(verdict_depth.as_str(), "build");
    assert_eq!(
        verdict_depth.register_status(),
        PilotStatus::FalsifierRejected
    );

    // Mask difference exceeds static variation while depth stays below sigma_z -> build.
    let mask_exceeds = vec![
        synthetic_cell(noise.sigma_z_m * 0.1, noise.static_mask_variation * 0.1),
        synthetic_cell(noise.sigma_z_m * 0.1, noise.static_mask_variation * 1.05),
    ];
    assert_eq!(
        evaluate_falsifier(&mask_exceeds, &noise),
        PilotVerdict::Build
    );

    // Both exceed noise -> build.
    let both_exceed = vec![synthetic_cell(
        noise.sigma_z_m * 2.0,
        noise.static_mask_variation * 2.0,
    )];
    assert_eq!(
        evaluate_falsifier(&both_exceed, &noise),
        PilotVerdict::Build
    );
}

#[test]
fn cost_estimate_candidate_fraction() {
    let cost = candidate_cost_estimate("worked_10ms_v3_b18", 640, 2, 18.0);
    assert_eq!(cost.b_max_ceil_px, 18);
    assert_eq!(cost.candidate_pixels, 74);
    assert!(
        (cost.candidate_fraction - (74.0 / 640.0)).abs() < 1.0e-12,
        "expected 74/640 = 0.115625 (11.6%), got {}",
        cost.candidate_fraction
    );
    assert!(
        ((cost.candidate_fraction * 100.0) - 11.5625).abs() < 1.0e-9,
        "expected 11.5625%, got {}%",
        cost.candidate_fraction * 100.0
    );
    assert!(
        (cost.four_subinstant_extra_fraction - 0.4625).abs() < 1.0e-12,
        "expected +46.25% (+46.3%) for J=4, got {}",
        cost.four_subinstant_extra_fraction
    );
    assert!(
        (cost.two_subinstant_extra_fraction - 0.23125).abs() < 1.0e-12,
        "expected +23.125% (+23.1%) for J=2, got {}",
        cost.two_subinstant_extra_fraction
    );
    assert!(cost.four_subinstant_extra_fraction > EXPOSURE_COST_LIMIT);
    assert!(cost.two_subinstant_extra_fraction <= EXPOSURE_COST_LIMIT);
}

#[test]
#[allow(clippy::print_stdout)]
fn full_sweep_matches_closed_form_and_verdict() {
    let cfg = ExposureSweepConfig::default();
    let report = run_pilot(&cfg, FourSampleMode::Honest);

    assert_eq!(report.cells.len(), 36);
    assert_eq!(report.worked_10ms.len(), 3);

    // Worked 10 ms closed forms: 0.6, 6, 18 px.
    assert!((report.worked_10ms[0].band_width_px - 0.6).abs() < 1.0e-12);
    assert!((report.worked_10ms[1].band_width_px - 6.0).abs() < 1.0e-12);
    assert!((report.worked_10ms[2].band_width_px - 18.0).abs() < 1.0e-12);

    // Every cell with B >= 2 must match 2 * B * (3/4) within 10%.
    let mut b_ge_2_count = 0usize;
    for cell in &report.cells {
        if cell.band_width_px >= 2.0 {
            b_ge_2_count += 1;
            let theory = expected_mixed_count(cell.band_width_px, 4);
            let rel_err = (cell.four_sample_mixed_px - theory).abs() / theory;
            assert!(
                rel_err <= 0.10,
                "B={:.3} px at v={:.4}, t={}ms: simulated mixed={:.4} vs theory={:.4} (rel_err={:.4} > 0.10)",
                cell.band_width_px,
                cell.speed_m_s,
                cell.exposure_ms,
                cell.four_sample_mixed_px,
                theory,
                rel_err
            );
        }
    }
    assert!(b_ge_2_count >= 15, "expected >= 15 cells with B >= 2");

    assert_eq!(report.verdict, PilotVerdict::Build);
    assert_eq!(
        report.verdict.register_status(),
        PilotStatus::FalsifierRejected
    );
    assert!(report.max_depth_error_diff_m > cfg.noise.sigma_z_m);
    assert!(report.max_mask_fraction_diff > cfg.noise.static_mask_variation);
    assert!(report.cells_exceeding_sigma_z > 0);
    assert!(report.cells_exceeding_sigma_mask > 0);

    // Emit structured summary line when run with `--nocapture` by `scripts/e2e/pilot_exposure.sh`.
    println!(
        "PILOT_EXPOSURE_SUMMARY pilot={} verdict={} status={} cells={} max_depth_diff_m={:.6} sigma_z_m={:.6} max_mask_diff={:.6} sigma_mask={:.6} worked_b18_j2={:.6} worked_b18_j4={:.6}",
        EXPOSURE_PILOT_ID,
        report.verdict.as_str(),
        report.verdict.register_status().as_str(),
        report.cells.len(),
        report.max_depth_error_diff_m,
        cfg.noise.sigma_z_m,
        report.max_mask_fraction_diff,
        cfg.noise.static_mask_variation,
        report.worked_cost.two_subinstant_extra_fraction,
        report.worked_cost.four_subinstant_extra_fraction
    );
}

#[test]
fn negative_control_planted_midpoint_returns_do_not_build() {
    let cfg = ExposureSweepConfig::default();
    let planted = run_pilot(&cfg, FourSampleMode::PlantedMidpoint);

    assert_eq!(planted.max_depth_error_diff_m, 0.0);
    assert_eq!(planted.max_mask_fraction_diff, 0.0);
    assert_eq!(planted.cells_exceeding_sigma_z, 0);
    assert_eq!(planted.cells_exceeding_sigma_mask, 0);
    assert!(
        planted
            .cells
            .iter()
            .all(|c| c.four_sample_mixed_px == 0.0 && c.depth_error_diff_m == 0.0)
    );
    assert_eq!(
        planted.verdict,
        PilotVerdict::DoNotBuild,
        "planted four-sample-at-midpoint defect must be indistinguishable from midpoint and return `do not build`"
    );
    assert_eq!(
        planted.verdict.register_status(),
        PilotStatus::FalsifierHolds
    );
}

#[test]
fn committed_pilot_record_protocol_receipt_and_funding_valid() {
    let root = workspace_root();
    let reg = load_register(&root).expect("live pilots.toml must validate");
    let rec = reg
        .get(EXPOSURE_PILOT_ID)
        .expect("PILOT-SENSE-01 must be registered in pilots.toml");

    assert_eq!(rec.bead, "N20a-25");
    assert_eq!(rec.work_package, "WP-49");
    assert_eq!(rec.gated_beads, vec!["N20a-26".to_owned()]);
    assert_eq!(rec.fallback.kill_gate, EXPOSURE_KILL_GATE);
    assert_eq!(rec.protocol.path, EXPOSURE_PROTOCOL_PATH);
    assert_eq!(rec.status, PilotStatus::FalsifierRejected);
    assert_eq!(
        effective_status(rec, Some(&root), None),
        PilotStatus::FalsifierRejected,
        "protocol digest must remain valid and non-void"
    );

    // Protocol document must exist, match frozen BLAKE3, and freeze N20a-27's KILL-EXPOSURE rule.
    let proto_bytes =
        fs::read(root.join(EXPOSURE_PROTOCOL_PATH)).expect("read frozen protocol markdown");
    let proto_hash = format!("blake3:{}", hash_blob(&proto_bytes).to_hex());
    assert_eq!(rec.protocol.blake3, proto_hash);

    let proto_text = std::str::from_utf8(&proto_bytes).expect("protocol UTF-8");
    for required_clause in [
        "KILL-EXPOSURE",
        "N20a-27",
        "no mask statistic changed",
        "cost above 25%",
        "not-fired",
        "Re-arming",
        "Midpoint sampling",
    ] {
        assert!(
            proto_text.contains(required_clause),
            "frozen protocol must cover KILL-EXPOSURE clause `{required_clause}`"
        );
    }

    // At least one result recorded strictly after protocol registration.
    let res = rec
        .authoritative_result()
        .expect("PILOT-SENSE-01 must carry an appended [[pilot.result]]");
    assert_eq!(res.protocol_blake3, proto_hash);
    assert_eq!(res.verdict, PilotStatus::FalsifierRejected);
    assert!(!res.synthetic);
    let reg_seq: u64 = rec
        .protocol
        .ledger_seq
        .parse()
        .expect("protocol ledger_seq integer");
    let res_seq: u64 = res
        .ledger_seq
        .as_deref()
        .expect("result ledger_seq present")
        .parse()
        .expect("result ledger_seq integer");
    assert!(
        reg_seq < res_seq,
        "protocol ledger_seq ({reg_seq}) must precede result ledger_seq ({res_seq})"
    );
    assert!(
        rec.protocol.frozen <= res.date,
        "protocol frozen date ({}) must precede or equal result date ({})",
        rec.protocol.frozen,
        res.date
    );

    // Committed receipt file must exist, match BLAKE3 digest, and match fresh D0 recomputation.
    let rel_receipt = res
        .receipt_rel_path()
        .expect("result receipt must be valid blake3:<hex>");
    let committed_receipt =
        fs::read_to_string(root.join(&rel_receipt)).expect("read committed pilot receipt JSON");
    let committed_hash = format!(
        "blake3:{}",
        hash_blob(committed_receipt.as_bytes()).to_hex()
    );
    assert_eq!(res.receipt, committed_hash);

    let fresh = run_pilot(&ExposureSweepConfig::default(), FourSampleMode::Honest);
    let fresh_json = render_receipt_json(&fresh, &proto_hash);
    let fresh_json_2 = render_receipt_json(&fresh, &proto_hash);
    assert_eq!(
        fresh_json, fresh_json_2,
        "render_receipt_json must be D0 bit-identical across runs"
    );

    let committed_val = parse_strict(&committed_receipt).expect("parse committed receipt JSON");
    let fresh_val = parse_strict(&fresh_json).expect("parse fresh receipt JSON");
    for key in [
        "schema",
        "pilot_id",
        "bead",
        "work_package",
        "kill_gate",
        "protocol_path",
        "protocol_blake3",
        "site",
        "verdict",
        "register_status",
    ] {
        assert_eq!(
            committed_val.get(key).and_then(JsonValue::as_str),
            fresh_val.get(key).and_then(JsonValue::as_str),
            "receipt field `{key}` must match fresh recomputation"
        );
    }
    let committed_sweep = committed_val
        .get("sweep")
        .and_then(JsonValue::as_array)
        .expect("committed sweep array");
    let fresh_sweep = fresh_val
        .get("sweep")
        .and_then(JsonValue::as_array)
        .expect("fresh sweep array");
    assert_eq!(committed_sweep.len(), 36);
    assert_eq!(committed_sweep.len(), fresh_sweep.len());
    for (idx, (c_row, f_row)) in committed_sweep.iter().zip(fresh_sweep.iter()).enumerate() {
        for field in [
            "speed_m_s",
            "exposure_ms",
            "band_width_px",
            "midpoint_depth_error_m",
            "four_sample_depth_error_m",
            "four_sample_mixed_px",
            "four_sample_mask_fraction",
            "depth_error_diff_m",
            "mask_fraction_diff",
        ] {
            let cv: f64 = c_row
                .get(field)
                .and_then(JsonValue::as_num_str)
                .and_then(|s| s.parse::<f64>().ok())
                .expect("committed cell float");
            let fv: f64 = f_row
                .get(field)
                .and_then(JsonValue::as_num_str)
                .and_then(|s| s.parse::<f64>().ok())
                .expect("fresh cell float");
            assert!(
                (cv - fv).abs() <= 1.0e-5,
                "sweep[{idx}].{field} drifted: committed={cv}, fresh={fv}"
            );
        }
    }

    // Funding check: N20a-26 must be fundable under PILOT-SENSE-01.
    let funding = fundable_bead_at(&root, "N20a-26").expect("fundable_bead_at N20a-26");
    assert!(
        funding.fundable,
        "N20a-26 must be fundable after PILOT-SENSE-01 falsifier-rejected, got {:?}",
        funding
    );
    assert_eq!(funding.bead, "N20a-26");

    // Printout docs/delivery/pilots.md must match pilots.toml byte-for-byte.
    check_printout_matches(&root).expect("docs/delivery/pilots.md must stay in sync");
}

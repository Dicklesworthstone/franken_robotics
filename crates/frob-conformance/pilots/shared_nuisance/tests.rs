#![deny(unsafe_code)]

//! Unit, enclosure, negative-control, metamorphic, and register conformance tests
//! for `PILOT-NUISANCE-01` (`N25e-40`, §25.38, `GATE-AUGUR-34`).
//!
//! Run as `cargo test -p frob-conformance --test pilot_shared_nuisance`.
//! Zero `unsafe`; never deletes files or directories.

#[path = "mod.rs"]
pub mod shared_nuisance;

use std::fs;

use frob_conformance::e2e::sha256::sha256_hex;
use frob_conformance::pilots::{
    PilotSite, PilotStatus, PilotTier, check_completeness, check_printout_matches,
    fundable_bead_at, load_register, workspace_root,
};
use frob_core::id::hash_blob;

use shared_nuisance::{
    BEAD_ID, BoundSide, ENCLOSURE_TOL_N, INTEGRATED_GATE, KILL_GATE, Law, MARGIN_TOL_N,
    ModelConfig, Mutant, PILOT_ID, PRIOR_PILOT_D_SHARED_LB_N, PROTOCOL_PATH, Q_CASE_GRID,
    RADII_RAT, READING_TOL, REPORT_PATH, TAU_CASE_GRID, TIMES_RAT, TRUTH_PATH, TRUTH_SHA256_PATH,
    compute_margin_table, compute_nominal_loads, compute_probe_table, eval_exposure, eval_margin,
    eval_ratio, exp_neg_point_interval, frozen_protocol, render_receipt_json,
    render_report_markdown, render_truth_json, run_pilot, shared_margin_enclosure_with_limit,
};

#[test]
fn laws_coincide_at_r1() {
    for &q in &Q_CASE_GRID {
        for &tau in &TAU_CASE_GRID {
            for &t_rat in &TIMES_RAT {
                let t = (t_rat.0 as f64) / (t_rat.1 as f64);
                let v = eval_ratio(Law::V, 1.0, t, q, tau, Mutant::None);
                for law in [Law::P, Law::C, Law::D] {
                    let got = eval_ratio(law, 1.0, t, q, tau, Mutant::None);
                    assert!(
                        (got - v).abs() <= 1e-15,
                        "r=1 mismatch for {} at q={q}, tau={tau}, t={t}: got={got}, v={v}",
                        law.as_str()
                    );
                }
            }
        }
    }
}

#[test]
fn d_follows_p_until_quarter() {
    for &r_rat in &RADII_RAT {
        let r = (r_rat.0 as f64) / (r_rat.1 as f64);
        if r < 1.0 {
            continue;
        }
        for &q in &Q_CASE_GRID {
            for &tau in &TAU_CASE_GRID {
                for frac in [0.05, 0.10, 0.125, 0.20, 0.25] {
                    let t = frac * tau;
                    let d_val = eval_ratio(Law::D, r, t, q, tau, Mutant::None);
                    let p_val = eval_ratio(Law::P, r, t, q, tau, Mutant::None);
                    assert!(
                        (d_val - p_val).abs() <= 1e-15,
                        "D != P at r={r}, s={frac}, q={q}, tau={tau}: D={d_val}, P={p_val}"
                    );
                }
            }
        }
    }
}

#[test]
fn d_reaches_v_at_s1() {
    // At s = t/tau = 1 and r >= 1, k/4 + (1 + (1 - k)/3) * (3/4) = 1 for every k = 1/r^2.
    for &r_rat in &RADII_RAT {
        let r = (r_rat.0 as f64) / (r_rat.1 as f64);
        if r < 1.0 {
            continue;
        }
        for &tau in &TAU_CASE_GRID {
            let e_d = eval_exposure(Law::D, r, tau, tau, Mutant::None);
            let e_v = eval_exposure(Law::V, r, tau, tau, Mutant::None);
            assert!(
                (e_d - 1.0).abs() <= 1e-15 && (e_d - e_v).abs() <= 1e-15,
                "D exponent at s=1 must equal 1.0 for r={r}, tau={tau}: got {e_d}"
            );
        }
    }
}

#[test]
fn nominal_loads() {
    let nom = compute_nominal_loads(&ModelConfig::default(), Mutant::None);
    assert!(
        (nom.compact_n - 29.66).abs() < 0.005,
        "compact={}",
        nom.compact_n
    );
    assert!(
        (nom.broad_v_n - 24.72).abs() < 0.005,
        "broad_v={}",
        nom.broad_v_n
    );
    assert!(
        (nom.broad_c_n - 24.72).abs() < 0.005,
        "broad_c={}",
        nom.broad_c_n
    );
    assert!(
        (nom.broad_d_n - 24.72).abs() < 0.005,
        "broad_d={}",
        nom.broad_d_n
    );
    assert!(
        (nom.broad_p_n - 41.15).abs() < 0.005,
        "broad_p={}",
        nom.broad_p_n
    );
}

#[test]
fn margin_minima_at_corners() {
    let cfg = ModelConfig::default();
    let rows = compute_margin_table(&cfg, Mutant::None).expect("compute margin table");

    let get = |law: Law| rows.iter().find(|r| r.law == law).expect("law row");
    let v = get(Law::V);
    let c = get(Law::C);
    let d = get(Law::D);
    let p = get(Law::P);

    assert!((v.shared_grid_min_n - 4.4994).abs() <= MARGIN_TOL_N);
    assert!((v.shared_grid_min_q - 0.18).abs() <= 1e-12);
    assert!((v.shared_grid_min_tau_s - 0.9).abs() <= 1e-12);
    assert!((c.shared_grid_min_n - v.shared_grid_min_n).abs() <= 1e-12);

    assert!((d.shared_grid_min_n - 4.7240).abs() <= MARGIN_TOL_N);
    assert!((d.shared_grid_min_q - 0.18).abs() <= 1e-12);
    assert!((d.shared_grid_min_tau_s - 1.1).abs() <= 1e-12);

    assert!((p.shared_grid_min_n - (-13.0598)).abs() <= MARGIN_TOL_N);
    assert!((p.shared_grid_min_q - 0.18).abs() <= 1e-12);
    assert!((p.shared_grid_min_tau_s - 0.9).abs() <= 1e-12);
    assert!((p.shared_grid_max_n - (-10.0162)).abs() <= MARGIN_TOL_N);
    assert!(p.shared_enclosure_hi_n <= -10.015);
    // KA-978's human-facing table rounds more coarsely than the tolerance.
    for (row, shared, independent) in [
        (v, "4.50", "0.28"),
        (c, "4.50", "0.28"),
        (d, "4.72", "-0.078"),
        (p, "-13.06", "-15.08"),
    ] {
        let digits = if row.law == Law::D { 3 } else { 2 };
        assert_eq!(format!("{:.2}", row.shared_grid_min_n), shared);
        assert_eq!(
            format!("{:.digits$}", row.independent_grid_min_n),
            independent
        );
    }
    assert_eq!(format!("{:.2}", p.shared_grid_max_n), "-10.02");

    // Every enclosure provably contains and lies within 1e-3 N of the 201x201 grid extrema.
    for row in &rows {
        assert!(row.enclosure_consistent_with_grid, "{row:?}");
        assert!(row.shared_enclosure_lo_n <= row.shared_grid_min_n);
        assert!(row.shared_grid_min_n - row.shared_enclosure_lo_n <= MARGIN_TOL_N);
        assert!(row.shared_grid_max_n <= row.shared_enclosure_hi_n);
        assert!(row.shared_enclosure_hi_n - row.shared_grid_max_n <= MARGIN_TOL_N);
        assert!(
            (0.0..=MARGIN_TOL_N)
                .contains(&(row.independent_grid_min_n - row.independent_enclosure_lo_n))
        );
        assert!(
            (0.0..=MARGIN_TOL_N)
                .contains(&(row.independent_enclosure_hi_n - row.independent_grid_max_n))
        );
    }

    // D's new shared enclosure supersedes the Appendix K plan-time lower bound (>= 4.07 N).
    assert!(d.shared_enclosure_lo_n > PRIOR_PILOT_D_SHARED_LB_N);
    assert!(d.shared_enclosure_lo_n > 4.72);
}

#[test]
fn independent_extremes_sign_change_for_d() {
    let rows =
        compute_margin_table(&ModelConfig::default(), Mutant::None).expect("compute margin table");
    let get = |law: Law| rows.iter().find(|r| r.law == law).expect("law row");
    let v = get(Law::V);
    let c = get(Law::C);
    let d = get(Law::D);
    let p = get(Law::P);

    assert!((v.independent_grid_min_n - 0.2836).abs() <= MARGIN_TOL_N);
    assert!((c.independent_grid_min_n - 0.2836).abs() <= MARGIN_TOL_N);
    assert!((d.independent_grid_min_n - (-0.0776)).abs() <= MARGIN_TOL_N);
    assert!((p.independent_grid_min_n - (-15.0751)).abs() <= MARGIN_TOL_N);

    // Sign reversal under D: independent lower bound is negative while shared lower bound > 4.7 N.
    assert!(d.independent_enclosure_lo_n < 0.0);
    assert!(d.shared_enclosure_lo_n > 4.7);
}

#[test]
fn probe_gaps() {
    let probes = compute_probe_table(&ModelConfig::default(), Mutant::None);
    assert_eq!(probes.len(), 36);
    assert_eq!(probes.iter().filter(|p| p.t_s <= 0.25).count(), 18);
    assert_eq!(
        probes
            .iter()
            .filter(|p| p.t_s == 0.5 && p.separates_four_laws)
            .count(),
        3
    );

    // No candidate at dwell <= 1/4 s separates P from D.
    for pr in &probes {
        if pr.t_s <= 0.25 {
            // A witness at tau=1 suffices even for t=1/4, where some
            // smaller tau values are already past D's change of slope.
            let radius = pr.r_rat.0 as f64 / pr.r_rat.1 as f64;
            let witness = |law| eval_ratio(law, radius, pr.t_s, 0.2, 1.0, Mutant::None);
            assert!((witness(Law::D) - witness(Law::P)).abs() < 1e-15);
            assert!(pr.pd_gap_after_errors < 0.0);
            assert!(
                !pr.separates_four_laws && pr.gap_after_errors < 0.0,
                "unexpected short-dwell separation at r={}/{}, t={}/{}: gap={}",
                pr.r_rat.0,
                pr.r_rat.1,
                pr.t_rat.0,
                pr.t_rat.1,
                pr.gap_after_errors
            );
        }
    }

    let expected = [
        ((3, 2), (1, 2), 0.8206, 0.7677, 0.0129),
        ((2, 1), (1, 2), 0.8937, 0.7874, 0.0662),
        ((3, 1), (1, 2), 0.9509, 0.8019, 0.1090),
    ];
    for (r_rat, t_rat, exp_p, exp_vcd, exp_gap) in expected {
        let pr = probes
            .iter()
            .find(|p| p.r_rat == r_rat && p.t_rat == t_rat)
            .expect("probe");
        assert!(pr.separates_four_laws);
        assert!((pr.cost_s - 0.75).abs() <= 1e-12);
        assert!((pr.p_min - exp_p).abs() <= READING_TOL);
        assert!((pr.vcd_max - exp_vcd).abs() <= READING_TOL);
        assert!((pr.gap_after_errors - exp_gap).abs() <= READING_TOL);
        assert!(pr.enclosure_gap_after_errors > 0.0);
        assert!(pr.enclosure_gap_after_errors <= pr.gap_after_errors + 1e-12);
    }

    // Largest-gap tie-break at cost 0.75 s selects r = 3, gap >= 0.10.
    let report =
        run_pilot(&ModelConfig::default(), Mutant::None, "blake3:test").expect("run pilot");
    let sel = report.selected_probe.expect("selected probe");
    assert_eq!(sel.r_rat, (3, 1));
    assert_eq!(sel.t_rat, (1, 2));
    assert!(sel.gap_after_errors >= 0.10);
}

#[test]
fn cases_900() {
    let report =
        run_pilot(&ModelConfig::default(), Mutant::None, "blake3:test").expect("run pilot");
    assert!(!report.falsifier_holds, "{:?}", report.first_diff);
    assert_eq!(report.verdict, "reproduced");

    for label in [
        "four_law_r3_2_t500ms",
        "four_law_r2_t500ms",
        "four_law_r3_t500ms",
        "direct_mission_dwell",
    ] {
        let t = report
            .tallies
            .iter()
            .find(|x| x.label == label)
            .expect("tally");
        assert_eq!(t.total_cases, 900);
        assert_eq!(t.correct_total, 900, "{label}");
        assert_eq!(
            (t.v_correct, t.p_correct, t.c_correct, t.d_correct),
            (225, 225, 225, 225)
        );
    }

    // Three-law probe (r = 2, t = 125 ms) decides 675/675 on V, P, C and 0/225 on D.
    let t3 = report
        .tallies
        .iter()
        .find(|x| x.label == "three_law_r2_t125ms")
        .expect("three-law tally");
    assert_eq!(t3.v_correct + t3.p_correct + t3.c_correct, 675);
    assert_eq!(t3.d_correct, 0);
    assert_eq!(t3.d_wrong, 225);
    assert_eq!(t3.d_refusal, 0);

    // Check the actual BD-043 result, not just the targets printed in the plan.
    let reg = load_register(&workspace_root()).expect("load baseline");
    let baseline = reg
        .get("PILOT-PT-03")
        .unwrap()
        .authoritative_result()
        .unwrap();
    assert_eq!(baseline.verdict, PilotStatus::Reproduced);
    let direct = report
        .tallies
        .iter()
        .find(|t| t.label == "direct_mission_dwell")
        .unwrap();
    for (name, measured) in [
        (
            "in_class_correct",
            t3.v_correct + t3.p_correct + t3.c_correct,
        ),
        (
            "in_class_total",
            t3.total_cases - t3.d_correct - t3.d_wrong - t3.d_refusal,
        ),
        ("withheld_law_correct", t3.d_correct),
        (
            "withheld_law_total",
            t3.d_correct + t3.d_wrong + t3.d_refusal,
        ),
        ("direct_dwell_correct", direct.correct_total),
        ("total_cases", direct.total_cases),
    ] {
        let value = baseline.values.iter().find(|v| v.name == name).unwrap();
        assert_eq!(value.observed, measured.to_string(), "{name}");
    }
}

#[test]
fn exp_neg_enclosure_strictly_brackets_f64_exp() {
    for x in [
        0.0,
        0.05,
        0.25,
        0.5,
        1.0 / 1.1,
        1.0 / 0.9,
        2.0 / 0.9,
        16.0 / 0.9,
    ] {
        let iv = exp_neg_point_interval(x);
        let exact = (-x).exp();
        assert!(
            (iv.lo..=iv.hi).contains(&exact),
            "exp(-{x})={exact} outside [{}, {}]",
            iv.lo,
            iv.hi
        );
        assert!(
            iv.width() < 1e-12,
            "enclosure too wide at {x}: {}",
            iv.width()
        );
    }
}

#[test]
fn negative_controls_d_as_p_and_tau_shared_q_indep_caught() {
    assert_eq!(Mutant::parse("none"), Some(Mutant::None));
    assert_eq!(Mutant::parse("d-as-p"), Some(Mutant::DAsP));
    assert_eq!(
        Mutant::parse("tau-shared-q-indep"),
        Some(Mutant::TauSharedQIndep)
    );
    assert_eq!(Mutant::parse("unknown"), None);
    let cfg = ModelConfig::default();

    // Control 1: D treated as P for all times finds no separating probe at t = 1/2 s.
    let rep_dp = run_pilot(&cfg, Mutant::DAsP, "blake3:test").expect("run d-as-p");
    assert!(rep_dp.falsifier_holds, "d-as-p mutant must fail falsifier");
    assert!(
        rep_dp
            .first_diff
            .as_deref()
            .is_some_and(|d| d.contains("D shared"))
    );
    assert_eq!(
        rep_dp
            .probes
            .iter()
            .filter(|p| p.t_rat == (1, 2) && p.separates_four_laws)
            .count(),
        0,
        "d-as-p must find zero separating probes at t = 1/2 s"
    );

    // Control 2: tau shared and q independent yields intermediate margins failing both columns.
    let rep_tq =
        run_pilot(&cfg, Mutant::TauSharedQIndep, "blake3:test").expect("run tau-shared-q-indep");
    assert!(
        rep_tq.falsifier_holds,
        "tau-shared-q-indep must fail falsifier"
    );
    let clean = compute_margin_table(&cfg, Mutant::None).expect("compute clean margins");
    for m in &rep_tq.margins {
        let c = clean.iter().find(|r| r.law == m.law).expect("clean row");
        assert!(
            c.independent_grid_min_n < m.shared_grid_min_n
                && m.shared_grid_min_n < c.shared_grid_min_n
        );
        assert!(
            (m.shared_grid_min_n - c.shared_grid_min_n).abs() > MARGIN_TOL_N,
            "intermediate value for {} must fail shared column",
            m.law.as_str()
        );
        assert!(
            (m.shared_grid_min_n - c.independent_grid_min_n).abs() > MARGIN_TOL_N,
            "intermediate value for {} must fail independent column",
            m.law.as_str()
        );
    }
}

#[test]
fn metamorphic_load_scaling_and_widened_tau_box() {
    let base = ModelConfig::default();
    let base_margins = compute_margin_table(&base, Mutant::None).expect("base margins");
    let base_probes = compute_probe_table(&base, Mutant::None);

    // Relation 1: scaling both initial loads by `k` scales every margin by `k`
    // and leaves the normalized probe table identical.
    let factor = 2.5;
    let scaled = base.with_load_scale(factor);
    let scaled_margins = compute_margin_table(&scaled, Mutant::None).expect("scaled margins");
    let scaled_probes = compute_probe_table(&scaled, Mutant::None);
    assert_eq!(base_probes, scaled_probes);

    for (b, s) in base_margins.iter().zip(scaled_margins.iter()) {
        assert_eq!(b.law, s.law);
        assert!((s.shared_grid_min_n - factor * b.shared_grid_min_n).abs() <= 1e-12);
        assert!((s.shared_grid_max_n - factor * b.shared_grid_max_n).abs() <= 1e-12);
        assert!((s.independent_grid_min_n - factor * b.independent_grid_min_n).abs() <= 1e-12);
        assert!((s.independent_grid_max_n - factor * b.independent_grid_max_n).abs() <= 1e-12);
        assert!(s.enclosure_consistent_with_grid);
    }
    for (bp, sp) in base_probes.iter().zip(scaled_probes.iter()) {
        assert!((bp.p_min - sp.p_min).abs() <= 1e-15);
        assert!((bp.vcd_max - sp.vcd_max).abs() <= 1e-15);
        assert!((bp.gap_after_errors - sp.gap_after_errors).abs() <= 1e-15);
    }
    assert!(
        (eval_margin(Law::D, 0.20, 1.0, &scaled, Mutant::None)
            - factor * eval_margin(Law::D, 0.20, 1.0, &base, Mutant::None))
        .abs()
            <= 1e-12
    );

    // Relation 2: widening the tau interval can only lower (never raise) shared minima.
    let widened = base.with_tau_box((8, 10), (12, 10));
    let wide_margins = compute_margin_table(&widened, Mutant::None).expect("widened margins");
    for (b, w) in base_margins.iter().zip(wide_margins.iter()) {
        assert_eq!(b.law, w.law);
        assert!(
            w.shared_grid_min_n <= b.shared_grid_min_n + 1e-12,
            "widened tau box raised shared min for {}: {} > {}",
            b.law.as_str(),
            w.shared_grid_min_n,
            b.shared_grid_min_n
        );
        assert!(w.enclosure_consistent_with_grid);
    }
}

#[test]
fn split_limit_returns_explicit_error_with_law_and_side() {
    let cfg = ModelConfig::default();

    // Tight split budget fails explicitly on the minimum side for law D.
    let err_min =
        shared_margin_enclosure_with_limit(Law::D, &cfg, Mutant::None, ENCLOSURE_TOL_N, 5)
            .expect_err("5 splits must fail explicitly on law D min side");
    assert_eq!(err_min.law, Law::D);
    assert_eq!(err_min.side, BoundSide::Min);
    assert_eq!(err_min.splits, 5);
    assert!(err_min.remaining_gap_n > err_min.tol_n);
    let msg_min = err_min.to_string();
    assert!(
        msg_min.contains("law D") && msg_min.contains("min side"),
        "{msg_min}"
    );

    // Law D's min converges in ~148 splits while its max requires ~385 splits,
    // so a 200-split budget succeeds on min and fails explicitly on max.
    let err_max =
        shared_margin_enclosure_with_limit(Law::D, &cfg, Mutant::None, ENCLOSURE_TOL_N, 200)
            .expect_err("200 splits must fail explicitly on law D max side");
    assert_eq!(err_max.law, Law::D);
    assert_eq!(err_max.side, BoundSide::Max);
    assert_eq!(err_max.splits, 200);
    assert!(err_max.remaining_gap_n > err_max.tol_n);
    let msg_max = err_max.to_string();
    assert!(
        msg_max.contains("law D") && msg_max.contains("max side"),
        "{msg_max}"
    );
}

#[test]
fn pilot_nuisance_01_registered_and_d0_repeatable() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load pilots.toml");
    let rec = reg
        .get(PILOT_ID)
        .expect("PILOT-NUISANCE-01 must be registered in pilots.toml");

    assert_eq!(rec.tier, PilotTier::F);
    assert_eq!(rec.bead, BEAD_ID);
    assert_eq!(rec.work_package, "WP-66");
    assert_eq!(rec.owner, "§25.38");
    assert_eq!(rec.gated_beads, ["N25e-38", "N25e-39", "N25e-41"]);
    assert_eq!(rec.integrated_gate.as_deref(), Some(INTEGRATED_GATE));
    assert_eq!(rec.fallback.kill_gate, KILL_GATE);
    assert_eq!(rec.ceiling.value, "5/3");
    assert_eq!(rec.tool.site, PilotSite::Host);
    assert!(rec.protocol.is_registered());
    assert_eq!(rec.protocol.ledger_seq, "0001");
    let reproduced = match rec.status {
        PilotStatus::Registered => {
            assert!(
                rec.results.is_empty(),
                "registration must precede measurement"
            );
            for path in [TRUTH_PATH, TRUTH_SHA256_PATH, REPORT_PATH] {
                assert!(!root.join(path).exists(), "unrecorded result at {path}");
            }
            false
        }
        PilotStatus::Reproduced => {
            assert_eq!(rec.results.len(), 1);
            true
        }
        other => panic!("unverified pilot status {other:?}"),
    };

    // Protocol file BLAKE3 matches registered hash.
    let proto_bytes = fs::read(root.join(PROTOCOL_PATH)).expect("read frozen protocol");
    let proto_hex = hash_blob(&proto_bytes).to_hex();
    let proto_b3 = format!("blake3:{proto_hex}");
    assert_eq!(rec.protocol.normalized_hash(), Some(proto_hex.as_str()));
    assert_eq!(frozen_protocol(&root).unwrap(), proto_b3);

    // Completeness emits no gated_beads warning for PILOT-NUISANCE-01.
    let comp = check_completeness(&reg, &root).expect("completeness");
    assert!(
        !comp.warnings.iter().any(|w| w.pilot_id == PILOT_ID),
        "unexpected gated_beads warning for {PILOT_ID}: {:?}",
        comp.warnings
    );

    // Only a recorded, reproduced outcome can release the three gated beads.
    for bead in ["N25e-38", "N25e-39", "N25e-41"] {
        let f = fundable_bead_at(&root, bead).expect("fundable_bead");
        assert_eq!(f.fundable, reproduced, "{bead}: {f:?}");
    }

    // Running the Rust pilot twice produces D0 byte-identical truth, receipt, and report outputs.
    let report1 = run_pilot(&ModelConfig::default(), Mutant::None, &proto_b3).expect("run 1");
    let report2 = run_pilot(&ModelConfig::default(), Mutant::None, &proto_b3).expect("run 2");
    assert!(report1.all_controls_caught() && report2.all_controls_caught());
    assert!(report1.prior_d_enclosure_consistent);
    assert_eq!(report1.short_dwell_separating_count, 0);
    assert_eq!(report1.verdict, "reproduced", "{:?}", report1.first_diff);
    let (truth1, truth_b3_1) = render_truth_json(&report1);
    let (truth2, truth_b3_2) = render_truth_json(&report2);
    assert_eq!(
        truth1, truth2,
        "truth.json must be identical across two runs"
    );
    assert_eq!(truth_b3_1, truth_b3_2);

    let truth_sha = sha256_hex(truth1.as_bytes());
    let (rcpt1, rcpt_b3_1) = render_receipt_json(&report1, &truth_b3_1);
    let (rcpt2, rcpt_b3_2) = render_receipt_json(&report2, &truth_b3_2);
    assert_eq!(rcpt1, rcpt2);
    assert_eq!(rcpt_b3_1, rcpt_b3_2);

    let md1 = render_report_markdown(&report1, &truth_b3_1, &truth_sha, &rcpt_b3_1);
    let md2 = render_report_markdown(&report2, &truth_b3_2, &truth_sha, &rcpt_b3_2);
    assert_eq!(md1, md2);
    assert!(md1.contains("5/3") && md1.contains("900/900") && md1.contains("reproduced"));
    if reproduced {
        let result = &rec.results[0];
        assert_eq!(result.ledger_seq.as_deref(), Some("0002"));
        assert_eq!(result.protocol_blake3, proto_b3);
        assert_eq!(result.site, PilotSite::Host);
        assert!(result.synthetic);
        assert_eq!(result.verdict, PilotStatus::Reproduced);
        assert_eq!(result.receipt_hash(), Some(rcpt_b3_1.as_str()));
        let receipt_path = format!("receipts/pilots/{rcpt_b3_1}.json");
        for (path, expected) in [
            (TRUTH_PATH, truth1),
            (TRUTH_SHA256_PATH, format!("sha256:{truth_sha}\n")),
            (REPORT_PATH, md1),
            (receipt_path.as_str(), rcpt1),
        ] {
            assert_eq!(
                fs::read(root.join(path)).unwrap(),
                expected.as_bytes(),
                "{path}"
            );
        }
    }

    check_printout_matches(&root).expect("docs/delivery/pilots.md must match pilots.toml");
}

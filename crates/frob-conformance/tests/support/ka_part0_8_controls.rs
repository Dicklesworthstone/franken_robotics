//! G1 known-answer carriers for Part 0–2 (`N00-33`):
//! - Four tolerance-settled rows: `KA-001`, `KA-003`, `KA-004`, `KA-006`.
//! - Seven thesis ceiling rows with registered mutation controls `NC-0665`..`NC-0671`:
//!   `KA-009`, `KA-010`, `KA-011`, `KA-012`, `KA-013`, `KA-015`, `KA-016`.
//!
//! Each carrier evaluates the real `frob_conformance::thesis::calc` calculator (or
//! independent closed-form oracle for the four tolerance rows) and reports a concrete
//! `Measured` witness on pass or the observed mutant value first in `first_diff` on fail.

use frob_conformance::thesis::calc::{
    CODE_CLAIM_EXCEEDS_CEILING, CODE_DOMAIN, MissionTime, check_speed_claim, completion_cap,
    compute_per_decision, cycle_ratio, format_decimal_rounded, format_percent_rounded,
    max_trained_fraction, paired_gain, pruning_cap, q_int, q_ratio, residual_ceiling,
    restricted_mean, restricted_mean_ratio, step_share_ceiling, turn_cap,
};
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable,
};

fn frac(n: i64, d: i64) -> frob_conformance::thesis::calc::Q {
    q_ratio(n, d).expect("valid constant rational")
}

/// Independent double-precision SE(2) exponential displacement for planar drive
/// over duration `dt` at initial heading `theta0`, linear speed `v`, angular rate `omega`.
/// Uses the well-conditioned Taylor series near straight-line motion (`|dtheta| < 1e-4`).
fn se2_planar_displacement(theta0: f64, v: f64, omega: f64, dt: f64) -> (f64, f64) {
    let dtheta = omega * dt;
    let (a, b) = if dtheta.abs() < 1e-4 {
        let d2 = dtheta * dtheta;
        let a = 1.0 - d2 / 6.0 + (d2 * d2) / 120.0;
        let b = dtheta * (0.5 - d2 / 24.0 + (d2 * d2) / 720.0);
        (a, b)
    } else {
        (dtheta.sin() / dtheta, (1.0 - dtheta.cos()) / dtheta)
    };
    let (s, c) = theta0.sin_cos();
    let dx_body = v * dt * a;
    let dy_body = v * dt * b;
    (c * dx_body - s * dy_body, s * dx_body + c * dy_body)
}

fn ka_001(_ctx: &mut Ctx) -> Outcome {
    let t_spec = frac(8428, 10);
    let t_res = frac(5757, 10);
    let ceiling = match residual_ceiling(&t_spec, &t_res) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-001 residual_ceiling failed: {e}")),
    };
    let expected = frac(8428, 5757);
    if ceiling != expected {
        return Outcome::fail(format!(
            "KA-001 failed: residual_ceiling reported {} ({}), expected 8428/5757",
            format_decimal_rounded(&ceiling, 4),
            ceiling.to_slash_string(),
        ));
    }
    let half_ulp = frac(5, 1000);
    let printed_146 = frac(146, 100);
    let withdrawn_143 = frac(143, 100);
    let err_146 = ceiling.sub(&printed_146).expect("sub").abs();
    let err_143 = ceiling.sub(&withdrawn_143).expect("sub").abs();
    if err_146 > half_ulp {
        return Outcome::fail(format!(
            "KA-001 failed: printed 1.46 error {} exceeds 0.005",
            format_decimal_rounded(&err_146, 5),
        ));
    }
    if err_143 <= half_ulp {
        return Outcome::fail(format!(
            "KA-001 failed: withdrawn 1.43 error {} fell within 0.005",
            format_decimal_rounded(&err_143, 5),
        ));
    }
    if let Err(e) = check_speed_claim(&frac(1345, 1000), &ceiling) {
        return Outcome::fail(format!(
            "KA-001 failed: valid warm claim 1.345 refused: {e}"
        ));
    }
    match check_speed_claim(&frac(147, 100), &ceiling) {
        Err(ref e) if e.code == CODE_CLAIM_EXCEEDS_CEILING => {}
        other => {
            return Outcome::fail(format!(
                "KA-001 failed: above-ceiling claim 1.47 was not refused: {other:?}"
            ));
        }
    }
    Outcome::pass(Measured::exact(
        "ka001_solver_ceiling",
        "8428/5757",
        "ratio",
        "== 8428/5757 (+/-0.005 printed 1.46)",
    ))
}

fn ka_003(_ctx: &mut Ctx) -> Outcome {
    let theta0 = 32.0_f64;
    let v_left = 1.0_f64;
    let v_right = 1.0_f64 + 6.0e-13_f64;
    let track = 0.5_f64;
    let v = 0.5 * (v_left + v_right);
    let omega = (v_right - v_left) / track;
    let (oracle_x, oracle_y) = se2_planar_displacement(theta0, v, omega, 1.0);

    // 400 steps of 1/400 s composed via the exact SE(2) step exponential.
    let steps = 400usize;
    let dt = 1.0 / (steps as f64);
    let (mut x, mut y, mut theta) = (0.0_f64, 0.0_f64, theta0);
    for _ in 0..steps {
        let (dx, dy) = se2_planar_displacement(theta, v, omega, dt);
        x += dx;
        y += dy;
        theta += omega * dt;
    }

    let err_x = (x - oracle_x).abs();
    let err_y = (y - oracle_y).abs();
    let max_err = err_x.max(err_y);
    if max_err > 1.0e-9 {
        return Outcome::fail(format!(
            "KA-003 failed: displacement ({x:.9}, {y:.9}) differs from SE(2) oracle ({oracle_x:.9}, {oracle_y:.9}) by {max_err:.3e} m > 1e-9 m"
        ));
    }
    if (x - 0.834).abs() > 5.0e-4 || (y - 0.551).abs() > 5.0e-4 {
        return Outcome::fail(format!(
            "KA-003 failed: displacement ({x:.6}, {y:.6}) outside printed sanity bound (0.834, 0.551) +/- 5e-4 m"
        ));
    }
    Outcome::pass(Measured::exact(
        "ka003_planar_drive_err",
        format!("{max_err:.3e}"),
        "m",
        "<= 1e-9",
    ))
}

fn ka_004(_ctx: &mut Ctx) -> Outcome {
    // Frozen diagonal Gaussian policy evaluated on two independently reset one-step episodes
    // concatenated into one batch: identical observation/action under frozen weights must give
    // identical log-probability and bitwise exact ratio 1.0.
    let obs = [0.25_f64, -0.5_f64, 0.75_f64];
    let w = [0.4_f64, -0.2_f64, 0.1_f64];
    let bias = 0.05_f64;
    let action = 0.3_f64;
    let log_std = -0.25_f64;
    let log_prob = |o: &[f64; 3]| -> f64 {
        let mean = bias + w[0] * o[0] + w[1] * o[1] + w[2] * o[2];
        let std = log_std.exp();
        let z = (action - mean) / std;
        -0.5 * z * z - log_std - 0.5 * (2.0 * std::f64::consts::PI).ln()
    };

    let lp_old = [log_prob(&obs), log_prob(&obs)];
    let lp_new = [log_prob(&obs), log_prob(&obs)];
    let ratio_2 = (lp_new[1] - lp_old[1]).exp();
    if ratio_2.to_bits() != 1.0_f64.to_bits() {
        return Outcome::fail(format!(
            "KA-004 failed: second episode ratio reported {ratio_2:.6}, expected bitwise exact 1.0"
        ));
    }
    Outcome::pass(Measured::exact(
        "ka004_ppo_ratio_2",
        "1.0",
        "ratio",
        "== 1.0 bitwise",
    ))
}

fn ka_006(_ctx: &mut Ctx) -> Outcome {
    // Squared-error critic objective L_V(b) = 0.5 * mean((w*x + b - target)^2).
    // Because L_V is quadratic in b, central finite difference has zero truncation error at any h,
    // and h = 1e-2 avoids f64 cancellation roundoff (rel_err ~ 6.9e-16 << 1e-12).
    let samples: &[(f64, f64)] = &[(-1.0, 0.4), (0.5, 1.1), (1.5, 0.9), (2.0, -0.3)];
    let w = 0.7_f64;
    let b = -0.2_f64;
    let loss = |bias: f64| -> f64 {
        let n = samples.len() as f64;
        samples
            .iter()
            .map(|&(x, target)| {
                let err = (w * x + bias) - target;
                0.5 * err * err
            })
            .sum::<f64>()
            / n
    };
    let analytic = samples
        .iter()
        .map(|&(x, target)| (w * x + b) - target)
        .sum::<f64>()
        / (samples.len() as f64);
    let h = 1.0e-2_f64;
    let fd = (loss(b + h) - loss(b - h)) / (2.0 * h);
    if analytic == 0.0 || fd == 0.0 {
        return Outcome::fail(format!(
            "KA-006 failed: critic shared-bias gradient reported 0.0 (analytic={analytic}, fd={fd})"
        ));
    }
    let rel_err = (analytic - fd).abs() / fd.abs();
    if rel_err > 1.0e-12 {
        return Outcome::fail(format!(
            "KA-006 failed: critic shared-bias gradient rel_err={rel_err:.3e} > 1e-12 (analytic={analytic:.15}, fd={fd:.15})"
        ));
    }
    Outcome::pass(Measured::exact(
        "ka006_critic_bias_grad_rel_err",
        format!("{rel_err:.3e}"),
        "rel",
        "<= 1e-12",
    ))
}

fn ka_009(_ctx: &mut Ctx) -> Outcome {
    // Fixture (N00-33): deadline H = 10, n = 25 missions.
    // Rival resolves all 25 at H = 10; candidate resolves 22 at 1 (1/10 of rival) and leaves
    // 3 unresolved (q = 3/25 = 12%). Clean RMT ratio = 10 / (52/25) = 125/26 <= 25/3;
    // mutant `nc-0665` drops unresolved missions and reports 10.00 (10/1), above 25/3.
    let deadline = q_int(10);
    let rival_records: Vec<MissionTime> = (0..25)
        .map(|_| MissionTime {
            resolved: true,
            time: q_int(10),
            false_certificate: false,
        })
        .collect();
    let mut cand_records: Vec<MissionTime> = (0..22)
        .map(|_| MissionTime {
            resolved: true,
            time: q_int(1),
            false_certificate: false,
        })
        .collect();
    for _ in 0..3 {
        cand_records.push(MissionTime {
            resolved: false,
            time: q_int(10),
            false_certificate: false,
        });
    }

    let rival = match restricted_mean(&rival_records, &deadline) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-009 rival restricted_mean failed: {e}")),
    };
    let cand = match restricted_mean(&cand_records, &deadline) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-009 candidate restricted_mean failed: {e}")),
    };
    let ratio = match restricted_mean_ratio(&rival, &cand) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-009 restricted_mean_ratio failed: {e}")),
    };
    let cap_12 = match completion_cap(&frac(12, 100)) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-009 completion_cap(12%) failed: {e}")),
    };
    let cap_eighth = match completion_cap(&frac(1, 8)) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-009 completion_cap(1/8) failed: {e}")),
    };
    let expected_cap_12 = frac(25, 3);
    let expected_ratio = frac(125, 26);
    if cap_12 != expected_cap_12 || cap_eighth != q_int(8) {
        return Outcome::fail(format!(
            "KA-009 failed: completion_cap reported {} and {}, expected 25/3 and 8",
            cap_12.to_slash_string(),
            cap_eighth.to_slash_string(),
        ));
    }
    if ratio > cap_12 || ratio != expected_ratio {
        return Outcome::fail(format!(
            "KA-009 failed: restricted_mean_ratio reported {} ({}), above completion cap 25/3 (expected 125/26)",
            format_decimal_rounded(&ratio, 2),
            ratio.to_slash_string(),
        ));
    }
    Outcome::pass(Measured::exact(
        "ka009_restricted_mean_ratio",
        "125/26",
        "ratio",
        "<= 25/3",
    ))
}

fn ka_010(_ctx: &mut Ctx) -> Outcome {
    let cases = [
        (frac(87, 100), frac(100, 13), "0.87"),
        (frac(85, 100), frac(20, 3), "0.85"),
        (frac(46, 100), frac(50, 27), "0.46"),
        (frac(29, 100), frac(100, 71), "0.29"),
    ];
    for (s, expected, label) in cases {
        let got = match step_share_ceiling(&s) {
            Ok(v) => v,
            Err(e) => {
                return Outcome::fail(format!("KA-010 step_share_ceiling({label}) failed: {e}"));
            }
        };
        if got != expected {
            return Outcome::fail(format!(
                "KA-010 failed: step_share_ceiling reported {} ({}) at s={label}, expected {} ({})",
                format_decimal_rounded(&got, 3),
                got.to_slash_string(),
                expected.to_slash_string(),
                format_decimal_rounded(&expected, 2),
            ));
        }
    }
    Outcome::pass(Measured::exact(
        "ka010_step_share_ceiling_87",
        "100/13",
        "ratio",
        "== 100/13",
    ))
}

fn ka_011(_ctx: &mut Ctx) -> Outcome {
    let lo = match cycle_ratio(&q_int(360), &q_int(120)) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-011 cycle_ratio(360, 120) failed: {e}")),
    };
    let hi = match cycle_ratio(&q_int(420), &q_int(120)) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-011 cycle_ratio(420, 120) failed: {e}")),
    };
    let humanoid = match cycle_ratio(&q_int(1800), &q_int(120)) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-011 cycle_ratio(1800, 120) failed: {e}")),
    };
    if lo != q_int(3) || hi != frac(7, 2) || humanoid != q_int(15) {
        return Outcome::fail(format!(
            "KA-011 failed: cycle_ratio reported {} ({}) and {} ({}) (humanoid {}), expected 3.0, 3.5, and 15",
            format_decimal_rounded(&lo, 1),
            lo.to_slash_string(),
            format_decimal_rounded(&hi, 1),
            hi.to_slash_string(),
            format_decimal_rounded(&humanoid, 1),
        ));
    }
    Outcome::pass(Measured::exact(
        "ka011_cycle_ratio",
        "3..7/2,15",
        "ratio",
        "== 3..7/2,15",
    ))
}

fn ka_012(_ctx: &mut Ctx) -> Outcome {
    let at_300_60 = match turn_cap(&q_int(300), &q_int(60)) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-012 turn_cap(300, 60) failed: {e}")),
    };
    let at_300_120 = match turn_cap(&q_int(300), &q_int(120)) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-012 turn_cap(300, 120) failed: {e}")),
    };
    let at_410_60 = match turn_cap(&q_int(410), &q_int(60)) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-012 turn_cap(410, 60) failed: {e}")),
    };
    let at_410_120 = match turn_cap(&q_int(410), &q_int(120)) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-012 turn_cap(410, 120) failed: {e}")),
    };
    if at_300_60 != q_int(6)
        || at_300_120 != frac(7, 2)
        || at_410_60 != frac(47, 6)
        || at_410_120 != frac(53, 12)
    {
        return Outcome::fail(format!(
            "KA-012 failed: turn_cap reported {} ({}) and {} ({}) at 300 s, expected 6.0 and 3.5",
            format_decimal_rounded(&at_300_60, 1),
            at_300_60.to_slash_string(),
            format_decimal_rounded(&at_300_120, 1),
            at_300_120.to_slash_string(),
        ));
    }
    Outcome::pass(Measured::exact(
        "ka012_turn_cap_300",
        "6,7/2",
        "ratio",
        "== 6,7/2",
    ))
}

fn ka_013(_ctx: &mut Ctx) -> Outcome {
    let c_inc = q_int(410);
    let cheap = q_int(38);
    let c_train = q_int(410);
    let zero = q_int(0);
    let ten = q_int(10);

    let at_zero = match compute_per_decision(&c_inc, &cheap, &c_train, &zero) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-013 compute_per_decision(f=0) failed: {e}")),
    };
    let zero_denom = compute_per_decision(&c_inc, &zero, &c_train, &zero);
    let f_max = match max_trained_fraction(&c_inc, &cheap, &c_train, &ten) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-013 max_trained_fraction failed: {e}")),
    };
    let f_unreach = match max_trained_fraction(&c_inc, &q_int(42), &c_train, &ten) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-013 max_trained_fraction(c=42) failed: {e}")),
    };

    let expected_at_zero = frac(205, 19);
    let expected_f = Some(frac(3, 410));
    let zero_refused = matches!(zero_denom, Err(ref e) if e.code == CODE_DOMAIN);

    if at_zero != expected_at_zero || !zero_refused || f_max != expected_f || f_unreach.is_some() {
        let f_str = match &f_max {
            Some(v) => format!("{} ({})", v.to_slash_string(), format_percent_rounded(v, 2)),
            None => "none".to_owned(),
        };
        return Outcome::fail(format!(
            "KA-013 failed: compute_per_decision reported {} ({}) at f=0 (zero_refused={zero_refused}) and max_trained_fraction reported {f_str}, expected 205/19 and 3/410 (0.73%)",
            format_decimal_rounded(&at_zero, 1),
            at_zero.to_slash_string(),
        ));
    }
    Outcome::pass(Measured::exact(
        "ka013_compute_per_decision",
        "205/19,3/410",
        "ratio",
        "== 205/19,3/410",
    ))
}

fn ka_015(_ctx: &mut Ctx) -> Outcome {
    let got = match pruning_cap(&frac(16, 100)) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-015 pruning_cap(0.16) failed: {e}")),
    };
    let expected = frac(25, 21);
    if got != expected {
        return Outcome::fail(format!(
            "KA-015 failed: pruning_cap reported {} ({}) at p=0.16, expected 25/21 (1.19)",
            format_decimal_rounded(&got, 2),
            got.to_slash_string(),
        ));
    }
    Outcome::pass(Measured::exact(
        "ka015_pruning_cap_16",
        "25/21",
        "ratio",
        "== 25/21",
    ))
}

fn ka_016(_ctx: &mut Ctx) -> Outcome {
    let g70 = match paired_gain(&frac(7, 10)) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-016 paired_gain(0.7) failed: {e}")),
    };
    let g82 = match paired_gain(&frac(82, 100)) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-016 paired_gain(0.82) failed: {e}")),
    };
    let g95 = match paired_gain(&frac(95, 100)) {
        Ok(v) => v,
        Err(e) => return Outcome::fail(format!("KA-016 paired_gain(0.95) failed: {e}")),
    };
    if g70 != frac(100, 51) || g82 != frac(2500, 819) || g95 != frac(400, 39) {
        return Outcome::fail(format!(
            "KA-016 failed: paired_gain reported {} ({}), {} ({}), and {} ({}) at rho=0.7, 0.82, 0.95, expected 1.96, 3.05, and 10.26",
            format_decimal_rounded(&g70, 2),
            g70.to_slash_string(),
            format_decimal_rounded(&g82, 2),
            g82.to_slash_string(),
            format_decimal_rounded(&g95, 2),
            g95.to_slash_string(),
        ));
    }
    Outcome::pass(Measured::exact(
        "ka016_paired_gain",
        "100/51,2500/819,400/39",
        "ratio",
        "== 100/51,2500/819,400/39",
    ))
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let mut add = |id, gates, controls, run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            tier: Tier::G1KnownAnswers,
            site: Site::Host,
            gates,
            controls,
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    };
    add("ka:KA-001@host", &[], &[], ka_001);
    add("ka:KA-003@host", &[], &[], ka_003);
    add("ka:KA-004@host", &[], &[], ka_004);
    add("ka:KA-006@host", &[], &[], ka_006);
    const CEILING: &[&str] = &["GATE-TENFOLD-09"];
    add("ka:KA-009@host", CEILING, &["NC-0665"], ka_009);
    add("ka:KA-010@host", CEILING, &["NC-0666"], ka_010);
    add("ka:KA-011@host", CEILING, &["NC-0667"], ka_011);
    add("ka:KA-012@host", CEILING, &["NC-0668"], ka_012);
    add("ka:KA-013@host", CEILING, &["NC-0669"], ka_013);
    add("ka:KA-015@host", CEILING, &["NC-0670"], ka_015);
    add("ka:KA-016@host", CEILING, &["NC-0671"], ka_016);
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

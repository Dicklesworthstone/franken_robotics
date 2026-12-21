#![deny(unsafe_code)]

//! Sinew known-answer registry verification (`N15-KA`, §15.5–§15.10, §15.13–§15.15,
//! Appendix M.14, `GATE-SINEW-01`..`GATE-SINEW-10`, `GATE-GAUNT-02`).
//!
//! Covers all six named unit tests from `N15-KA`'s test plan:
//! - `ka_rows_recompute`
//! - `registry_schema_and_append_only`
//! - `owner_beads_exist`
//! - `ka337_control_set_by_pilot`
//! - `sinew_late_rows_tagged`
//! - `every_gate_has_control`
//!
//! Honors `FROB_N15_KA_ROOT` for isolated scratch negative controls run by
//! `scripts/e2e/sinew_registry.sh` and `FROB_MILESTONE_EXIT=1` for M1 exit checks.
//! Never mutates committed files or deletes files/directories (AGENTS.md Rule 6).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, issue_pending, validate_ledger,
    validate_provisional_tags,
};
use frob_conformance::compendium::rat::{r, ri};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, JoinOptions, RISKS_PATH, RULE_GATES_PATH, RuleGates, SAFETY_CATALOGUE_PATH,
    SEED_MAP_PATH, SeedFindings, SeedInput, SeedMap, extract_plant_ids, join_tree, seed_in_memory,
    seed_tree,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{
    CoveragePlanTime, Eligibility, KNOWN_ANSWERS_PATH, ValidationOptions, check_changes_are_dated,
    check_printouts_match, format_registry_toml, is_boundary_only, is_no_stated_control,
    load_and_validate, load_derivation_file, load_plan_time_seed, row_key, validate_rows,
};
use frob_conformance::pilots::{PILOTS_PATH, load_register};
use frob_conformance::reasons::HarnessReason;
use frob_core::json::{self, Limits};
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, Controls, Counterexamples, KnownAnswers, RELATIONS_PATH,
    Row, Tolerance,
};

const SINEW_LATE_TAGS: [&str; 2] = ["sinew-late-01", "sinew-late-02"];
const ONE_ROTOR_DERIVATION: &str = "docs/derivations/one-rotor-coupled.md";
const AGEING_DERIVATION: &str = "docs/derivations/sinew-battery-ageing.md";

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn real_workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn active_root() -> (PathBuf, bool) {
    if let Some(ov) = env::var_os("FROB_N15_KA_ROOT")
        && !ov.is_empty()
    {
        return (PathBuf::from(ov), true);
    }
    (real_workspace_root(), false)
}

fn at_exit() -> bool {
    env::var("FROB_MILESTONE_EXIT").is_ok_and(|s| s == "1" || s == "true")
        || env::var("FROB_ALLOCATIONS_MILESTONE").is_ok_and(|s| s != "M0")
}

fn scratch_dir(tag: &str) -> PathBuf {
    let base = env::var_os("FROB_KA_SCRATCH")
        .or_else(|| env::var_os("BIG_SCRATCH"))
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n15-ka")
        .join(format!("{tag}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn write_rel(root: &Path, rel: &str, body: &str) {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(&full, body.as_bytes()).expect("write scratch file");
}

fn log_line(msg: impl std::fmt::Display) {
    writeln!(io::stdout().lock(), "{msg}").expect("write stdout");
}

fn sinew_rows(ka: &KnownAnswers) -> Vec<&Row> {
    ka.all()
        .iter()
        .filter(|r| r.section.starts_with("§15."))
        .collect()
}

fn truth_text(row: &Row) -> Result<&str, String> {
    row.truth
        .value
        .as_str()
        .ok_or_else(|| format!("row `{}` truth must be text", row_key(row)))
}

/// Extract a printed number immediately preceding `unit_marker` after `prefix` inside `text`.
fn parse_printed_after(text: &str, prefix: &str, unit_marker: &str) -> Option<f64> {
    let start = text.find(prefix)? + prefix.len();
    let rest = &text[start..];
    let end = rest.find(unit_marker)?;
    let raw = rest[..end]
        .trim()
        .replace(',', "")
        .replace('−', "-")
        .replace(' ', "");
    // Take the final numeric token after any `=` sign.
    let token = raw.rsplit('=').next()?.trim();
    token.parse::<f64>().ok()
}

/// Check every hand-derived Sinew row value against both analytic formulas and the printed
/// strings stored in `ka`. Returns `Err` naming the row and first differing value on mismatch.
fn verify_sinew_recompute(ka: &KnownAnswers) -> Result<usize, String> {
    let mut checked = 0usize;

    let check_close = |row: &str,
                       field: &str,
                       observed: f64,
                       expected: f64,
                       abs_tol: f64|
     -> Result<(), String> {
        if (observed - expected).abs() > abs_tol {
            return Err(format!(
                "{row} {field} mismatch: observed={observed} expected={expected:.4} (tol={abs_tol})"
            ));
        }
        Ok(())
    };

    // ------------------------------------------------------------------------
    // 1. KA-293: Port-Hamiltonian motor exact rational check
    // ------------------------------------------------------------------------
    {
        let (l, r_w, k, j_r, b) = (r(1, 100), ri(1), r(1, 10), r(1, 10_000), r(1, 100_000));
        let (i, w, v, tau_load) = (ri(2), ri(50), ri(12), r(5, 100));
        let l_di_dt = v.clone() - (&r_w * &i) - (&k * &w);
        let jr_dw_dt = (&k * &i) - (&b * &w) - tau_load.clone();
        let h_dot_from_rows = (&i * &l_di_dt) + (&w * &jr_dw_dt);
        let h_dot_formula =
            (&v * &i) - (&tau_load * &w) - ((&r_w * &i) * i.clone()) - ((&b * &w) * w.clone());
        let _ = (&l, &j_r);
        if h_dot_from_rows != h_dot_formula {
            return Err(format!(
                "KA-293 PHS power identity failed: {h_dot_from_rows:?} != {h_dot_formula:?}"
            ));
        }
        let row = ka.get("KA-293").ok_or("missing KA-293")?;
        if !truth_text(row)?.contains("L·di/dt = v − R_w·i − k·ω") {
            return Err("KA-293 truth missing electrical row".to_owned());
        }
        checked += 1;
    }

    // ------------------------------------------------------------------------
    // 2. KA-302: Backlash inelastic closure (exact rationals)
    // ------------------------------------------------------------------------
    {
        let n = ri(9);
        let j_r = r(1, 10_000);
        let j_1 = (&n * &n) * j_r; // 81/10000 = 0.0081
        let j_2 = r(2, 100); // 0.02
        let dw = ri(2);
        let denom = &j_1 + &j_2; // 281/10000
        let w_common_q = (&j_1 * &dw) / denom.clone();
        let de_q = r(1, 2) * (&j_1 * &j_2) / denom * dw.clone() * dw;
        if w_common_q != r(162, 281) || de_q != r(81, 7025) {
            return Err(format!(
                "KA-302 exact closure rationals failed: w={w_common_q:?} dE={de_q:?}"
            ));
        }
        let w_common = 0.0081_f64 * 2.0 / 0.0281;
        let de = 0.5 * (0.0081_f64 * 0.02 / 0.0281) * 4.0;
        let row = ka.get("KA-302").ok_or("missing KA-302")?;
        let txt = truth_text(row)?;
        let obs_w = parse_printed_after(txt, "(illustrative):", "rad/s")
            .ok_or("KA-302 missing printed common speed")?;
        let obs_e = parse_printed_after(txt, "rad/s and", "J")
            .ok_or("KA-302 missing printed energy loss")?;
        check_close("KA-302", "common_speed", obs_w, w_common, 0.001)?;
        check_close("KA-302", "energy_lost", obs_e, de, 0.0001)?;
        checked += 2;
    }

    // ------------------------------------------------------------------------
    // 3. KA-304..KA-312: Thermal worked card GB-11
    // ------------------------------------------------------------------------
    let r0 = 0.20_f64;
    let alpha = 0.00393_f64;
    let g = 0.80_f64;
    let c = 120.0_f64;
    let t_amb = 25.0_f64;
    let t_lim = 155.0_f64;
    let u_lim = t_lim - t_amb; // 130 K

    // KA-305 (20 A)
    let i20 = 20.0_f64;
    let p_cold = i20 * i20 * r0; // 80 W
    let s20 = p_cold * alpha; // 0.3144 W/K
    let dt20 = p_cold / (g - s20); // 164.7446 K
    let t_eq20 = t_amb + dt20; // 189.7446 C
    let p_eq20 = p_cold * (1.0 + alpha * dt20); // 131.7957 W
    let tau20 = c / (g - s20); // 247.1170 s
    {
        let row = ka.get("KA-305").ok_or("missing KA-305")?;
        let txt = truth_text(row)?;
        let obs_dt = parse_printed_after(txt, "rise", "K")
            .ok_or("KA-305 missing printed equilibrium rise")?;
        let obs_teq = parse_printed_after(txt, ", so", "°C")
            .ok_or("KA-305 missing printed equilibrium temperature")?;
        let obs_peq = parse_printed_after(txt, "loss at equilibrium", "W")
            .ok_or("KA-305 missing printed equilibrium loss")?;
        let obs_tau = parse_printed_after(txt, "time constant", "s.")
            .ok_or("KA-305 missing printed time constant")?;
        check_close("KA-305", "equilibrium_rise_K", obs_dt, dt20, 0.1)?;
        check_close("KA-305", "equilibrium_temp_C", obs_teq, t_eq20, 0.5)?;
        check_close("KA-305", "equilibrium_loss_W", obs_peq, p_eq20, 0.5)?;
        check_close("KA-305", "time_constant_s", obs_tau, tau20, 0.5)?;
        checked += 4;
    }

    // KA-306 (time to 155 C at 20 A)
    {
        let t_to_lim = -tau20 * (1.0 - u_lim / dt20).ln(); // 384.61 s
        let row = ka.get("KA-306").ok_or("missing KA-306")?;
        let txt = truth_text(row)?;
        let obs_t =
            parse_printed_after(txt, "", "s").ok_or("KA-306 missing printed time to limit")?;
        check_close("KA-306", "time_to_limit_s", obs_t, t_to_lim, 0.5)?;
        checked += 1;
    }

    // KA-307 (continuous current for 155 C)
    {
        let i_cr = (g * u_lim / r0).sqrt(); // 22.8035 A
        let i_td = i_cr / (1.0 + alpha * u_lim).sqrt(); // 18.5522 A
        let row = ka.get("KA-307").ok_or("missing KA-307")?;
        let txt = truth_text(row)?;
        let obs_cr = parse_printed_after(txt, "Constant resistance", "A;")
            .ok_or("KA-307 missing printed constant-resistance current")?;
        let obs_td = parse_printed_after(txt, "temperature-dependent", "A,")
            .ok_or("KA-307 missing printed temp-dependent current")?;
        check_close("KA-307", "i_cont_const_r_A", obs_cr, i_cr, 0.1)?;
        check_close("KA-307", "i_cont_temp_dep_A", obs_td, i_td, 0.1)?;
        checked += 2;
    }

    // KA-308 (critical runaway current)
    {
        let i_crit = (g / (r0 * alpha)).sqrt(); // 31.903 A
        let row = ka.get("KA-308").ok_or("missing KA-308")?;
        let txt = truth_text(row)?;
        let obs_ic =
            parse_printed_after(txt, "I_crit =", "A").ok_or("KA-308 missing printed I_crit")?;
        check_close("KA-308", "i_crit_A", obs_ic, i_crit, 0.1)?;
        checked += 1;
    }

    // KA-309 (35 A runaway)
    {
        let i35 = 35.0_f64;
        let p35 = i35 * i35 * r0; // 245 W
        let s35 = p35 * alpha; // 0.96285 W/K
        let growth = (s35 - g) / c; // 0.0013571 s^-1
        let t_lim35 = (1.0 / growth) * (1.0 + u_lim * (s35 - g) / p35).ln(); // 61.07 s
        let dt35_cr = p35 / g; // 306.25 K
        let t_lim35_cr = -(c / g) * (1.0 - u_lim / dt35_cr).ln(); // 82.87 s
        let row = ka.get("KA-309").ok_or("missing KA-309")?;
        let txt = truth_text(row)?;
        let obs_g = parse_printed_after(txt, "growth rate", "s⁻¹")
            .ok_or("KA-309 missing printed growth rate")?;
        let obs_t = parse_printed_after(txt, "limit reached at", "s.")
            .ok_or("KA-309 missing printed time to limit")?;
        let obs_cr_dt = parse_printed_after(txt, "Constant resistance: equilibrium", "K")
            .ok_or("KA-309 missing printed const-R equilibrium")?;
        let obs_cr_t = parse_printed_after(txt, "limit at", "s")
            .ok_or("KA-309 missing printed const-R time")?;
        check_close("KA-309", "growth_rate", obs_g, growth, 0.00001)?;
        check_close("KA-309", "time_to_limit_35A", obs_t, t_lim35, 0.5)?;
        check_close("KA-309", "const_r_eq_35A", obs_cr_dt, dt35_cr, 0.5)?;
        check_close("KA-309", "const_r_t_lim_35A", obs_cr_t, t_lim35_cr, 0.5)?;
        checked += 4;
    }

    // KA-310 (holding torque with alpha_B = -0.0011 K^-1)
    {
        let alpha_b = -0.0011_f64;
        let i0_lim =
            (g * u_lim * (1.0 + alpha_b * u_lim).powi(2) / (r0 * (1.0 + alpha * u_lim))).sqrt(); // 15.899 A
        let a_q = 2.0 * alpha * alpha_b;
        let b_q = 3.0 * alpha_b;
        let u_star = (-b_q - (b_q * b_q - 4.0 * a_q).sqrt()) / (2.0 * a_q); // 199.13 K
        let i0_tang =
            (g * u_star * (1.0 + alpha_b * u_star).powi(2) / (r0 * (1.0 + alpha * u_star))).sqrt(); // 16.508 A
        let i0_slope = (g / (r0 * (alpha - 2.0 * alpha_b))).sqrt(); // 25.545 A
        let row = ka.get("KA-310").ok_or("missing KA-310")?;
        let txt = truth_text(row)?;
        let obs_lim = parse_printed_after(txt, "Limit reached at", "A")
            .ok_or("KA-310 missing printed limit current")?;
        let obs_tang = parse_printed_after(txt, "no equilibrium above", "A")
            .ok_or("KA-310 missing printed tangency current")?;
        let obs_slope =
            parse_printed_after(txt, "says", "A").ok_or("KA-310 missing printed slope current")?;
        check_close("KA-310", "i0_lim_A", obs_lim, i0_lim, 0.1)?;
        check_close("KA-310", "i0_tangency_A", obs_tang, i0_tang, 0.1)?;
        check_close("KA-310", "i0_slope_A", obs_slope, i0_slope, 0.1)?;
        checked += 3;
    }

    // KA-311 (two-node exact rational positive-definiteness check)
    {
        let g_wh = r(4, 5);
        let g_ha = r(6, 5);
        let g_ser = (&g_wh * &g_ha) / (&g_wh + &g_ha); // 12/25 = 0.48
        for s_val in [r(47, 100), r(48, 100), r(49, 100)] {
            let det = (&g_wh - &s_val) * (&g_wh + &g_ha) - &g_wh * &g_wh;
            let pd = (&g_wh - &s_val) > ri(0) && det > ri(0);
            if pd != (s_val < g_ser) {
                return Err("KA-311 two-node SPD equivalence failed".to_owned());
            }
        }
        checked += 1;
    }

    // KA-312 (20 s from cold at 20 A)
    {
        let dt_20s = dt20 * (1.0 - (-20.0 / tau20).exp()); // 12.808 K
        let row = ka.get("KA-312").ok_or("missing KA-312")?;
        let txt = truth_text(row)?;
        let obs = parse_printed_after(txt, "Rise", "K").ok_or("KA-312 missing printed 20s rise")?;
        check_close("KA-312", "rise_20s_K", obs, dt_20s, 0.1)?;
        checked += 1;
    }

    // ------------------------------------------------------------------------
    // 4. KA-314..KA-319: Envelope worked card GB-12
    // ------------------------------------------------------------------------
    let lam = 0.010_f64;
    let l_h = 100e-6_f64;
    let i_max = 40.0_f64;
    let v_bus = 48.0_f64;
    let v_lim = v_bus / 2.0_f64.sqrt(); // 33.9411 V
    let w_base = v_lim / (lam * lam + (l_h * i_max).powi(2)).sqrt(); // 3151.35 rad/s
    let w_nl = v_lim / lam; // 3394.11 rad/s
    let w_15 = 1.5 * w_base;
    let i_d = ((v_lim / w_15).powi(2) - lam * lam - (l_h * i_max).powi(2)) / (2.0 * lam * l_h);
    let i_q = (i_max * i_max - i_d * i_d).sqrt();
    let w_top = v_lim / (lam - l_h * i_max); // 5656.85 rad/s
    let hex_shortfall_pct = (1.0 - 3.0_f64.sqrt() / 2.0) * 100.0; // 13.3975%

    {
        let obs_vlim = parse_printed_after(
            truth_text(ka.get("KA-314").ok_or("missing KA-314")?)?,
            ":",
            "V at",
        )
        .ok_or("KA-314 missing V_lim")?;
        check_close("KA-314", "v_lim_V", obs_vlim, v_lim, 0.1)?;

        let obs_wb = parse_printed_after(
            truth_text(ka.get("KA-315").ok_or("missing KA-315")?)?,
            "=",
            "rad/s",
        )
        .ok_or("KA-315 missing base speed")?;
        check_close("KA-315", "w_base_rad_s", obs_wb, w_base, 1.0)?;

        let obs_wnl = parse_printed_after(
            truth_text(ka.get("KA-316").ok_or("missing KA-316")?)?,
            "=",
            "rad/s",
        )
        .ok_or("KA-316 missing no-load speed")?;
        check_close("KA-316", "w_noload_rad_s", obs_wnl, w_nl, 1.0)?;

        let txt317 = truth_text(ka.get("KA-317").ok_or("missing KA-317")?)?;
        let obs_id = parse_printed_after(txt317, "i_d =", "A;").ok_or("KA-317 missing i_d")?;
        let obs_iq = parse_printed_after(txt317, "i_q =", "A;").ok_or("KA-317 missing i_q")?;
        let after_iq = txt317
            .find("i_q =")
            .map(|i| &txt317[i..])
            .ok_or("KA-317 missing i_q clause")?;
        let obs_pct =
            parse_printed_after(after_iq, "A;", "%").ok_or("KA-317 missing torque fraction")?;
        check_close("KA-317", "i_d_A", obs_id, i_d, 0.1)?;
        check_close("KA-317", "i_q_A", obs_iq, i_q, 0.1)?;
        check_close("KA-317", "torque_pct", obs_pct, (i_q / i_max) * 100.0, 0.5)?;

        let obs_wt = parse_printed_after(
            truth_text(ka.get("KA-318").ok_or("missing KA-318")?)?,
            "=",
            "rad/s",
        )
        .ok_or("KA-318 missing top speed")?;
        check_close("KA-318", "w_top_rad_s", obs_wt, w_top, 1.0)?;

        let obs_hex = parse_printed_after(
            truth_text(ka.get("KA-319").ok_or("missing KA-319")?)?,
            "=",
            "%",
        )
        .ok_or("KA-319 missing conservatism pct")?;
        check_close(
            "KA-319",
            "hex_shortfall_pct",
            obs_hex,
            hex_shortfall_pct,
            0.1,
        )?;
        checked += 8;
    }

    // ------------------------------------------------------------------------
    // 5. KA-320, KA-322, KA-323: Transmissions (exact rationals)
    // ------------------------------------------------------------------------
    {
        let eta = r(4, 5);
        let n = ri(10);
        let tau_j = ri(10);
        let w_j = ri(1);
        let w_m = &n * &w_j;
        let tau_m_4q = (&eta * &tau_j) / n.clone(); // 4/5 = 0.8 N*m
        let p_out_4q = &tau_m_4q * &w_m; // 8 W
        let p_in = &tau_j * &w_j; // 10 W
        let p_loss = &p_in - &p_out_4q; // 2 W
        let tau_m_bad = tau_j / (&eta * &n); // 5/4 = 1.25 N*m
        let p_out_bad = &tau_m_bad * &w_m; // 25/2 = 12.5 W
        if tau_m_4q != r(4, 5)
            || p_out_4q != ri(8)
            || p_loss != ri(2)
            || tau_m_bad != r(5, 4)
            || p_out_bad != r(25, 2)
        {
            return Err("KA-320 gear rational arithmetic failed".to_owned());
        }
        // KA-322: T^-T diag(J1, J2) T^-1 = [[J1+J2, J1-J2], [J1-J2, J1+J2]]
        let (j1, j2) = (r(2, 10_000), r(1, 10_000));
        let m00 = &j1 + &j2;
        let m01 = &j1 - &j2;
        if m00 != r(3, 10_000) || m01 != r(1, 10_000) {
            return Err("KA-322 differential reflected inertia failed".to_owned());
        }
        // KA-323: PO-SINEW-03 exact power conservation
        let (ratio, f1, e2) = (r(7, 3), r(5, 2), r(11, 4));
        let f2 = &ratio * &f1;
        let e1 = ri(0) - &ratio * &e2;
        if &e1 * &f1 + &e2 * &f2 != ri(0) {
            return Err("KA-323 ideal gear law failed".to_owned());
        }
        checked += 3;
    }

    // ------------------------------------------------------------------------
    // 6. KA-324: Power bus ceiling and operating point
    // ------------------------------------------------------------------------
    {
        let e_src = 48.0_f64;
        let r_bus = 0.08_f64;
        let p_dem = 1800.0_f64;
        let p_ceil = e_src * e_src / (4.0 * r_bus); // 7200 W
        let v_op = (e_src + (e_src * e_src - 4.0 * r_bus * p_dem).sqrt()) / 2.0; // 44.7846 V
        let i_op = p_dem / v_op; // 40.1924 A
        let txt324 = truth_text(ka.get("KA-324").ok_or("missing KA-324")?)?;
        let obs_ceil =
            parse_printed_after(txt324, "ceiling", "W;").ok_or("KA-324 missing ceiling")?;
        let obs_v =
            parse_printed_after(txt324, "sits at", "V").ok_or("KA-324 missing bus voltage")?;
        let obs_i =
            parse_printed_after(txt324, "carries", "A").ok_or("KA-324 missing bus current")?;
        check_close("KA-324", "ceiling_W", obs_ceil, p_ceil, 0.5)?;
        check_close("KA-324", "bus_voltage_V", obs_v, v_op, 0.05)?;
        check_close("KA-324", "bus_current_A", obs_i, i_op, 0.05)?;
        checked += 3;
    }

    // ------------------------------------------------------------------------
    // 7. §15.15 One-rotor coupled table (exact rationals)
    // ------------------------------------------------------------------------
    {
        let c_vec = [ri(10), ri(10)];
        let tau_max = r(1, 10);
        let j_r = r(1, 100);
        let generator = [&c_vec[0] * &tau_max, &c_vec[1] * &tau_max];
        if generator != [ri(1), ri(1)] {
            return Err(format!("sinew-late-01 generator mismatch: {generator:?}"));
        }
        // Reflected inertia C^T * J_r * C = [[1, 1], [1, 1]]
        let m_r = [
            [
                (&c_vec[0] * &j_r) * c_vec[0].clone(),
                (&c_vec[0] * &j_r) * c_vec[1].clone(),
            ],
            [
                (&c_vec[1] * &j_r) * c_vec[0].clone(),
                (&c_vec[1] * &j_r) * c_vec[1].clone(),
            ],
        ];
        if m_r != [[ri(1), ri(1)], [ri(1), ri(1)]] {
            return Err(format!("sinew-late-02 inertia mismatch: {m_r:?}"));
        }
        let quad_half = |m: &[[frob_conformance::compendium::rat::Rat; 2]; 2],
                         dq: &[frob_conformance::compendium::rat::Rat; 2]| {
            let mut sum = ri(0);
            for i in 0..2 {
                for j in 0..2 {
                    let term = (&dq[i] * &m[i][j]) * dq[j].clone();
                    sum = sum + term;
                }
            }
            r(1, 2) * sum
        };
        let dq_anti = [ri(1), ri(-1)];
        let dq_sync = [ri(1), ri(1)];
        let e_anti = quad_half(&m_r, &dq_anti);
        let e_sync = quad_half(&m_r, &dq_sync);
        if e_anti != ri(0) || e_sync != ri(2) {
            return Err(format!(
                "sinew-late-02 energies mismatch: anti={e_anti:?} sync={e_sync:?}"
            ));
        }
        // Diagonal mutant diag(1, 1) reports 1 J at both rates
        let m_diag = [[ri(1), ri(0)], [ri(0), ri(1)]];
        let e_diag_anti = quad_half(&m_diag, &dq_anti);
        let e_diag_sync = quad_half(&m_diag, &dq_sync);
        if e_diag_anti != ri(1) || e_diag_sync != ri(1) {
            return Err("sinew-late-02 diagonal mutant check failed".to_owned());
        }
        // Check late rows exist in `ka` (either by slug or allocated id keeping slug).
        let late1 = ka
            .all()
            .iter()
            .find(|r| r.slug == SINEW_LATE_TAGS[0])
            .ok_or("missing sinew-late-01")?;
        let late2 = ka
            .all()
            .iter()
            .find(|r| r.slug == SINEW_LATE_TAGS[1])
            .ok_or("missing sinew-late-02")?;
        if !truth_text(late1)?.contains("(1, 1) N·m")
            || !truth_text(late1)?.contains("FROB-REF-131")
        {
            return Err("sinew-late-01 truth missing generator or FROB-REF-131".to_owned());
        }
        if !truth_text(late2)?.contains("[[1, 1], [1, 1]]")
            || !truth_text(late2)?.contains("0 J")
            || !truth_text(late2)?.contains("2 J")
        {
            return Err("sinew-late-02 truth missing inertia or energies".to_owned());
        }
        checked += 4;
    }

    Ok(checked)
}

// ============================================================================
// 1. ka_rows_recompute
// ============================================================================

#[test]
fn ka_rows_recompute() {
    let (ws, is_override) = active_root();
    let (ka, _) = KnownAnswers::load(&ws).expect("load known_answers.toml");
    let checked = verify_sinew_recompute(&ka).unwrap_or_else(|e| panic!("recompute failed: {e}"));
    log_line(format_args!("KA_SINEW_RECOMPUTE checked={checked}"));
    assert!(
        checked >= 30,
        "expected >= 30 recomputed values, got {checked}"
    );

    // Negative control (on live runs): plant KA-305 equilibrium rise as 100 K
    // (the constant-resistance value) on a scratch copy and verify rejection.
    if !is_override {
        let mut rows = ka.all().to_vec();
        let row305 = rows
            .iter_mut()
            .find(|r| r.id == "KA-305")
            .expect("KA-305 present");
        let bad_truth = row305
            .truth
            .value
            .as_str()
            .expect("KA-305 text truth")
            .replace("164.7 K", "100 K");
        assert!(
            bad_truth.contains("= 100 K"),
            "planted text must mutate rise"
        );
        row305.truth.value = frob_core::registry::toml::Value::Str(bad_truth);
        let dir = scratch_dir("wrong-equilibrium");
        write_rel(&dir, KNOWN_ANSWERS_PATH, &format_registry_toml(&rows));
        let (planted_ka, _) = KnownAnswers::load(&dir).expect("load planted scratch KA");
        let err = verify_sinew_recompute(&planted_ka)
            .expect_err("wrong-equilibrium plant (KA-305 = 100 K) must fail recompute");
        assert!(
            err.contains("KA-305") && err.contains("100") && err.contains("164.7"),
            "unexpected wrong-equilibrium diagnostic: {err}"
        );
        log_line(format_args!("KA_REJECT wrong-equilibrium {err}"));
    }
}

// ============================================================================
// 2. registry_schema_and_append_only
// ============================================================================

#[test]
fn registry_schema_and_append_only() {
    let (ws, is_override) = active_root();
    let (ka, report) = load_and_validate(&ws, &ValidationOptions::for_root(&ws))
        .unwrap_or_else(|e| panic!("load_and_validate failed: {e}"));

    if !is_override {
        let plan = load_plan_time_seed(&ws).expect("load plan_time_835.toml");
        let cov = CoveragePlanTime::load(&ws).expect("load coverage_plan_time.toml");
        check_changes_are_dated(&cov, plan.all(), ka.all())
            .unwrap_or_else(|e| panic!("coverage changes_are_dated failed: {e}"));
        check_printouts_match(&ws, ka.all(), &report)
            .unwrap_or_else(|e| panic!("printouts mismatch: {e}"));

        // Verify section, tier, and sites match plan_time_835.toml for KA-293..=KA-337.
        for n in 293..=337 {
            let id = format!("KA-{n}");
            let live = ka.get(&id).unwrap_or_else(|| panic!("missing {id}"));
            let orig = plan.get(&id).unwrap_or_else(|| panic!("missing seed {id}"));
            assert_eq!(
                (&live.section, &live.tier, &live.sites),
                (&orig.section, &orig.tier, &orig.sites),
                "{id} drifted from plan-time metadata"
            );
        }
    }

    let sinew = sinew_rows(&ka);
    let numbered: Vec<&str> = sinew
        .iter()
        .filter(|r| !r.id.is_empty())
        .map(|r| r.id.as_str())
        .collect();
    let expected_ids: Vec<String> = (293..=337).map(|n| format!("KA-{n}")).collect();
    let expected_refs: Vec<&str> = expected_ids.iter().map(String::as_str).collect();
    assert_eq!(
        numbered, expected_refs,
        "Sinew numbered rows must be contiguous KA-293..=KA-337"
    );

    let late: Vec<&Row> = sinew
        .iter()
        .copied()
        .filter(|r| r.section == "§15.15")
        .collect();
    assert_eq!(late.len(), 2, "expected 2 §15.15 late rows");

    // Verify zero boundary-only flags and zero missing derivations across all 47 rows.
    for row in &sinew {
        let key = row_key(row);
        assert!(
            !is_no_stated_control(&row.control),
            "{key} missing control text"
        );
        assert!(
            !is_boundary_only(&row.control),
            "{key} flagged boundary-only"
        );
        let rep = report
            .row(key)
            .unwrap_or_else(|| panic!("missing report for {key}"));
        assert!(
            !rep.has_state(&Eligibility::ObligationDerivation),
            "{key} has obligation: derivation"
        );
        log_line(format_args!(
            "KA_SINEW\t{key}\t{}\t{}\t{}\t{}\t{}\t{}",
            row.tier,
            row.sites.join(","),
            row.tolerance,
            row.owner,
            row.due,
            rep.eligibility.label()
        ));
    }

    // Acceptance criterion 5: KA-334 was settled to `rel 1e-6` by pilot PILOT-SINEW-03 (N15b-22);
    // KA-336 was settled to `rel 0.005` by pilot PILOT-SINEW-02 (N15b-21); KA-337 is FACT with
    // ObligationRerun (not passable until pilot N15b-15 records its result).
    for id in ["KA-303", "KA-312", "KA-321", "KA-328"] {
        let row = ka.get(id).expect("to-set row present");
        assert_eq!(row.tolerance, Tolerance::ToSet, "{id} must be to-set");
        let rep = report.row(id).expect("report row");
        assert!(!rep.is_eligible(), "{id} must not be passable while to-set");
        assert!(rep.has_state(&Eligibility::ObligationTolerance), "{id}");
    }
    let row334 = ka.get("KA-334").expect("KA-334 row present");
    assert_eq!(
        row334.tolerance,
        Tolerance::Rel("1e-6".to_owned()),
        "KA-334 tolerance must be settled to rel 1e-6 by PILOT-SINEW-03 (N15b-22)"
    );
    let row336 = ka.get("KA-336").expect("KA-336 row present");
    assert_eq!(
        row336.tolerance,
        Tolerance::Rel("0.005".to_owned()),
        "KA-336 tolerance must be settled to rel 0.005 by PILOT-SINEW-02 (N15b-21)"
    );
    let rep337 = report.row("KA-337").expect("KA-337 report");
    assert!(
        !rep337.is_eligible(),
        "KA-337 must not be passable before pilot result"
    );
    assert!(
        rep337.has_state(&Eligibility::ObligationRerun),
        "KA-337 FACT row must carry ObligationRerun before pilot runs"
    );

    if !is_override {
        // Negative control 1: duplicate KA-305 fails append-only validation with `reused`.
        let mut dup_rows = ka.all().to_vec();
        let dup = ka.get("KA-305").expect("KA-305").clone();
        dup_rows.push(dup);
        let dup_err = validate_rows(&dup_rows, &ValidationOptions::for_root(&ws))
            .expect_err("duplicate KA-305 must fail");
        assert_eq!(
            dup_err.reason,
            Some(HarnessReason::Reused),
            "dup_err={dup_err}"
        );

        // Negative control 2: unknown field `status` or `owner_bead` is refused by loader.
        for bad_field in ["status = \"pass\"", "owner_bead = \"N15a-14\""] {
            let bad_doc = format!(
                "schema = \"frob.gauntlet.known-answers/1\"\n\n\
                 [[ka]]\n\
                 id = \"KA-305\"\n\
                 section = \"§15.7\"\n\
                 owner = \"GATE-SINEW-05\"\n\
                 fixture = \"sinew-thermal-card\"\n\
                 same_as = \"\"\n\
                 case = \"synthetic unknown field\"\n\
                 truth = {{ kind = \"text\", value = \"164.7 K\" }}\n\
                 tolerance = {{ kind = \"gate\", id = \"GATE-SINEW-05\" }}\n\
                 tier = \"G1\"\n\
                 sites = [\"host\"]\n\
                 control = {{ text = \"constant resistance\", nc = [] }}\n\
                 derivation = \"docs/derivations/sinew-thermal-card.md\"\n\
                 label = \"DESIGN\"\n\
                 due = \"M1\"\n\
                 printed = \"\"\n\
                 slug = \"\"\n\
                 {bad_field}\n"
            );
            let err = KnownAnswers::parse_bytes(bad_doc.as_bytes(), KNOWN_ANSWERS_PATH)
                .expect_err("unknown field must be refused");
            assert!(
                err.message.contains("unknown")
                    || err.message.contains("status")
                    || err.message.contains("owner_bead"),
                "unexpected unknown-field error: {err}"
            );
            log_line(format_args!("KA_REJECT unknown-field {err}"));
        }
    }
}

// ============================================================================
// 3. owner_beads_exist
// ============================================================================

#[test]
fn owner_beads_exist() {
    let ws = real_workspace_root();
    let (ka, _) = KnownAnswers::load(&ws).expect("load known_answers.toml");
    let idmap_bytes =
        fs::read(ws.join("planning/fable/beads/integration/load_state/main/idmap.json"))
            .expect("read idmap.json");
    let limits = Limits::default();
    let idmap_doc = json::admit(&idmap_bytes, &limits).expect("parse idmap.json");

    let mut owner_keys = BTreeSet::new();
    let mut rows_with_owner = 0usize;
    for row in sinew_rows(&ka) {
        let key = row_key(row);
        let deriv = load_derivation_file(&ws, &row.derivation)
            .unwrap_or_else(|e| panic!("{key} derivation parse error: {e}"))
            .unwrap_or_else(|| panic!("{key} missing derivation file `{}`", row.derivation));
        assert!(
            deriv.front_matter.serves_row(row),
            "{key} not listed in `{}`",
            row.derivation
        );
        let entry = deriv
            .front_matter
            .row_entries
            .iter()
            .find(|e| e.id == key)
            .unwrap_or_else(|| panic!("{key} missing [[row]] entry in `{}`", row.derivation));
        let carrier_str = entry
            .carrier
            .as_deref()
            .unwrap_or_else(|| panic!("{key} missing carrier in `{}`", row.derivation));
        let carriers: Vec<&str> = carrier_str
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        assert!(!carriers.is_empty(), "{key} has zero carriers");
        assert!(!entry.tests.is_empty(), "{key} has zero test bindings");
        for bead in &carriers {
            assert!(
                idmap_doc.root().get(bead).is_some(),
                "{key} names unknown carrier bead `{bead}`"
            );
            owner_keys.insert((*bead).to_owned());
        }
        for spec in &entry.tests {
            let (_, bead) = spec
                .strip_suffix(')')
                .and_then(|s| s.split_once(" ("))
                .unwrap_or_else(|| panic!("{key} malformed test spec `{spec}`"));
            assert!(
                idmap_doc.root().get(bead).is_some(),
                "{key} test `{spec}` names unknown bead `{bead}`"
            );
            owner_keys.insert(bead.to_owned());
        }
        rows_with_owner += 1;
    }
    assert_eq!(
        rows_with_owner, 47,
        "all 45 + 2 Sinew rows must name owner beads"
    );

    // Verify every resolved bead ID also exists in `.beads/issues.jsonl`.
    let issues_text =
        fs::read_to_string(ws.join(".beads/issues.jsonl")).expect("read issues.jsonl");
    for key in &owner_keys {
        let bead_id = idmap_doc
            .root()
            .get(key)
            .and_then(|v| v.as_str())
            .expect("bead id string");
        assert!(
            issues_text.contains(bead_id),
            "owner bead `{key}` ({bead_id}) missing from .beads/issues.jsonl"
        );
    }
    log_line(format_args!(
        "KA_SINEW_OWNERS rows={rows_with_owner} distinct_beads={}",
        owner_keys.len()
    ));
}

// ============================================================================
// 4. ka337_control_set_by_pilot (and Round-4 Note 1 for KA-334)
// ============================================================================

#[test]
fn ka337_control_set_by_pilot() {
    let ws = real_workspace_root();
    let (ka, report) = load_and_validate(&ws, &ValidationOptions::for_root(&ws))
        .expect("load_and_validate live registry");

    let row337 = ka.get("KA-337").expect("KA-337 present");
    assert_eq!(row337.label, "FACT", "KA-337 must carry label FACT");
    assert_eq!(
        row337.tolerance,
        Tolerance::Rel("0.10".to_owned()),
        "KA-337 tolerance must be 10% of fade"
    );
    assert!(
        row337.control.text.contains("(set: N15b-15)"),
        "KA-337 control.text must carry (set: N15b-15)"
    );
    assert!(
        row337.control.text.contains("dominant-coefficient-30pct"),
        "KA-337 control.text must name plant `dominant-coefficient-30pct`"
    );
    assert_eq!(
        extract_plant_ids(&row337.control.text),
        vec!["N15b-15:dominant-coefficient-30pct"]
    );
    assert_eq!(row337.derivation, AGEING_DERIVATION);
    let deriv = load_derivation_file(&ws, &row337.derivation)
        .expect("parse KA-337 derivation")
        .expect("KA-337 derivation exists");
    let entry = deriv
        .front_matter
        .row_entries
        .iter()
        .find(|e| e.id == "KA-337")
        .expect("KA-337 row entry");
    assert_eq!(entry.carrier.as_deref(), Some("N15b-15"));
    assert_eq!(entry.owing.as_deref(), Some("N15b-15"));
    let rep337 = report.row("KA-337").expect("KA-337 report");
    assert!(
        rep337.has_state(&Eligibility::ObligationRerun),
        "KA-337 must carry ObligationRerun until N15b-15 pilot records a result"
    );

    // Round-4 Review Note 1 (slice S-06): KA-334 carries N15b-36's two rotor plants.
    let row334 = ka.get("KA-334").expect("KA-334 present");
    assert!(
        row334.control.text.contains("(set: N15b-36)"),
        "KA-334 control.text must carry (set: N15b-36) per Round-4 Note 1"
    );
    assert_eq!(
        extract_plant_ids(&row334.control.text),
        vec![
            "N15b-36:mutant-rotor-no-air-port",
            "N15b-36:mutant-rotor-hover-only-inflow",
        ]
    );
}

// ============================================================================
// 5. sinew_late_rows_tagged
// ============================================================================

#[test]
fn sinew_late_rows_tagged() {
    let (ws, is_override) = active_root();
    let mut ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("validate allocations.toml");

    let blocks: Vec<_> = ledger
        .blocks
        .iter()
        .filter(|b| b.registry == RegistryKind::Ka && b.owner == "N15-KA")
        .collect();
    assert_eq!(
        blocks.len(),
        1,
        "expected exactly one N15-KA block in allocations.toml"
    );
    let req = blocks[0];
    assert_eq!(req.section, "§15.15");
    assert_eq!(req.count, 2);
    assert_eq!(req.milestone.as_deref(), Some("M1"));
    assert_eq!(req.tags, SINEW_LATE_TAGS);

    let pending = req.is_pending();
    if pending {
        issue_pending(&mut ledger, ALLOCATIONS_PATH).expect("preview issue_pending");
    }
    let issued = ledger.issued_blocks_for_owner(RegistryKind::Ka, "N15-KA");
    assert_eq!(issued.len(), 1);
    let first = issued[0].first.expect("issued first");
    assert_eq!(issued[0].last, Some(first + 1));
    let expected_ids = [
        RegistryKind::Ka.format_id(first),
        RegistryKind::Ka.format_id(first + 1),
    ];

    let (ka, _) = KnownAnswers::load(&ws).expect("load known_answers.toml");
    let late: Vec<&Row> = sinew_rows(&ka)
        .into_iter()
        .filter(|r| r.section == "§15.15")
        .collect();
    assert_eq!(late.len(), 2);
    for (idx, row) in late.iter().enumerate() {
        assert_eq!(row.fixture, "one-rotor-coupled");
        assert_eq!(row.same_as, "");
        assert_eq!(row.owner, "GATE-SINEW-10");
        assert_eq!(row.slug, SINEW_LATE_TAGS[idx]);
        assert_eq!(row.derivation, ONE_ROTOR_DERIVATION);
        if pending {
            assert!(row.id.is_empty(), "unissued late row must keep empty id");
            assert_eq!(row_key(row), SINEW_LATE_TAGS[idx]);
        } else {
            assert_eq!(row.id, expected_ids[idx]);
        }
    }

    // In milestone-exit mode (`FROB_MILESTONE_EXIT=1`), check provisional tags on active_root.
    if at_exit() {
        let errs = validate_provisional_tags(&ws, &ledger, "M1", &[]);
        if let Err(violations) = errs {
            let sinew_v: Vec<_> = violations.iter().filter(|v| v.owner == "N15-KA").collect();
            assert!(
                sinew_v.is_empty(),
                "provisional-tag-past-due for N15-KA at M1 exit: {sinew_v:?}"
            );
        }
    }

    // Negative control (on live runs): a §15.15 tag left in a derivation file body fails at M1 exit.
    if !is_override {
        let mut doc =
            fs::read_to_string(ws.join(ONE_ROTOR_DERIVATION)).expect("read one-rotor-coupled.md");
        doc.push_str("\nsinew-late-01\n");
        let dir = scratch_dir("tag-past-due");
        write_rel(&dir, ONE_ROTOR_DERIVATION, &doc);
        validate_provisional_tags(&dir, &ledger, "M0", &[])
            .expect("M0 exit must not fail on M1 tag");
        let errs = validate_provisional_tags(&dir, &ledger, "M1", &[])
            .expect_err("M1 exit must refuse sinew-late-01 left in derivation body");
        assert!(
            errs.iter()
                .any(|v| v.reason == HarnessReason::ProvisionalTagPastDue
                    && v.tag == SINEW_LATE_TAGS[0]
                    && v.owner == "N15-KA"
                    && v.file == ONE_ROTOR_DERIVATION),
            "expected ProvisionalTagPastDue for sinew-late-01, got {errs:?}"
        );
        log_line(format_args!(
            "KA_REJECT tag-past-due provisional-tag-past-due {}",
            dir.display()
        ));
    }
}

// ============================================================================
// 6. every_gate_has_control
// ============================================================================

#[test]
fn every_gate_has_control() {
    let ws = real_workspace_root();
    let (live_ka, _) = KnownAnswers::load(&ws).expect("load known_answers.toml");
    let (live_controls, _) = Controls::load(&ws).expect("load controls.toml");

    // N15-KA writes zero controls.toml records by hand.
    for row in sinew_rows(&live_ka) {
        assert!(
            row.control.nc.is_empty(),
            "N15-KA must not hand-populate control.nc on `{}`",
            row_key(row)
        );
    }
    for n in 293..=337 {
        let seed_id = format!("KA-{n}");
        assert!(
            !live_controls.all().iter().any(|c| c.seed == seed_id),
            "controls.toml must not contain hand-written row seeded by {seed_id}"
        );
    }

    // Preview N38b-05 seeding on a scratch copy where pending KA blocks are allocated.
    let mut ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    let issue_rep = issue_pending(&mut ledger, ALLOCATIONS_PATH).expect("preview issue_pending");
    let tag_to_id: BTreeMap<String, String> = issue_rep
        .tag_table
        .iter()
        .filter(|t| t.registry == RegistryKind::Ka)
        .map(|t| (t.tag.clone(), RegistryKind::Ka.format_id(t.number)))
        .collect();

    let mut rows_resolved = live_ka.all().to_vec();
    for row in &mut rows_resolved {
        if row.id.is_empty()
            && let Some(new_id) = tag_to_id.get(&row.slug)
        {
            row.id = new_id.clone();
        }
    }
    let resolved_ka =
        KnownAnswers::parse_str(&format_registry_toml(&rows_resolved), KNOWN_ANSWERS_PATH)
            .expect("parse resolved known_answers.toml");

    let pilots = load_register(&ws).expect("load pilots.toml");
    let gates = GateRegistry::load(&ws).expect("load registries/gates.toml");
    let (mut rule_gates, exists) = RuleGates::load(&ws).expect("load rule_gates.toml");
    if !exists {
        rule_gates = RuleGates::derive_from_workspace(&ws, &gates);
    }
    let out = seed_in_memory(SeedInput {
        root: &ws,
        counterexamples: Counterexamples::load(&ws)
            .expect("load counterexamples.toml")
            .0,
        known_answers: resolved_ka,
        controls: live_controls,
        gates,
        rule_gates,
        seed_map: SeedMap::load(&ws).expect("load seed_map.toml").0,
        existing_findings: SeedFindings::load(&ws).expect("load seed_findings.toml").0,
        pilots: Some(&pilots),
    })
    .expect("seed_in_memory preview");

    // Every Sinew row (45 numbered + 2 §15.15) receives >= 1 control record after seeding.
    let mut sinew_seeded = 0usize;
    for row in out
        .known_answers
        .iter()
        .filter(|r| r.section.starts_with("§15."))
    {
        assert!(
            !row.control.nc.is_empty(),
            "Sinew row `{}` received zero seeded controls",
            row_key(row)
        );
        sinew_seeded += 1;
    }
    assert_eq!(sinew_seeded, 47);

    // Verify Round-4 Note 1 seeding on KA-334: two mutation controls with exact feature names.
    let ka334 = out
        .known_answers
        .iter()
        .find(|r| r.id == "KA-334")
        .expect("seeded KA-334");
    assert_eq!(
        ka334.control.nc.len(),
        2,
        "KA-334 must seed 2 rotor controls"
    );
    let features_334: BTreeSet<&str> = ka334
        .control
        .nc
        .iter()
        .map(|nc| {
            let c = out
                .controls
                .iter()
                .find(|c| c.id == *nc)
                .expect("KA-334 control");
            assert_eq!(c.kind, ControlKind::Mutation);
            assert!(c.gate.iter().any(|g| g == "KILL-SINEW-ROTOR"));
            c.feature.as_deref().expect("KA-334 feature")
        })
        .collect();
    assert_eq!(
        features_334,
        BTreeSet::from(["mutant-rotor-no-air-port", "mutant-rotor-hover-only-inflow"])
    );

    // Every gate GATE-SINEW-01..=10 and KILL-SINEW-{ROTOR,SEA,AGE} has >= 1 control record.
    for n in 1..=10 {
        let gid = format!("GATE-SINEW-{n:02}");
        let count = out
            .controls
            .iter()
            .filter(|c| c.gate.iter().any(|g| g == &gid))
            .count();
        assert!(count >= 1, "{gid} has zero seeded controls");
        log_line(format_args!("KA_SINEW_GATE {gid} controls={count}"));
    }
    for kill in ["KILL-SINEW-ROTOR", "KILL-SINEW-SEA", "KILL-SINEW-AGE"] {
        let count = out
            .controls
            .iter()
            .filter(|c| c.gate.iter().any(|g| g == kill))
            .count();
        assert!(count >= 1, "{kill} has zero seeded controls");
    }

    // Two-pass idempotent seed_tree + PO-GAUNT-03 join_tree on a live scratch copy.
    let dir = scratch_dir("seed_join_live");
    for rel in [
        "franken-stack.lock",
        "Cargo.toml",
        GATES_PATH,
        RISKS_PATH,
        RULE_GATES_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RELATIONS_PATH,
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        SEED_MAP_PATH,
        "crates/frob-conformance/registry/seed_findings.toml",
        PILOTS_PATH,
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
    ] {
        let from = ws.join(rel);
        if from.is_file() {
            let to = dir.join(rel);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).expect("mkdir");
            }
            fs::copy(&from, &to).expect("copy live registry");
        }
    }
    #[cfg(unix)]
    for d in ["docs", "receipts"] {
        let from = ws.join(d);
        let to = dir.join(d);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to).expect("symlink support dir");
        }
    }
    let _ = seed_tree(&dir, None).expect("seed_tree pass 1");
    let r2 = seed_tree(&dir, None).expect("seed_tree pass 2");
    assert!(r2.is_noop(), "second seeding pass must be idempotent");
    let join_rep = join_tree(&dir, JoinOptions::default()).expect("join_tree");
    assert!(
        join_rep.is_ok(),
        "PO-GAUNT-03 join_tree failed after adding N15-KA:\n{}",
        join_rep.format_summary()
    );
}

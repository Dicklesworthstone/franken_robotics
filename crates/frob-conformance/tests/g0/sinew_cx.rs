#![deny(unsafe_code)]

//! Sinew counterexample registry G0 law suite (`N15-CX`, Appendix N.12, §15.7–§15.15,
//! `CX-135..=CX-143` + late block `CX-595..=CX-598`, slugs `coupled-torque-box`,
//! `shared-rotor-diagonal`, `power-balance-sign-blind`, `linkage-constant-ratio`).
//!
//! Invoked via `FROB_TEST_SEED=0 cargo test -p frob-conformance --test g0_laws -- registry::sinew_cx`.
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates committed files, never deletes files).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_cx_rows, validate_ledger,
    validate_provisional_tags,
};
use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::control_runner::history::CONTROL_HISTORY_PATH;
use frob_conformance::controls::{
    CONTROLS_PATH, ControlReason, load_and_validate as validate_controls, serialize_controls_file,
};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RISKS_PATH, RULE_GATES_PATH,
    SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH, SEED_MAP_PATH, join_tree, seed_tree,
    validate_report as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::pilots::load_register as load_pilots;
use frob_conformance::reasons::HarnessReason;
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable,
};
use frob_core::evidence::DetClass;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, ControlState, Counterexample, Counterexamples,
    KNOWN_ANSWERS_PATH, PlanCase, RELATIONS_PATH,
};

const PLAN_SINEW_IDS: [&str; 9] = [
    "CX-135", "CX-136", "CX-137", "CX-138", "CX-139", "CX-140", "CX-141", "CX-142", "CX-143",
];

const LATE_SINEW_SLUGS: [&str; 4] = [
    "coupled-torque-box",
    "shared-rotor-diagonal",
    "power-balance-sign-blind",
    "linkage-constant-ratio",
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N15_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn scratch_dir(tag: &str) -> Result<PathBuf, String> {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n15-cx")
        .join(format!("{tag}-{}-{seq}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|e| format!("create scratch dir `{}`: {e}", dir.display()))?;
    Ok(dir)
}

fn stage_registry_tree(src: &Path, dst: &Path) -> Result<(), String> {
    let rels = [
        GATES_PATH,
        RISKS_PATH,
        ALLOCATIONS_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        RELATIONS_PATH,
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        CONTROL_HISTORY_PATH,
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/coverage_plan_time.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
    ];
    for rel in rels {
        let sp = src.join(rel);
        if sp.is_file() {
            let dp = dst.join(rel);
            if let Some(parent) = dp.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("mkdir `{}`: {e}", parent.display()))?;
            }
            fs::copy(&sp, &dp).map_err(|e| format!("copy `{rel}`: {e}"))?;
        }
    }
    #[cfg(unix)]
    for dir_rel in ["docs", "receipts"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to)
                .map_err(|e| format!("symlink `{dir_rel}`: {e}"))?;
        }
    }
    Ok(())
}

fn late_sinew_ids(root: &Path) -> Result<Vec<String>, String> {
    let ledger = AllocationLedger::load(root).map_err(|e| format!("load allocations.toml: {e}"))?;
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N15-CX")
        .ok_or_else(|| "missing N15-CX block in allocations.toml".to_owned())?;
    let first = blk
        .first
        .ok_or_else(|| "N15-CX block missing `first`".to_owned())?;
    let last = blk
        .last
        .ok_or_else(|| "N15-CX block missing `last`".to_owned())?;
    if blk.count != 4 || (last - first + 1) != 4 {
        return Err(format!(
            "N15-CX block count/range invalid: count={} range={first}..={last}",
            blk.count
        ));
    }
    Ok((first..=last).map(|n| format!("CX-{n:03}")).collect())
}

fn all_sinew_ids(root: &Path) -> Result<Vec<String>, String> {
    let mut ids: Vec<String> = PLAN_SINEW_IDS.iter().map(|s| (*s).to_owned()).collect();
    ids.extend(late_sinew_ids(root)?);
    Ok(ids)
}

fn load_sinew_rows(root: &Path) -> Result<(Counterexamples, Vec<Counterexample>), String> {
    let (cxs, found) =
        Counterexamples::load(root).map_err(|e| format!("load counterexamples.toml: {e}"))?;
    if !found {
        return Err("counterexamples.toml missing".to_owned());
    }
    let ids = all_sinew_ids(root)?;
    let mut rows = Vec::with_capacity(ids.len());
    for id in &ids {
        let row = cxs
            .get(id)
            .ok_or_else(|| format!("missing Sinew counterexample `{id}`"))?;
        rows.push(row.clone());
    }
    Ok((cxs, rows))
}

fn check_plant_rows(rows: &[Counterexample], gate_ids: &BTreeSet<String>) -> Result<(), String> {
    for row in rows {
        if row.control_kind != ControlKind::Mutation {
            return Err(format!(
                "{}: expected control_kind=mutation, got {:?}",
                row.id, row.control_kind
            ));
        }
        if row.plant.is_empty() {
            return Err(format!("{}: mutation entry has empty plant", row.id));
        }
        for p in &row.plant {
            let Some((bead, feat)) = p.id.split_once(':') else {
                return Err(format!(
                    "{}: plant `{}` missing `<bead>:<feature>`",
                    row.id, p.id
                ));
            };
            if bead.trim().is_empty() || feat.trim().is_empty() {
                return Err(format!(
                    "{}: plant `{}` has empty bead or feature",
                    row.id, p.id
                ));
            }
            for g in p.gates.iter().flatten() {
                if !gate_ids.contains(g) {
                    return Err(format!(
                        "{}: unknown gate `{g}` on plant `{}`",
                        row.id, p.id
                    ));
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Arithmetic & mechanics unit tests (N15-CX Test Plan)
// ---------------------------------------------------------------------------

fn cx135_gear_impl() -> Result<String, String> {
    let eta = r(4, 5);
    let n_ratio = ri(10);
    let tau_joint = ri(10);
    let omega_joint = ri(1);
    let p_in = tau_joint.clone() * omega_joint.clone();
    let omega_m = n_ratio.clone() * omega_joint;

    // Wrong single-multiplier law: tau_joint = eta * N * tau_motor => tau_m = 1.25 N*m, 12.5 W.
    let tau_m_bad = tau_joint.clone() / (eta.clone() * n_ratio.clone());
    let p_m_bad = tau_m_bad.clone() * omega_m.clone();
    let p_created = p_m_bad.clone() - p_in.clone();
    if tau_m_bad != r(5, 4) || p_m_bad != r(25, 2) || p_created != r(5, 2) {
        return Err(format!(
            "single-eta mismatch: tau_m={tau_m_bad}, P_m={p_m_bad}, created={p_created}"
        ));
    }

    // Four-quadrant back-driving law: tau_m = eta * tau_joint / N = 0.8 N*m, P_m = 8 W, 2 W lost.
    let tau_m_ok = (eta * tau_joint) / n_ratio;
    let p_m_ok = tau_m_ok.clone() * omega_m;
    let p_lost = p_in - p_m_ok.clone();
    if tau_m_ok != r(4, 5) || p_m_ok != ri(8) || p_lost != ri(2) {
        return Err(format!(
            "4Q mismatch: tau_m={tau_m_ok}, P_m={p_m_ok}, lost={p_lost}"
        ));
    }
    Ok("single-eta 1.25 N*m / 12.5 W (+2.5 W created) vs 4Q 0.8 N*m / 8 W (2 W lost)".to_owned())
}

fn cx136_thermal_impl() -> Result<String, String> {
    let r0 = r(20, 100);
    let alpha = r(393, 100_000);
    let g_th = r(80, 100);
    let c_th = ri(120);
    let i_sq = ri(400);

    let s = i_sq.clone() * r0.clone() * alpha.clone();
    if s != r(3144, 10_000) {
        return Err(format!("s expected 0.3144, got {s}"));
    }
    let dt_const = (i_sq.clone() * r0.clone()) / g_th.clone();
    if dt_const != ri(100) {
        return Err(format!("const-R rise expected 100 K, got {dt_const}"));
    }
    let g_eff = g_th.clone() - s;
    let dt_rt = ((i_sq * r0.clone()) / g_eff.clone()).to_f64();
    let tau = (c_th / g_eff).to_f64();
    let t_lim = -tau * (1.0_f64 - 130.0_f64 / dt_rt).ln();

    let i_cont_const = (0.80_f64 * 130.0_f64 / 0.20_f64).sqrt();
    let i_cont_rt = i_cont_const / (1.0_f64 + 0.00393_f64 * 130.0_f64).sqrt();
    let i_crit = (0.80_f64 / (0.20_f64 * 0.00393_f64)).sqrt();

    if format!("{dt_rt:.1}") != "164.7"
        || format!("{tau:.1}") != "247.1"
        || format!("{t_lim:.0}") != "385"
        || format!("{i_cont_const:.1}") != "22.8"
        || format!("{i_cont_rt:.1}") != "18.6"
        || format!("{i_crit:.1}") != "31.9"
    {
        return Err(format!(
            "thermal mismatch: dT={dt_rt:.2} tau={tau:.2} t={t_lim:.1} I={i_cont_const:.2}/{i_cont_rt:.2}/{i_crit:.2}"
        ));
    }
    Ok(
        "s=0.3144 W/K, rise 100->164.7 K, tau=247.1 s, t=385 s, I_cont 22.8->18.6 A, I_crit=31.9 A"
            .to_owned(),
    )
}

fn cx137_slope_impl() -> Result<String, String> {
    let r0 = 0.20_f64;
    let alpha = 0.00393_f64;
    let alpha_b = -0.0011_f64;
    let g_th = 0.80_f64;
    let i_slope = (g_th / (r0 * (alpha - 2.0 * alpha_b))).sqrt();
    if format!("{i_slope:.1}") != "25.5" {
        return Err(format!("slope estimate expected 25.5 A, got {i_slope:.3}"));
    }
    // Exact convex tangency: maximize I_0(dT) = sqrt(G * dT * (1 + alpha_B*dT)^2 / (R_0*(1 + alpha*dT))).
    let mut i_tangency = 0.0_f64;
    for k in 1..90_000u32 {
        let dt = f64::from(k) * 0.01;
        let b_fac = 1.0 + alpha_b * dt;
        if b_fac <= 0.0 {
            break;
        }
        let i0 = (g_th * dt * b_fac * b_fac / (r0 * (1.0 + alpha * dt))).sqrt();
        if i0 > i_tangency {
            i_tangency = i0;
        }
    }
    let i_limit =
        (g_th * 130.0 * (1.0 + alpha_b * 130.0).powi(2) / (r0 * (1.0 + alpha * 130.0))).sqrt();
    if format!("{i_tangency:.1}") != "16.5" || format!("{i_limit:.1}") != "15.9" {
        return Err(format!(
            "tangency mismatch: I_tang={i_tangency:.3} A, I_lim={i_limit:.3} A"
        ));
    }
    Ok(format!(
        "slope={i_slope:.1} A vs exact tangency={i_tangency:.1} A (limit {i_limit:.1} A)"
    ))
}

fn cx138_cold_start_impl() -> Result<String, String> {
    let rise_20s = 164.7_f64 * (1.0_f64 - (-20.0_f64 / 247.0_f64).exp());
    if format!("{rise_20s:.1}") != "12.8" {
        return Err(format!(
            "cold-start 20 s rise expected 12.8 K, got {rise_20s:.3}"
        ));
    }
    Ok(format!(
        "20 s cold start rise = {rise_20s:.1} K vs 164.7 K eq"
    ))
}

fn cx139_envelope_impl() -> Result<String, String> {
    let lambda = 0.010_f64;
    let ind = 100.0e-6_f64;
    let i_max = 40.0_f64;
    let v_bus = 48.0_f64;
    let v_lim = v_bus / 2.0_f64.sqrt();
    let omega_base = v_lim / (lambda * lambda + (ind * i_max).powi(2)).sqrt();
    let omega_nl = v_lim / lambda;
    let omega = 1.5_f64 * omega_base;
    let psi_lim_sq = (v_lim / omega).powi(2);
    let i_d = (psi_lim_sq - lambda * lambda - (ind * i_max).powi(2)) / (2.0 * lambda * ind);
    let i_q = (i_max * i_max - i_d * i_d).sqrt();
    let torque_pct = (i_q / i_max) * 100.0;
    if format!("{v_lim:.2}") != "33.94"
        || format!("{omega_base:.0}") != "3151"
        || format!("{omega_nl:.0}") != "3394"
        || format!("{i_d:.1}") != "-32.2"
        || format!("{i_q:.1}") != "23.7"
        || format!("{torque_pct:.0}") != "59"
    {
        return Err(format!(
            "envelope mismatch: V_lim={v_lim:.2}, wb={omega_base:.1}, wnl={omega_nl:.1}, id={i_d:.2}, iq={i_q:.2}, pct={torque_pct:.1}"
        ));
    }
    Ok("V_lim=33.94 V, wb=3151, wnl=3394 rad/s; 1.5*wb: id=-32.2 A, iq=23.7 A (59%)".to_owned())
}

fn cx140_differential_impl() -> Result<String, String> {
    // q = T*theta, T = [[1/2, 1/2], [1/2, -1/2]] => T^-1 = [[1, 1], [1, -1]].
    let tinv = [[ri(1), ri(1)], [ri(1), ri(-1)]];
    for (j1, j2) in [(ri(2), ri(1)), (ri(3), ri(5))] {
        let diag_j = [j1.clone(), j2.clone()];
        let mut refl = [[ri(0), ri(0)], [ri(0), ri(0)]];
        for r_idx in 0..2 {
            for c_idx in 0..2 {
                let mut acc = ri(0);
                for k in 0..2 {
                    acc = acc + tinv[k][r_idx].clone() * diag_j[k].clone() * tinv[k][c_idx].clone();
                }
                refl[r_idx][c_idx] = acc;
            }
        }
        let expected: [[Rat; 2]; 2] = [
            [j1.clone() + j2.clone(), j1.clone() - j2.clone()],
            [j1.clone() - j2.clone(), j1 + j2],
        ];
        if refl != expected {
            return Err(format!(
                "reflected inertia mismatch: {refl:?} != {expected:?}"
            ));
        }
    }
    Ok("T^-T diag(J1, J2) T^-1 = [[J1+J2, J1-J2], [J1-J2, J1+J2]] exact".to_owned())
}

fn cx141_bus_impl() -> Result<String, String> {
    let e_v = ri(48);
    let r_ohm = r(8, 100);
    let p_max = (e_v.clone() * e_v) / (ri(4) * r_ohm);
    if p_max != ri(7200) {
        return Err(format!("P_max expected 7200 W, got {p_max}"));
    }
    let disc = 48.0_f64 * 48.0_f64 - 4.0_f64 * 0.08_f64 * 1800.0_f64;
    if (disc - 1728.0_f64).abs() > 1e-12 {
        return Err(format!("discriminant expected 1728, got {disc}"));
    }
    let current = (48.0_f64 - disc.sqrt()) / 0.16_f64;
    let voltage = 48.0_f64 - 0.08_f64 * current;
    if format!("{current:.1}") != "40.2"
        || format!("{voltage:.1}") != "44.8"
        || (voltage * current - 1800.0_f64).abs() > 1e-9
    {
        return Err(format!(
            "bus operating point mismatch: I={current:.3} A, V={voltage:.3} V"
        ));
    }
    Ok("P_max=7200 W; at 1800 W: I=40.2 A, V=44.8 V".to_owned())
}

fn late_torque_box_impl() -> Result<String, String> {
    // C = [10, 10], |tau_m| <= 1/10 => C^T * tau_m = (t, t), |t| <= 1.
    let generator = [ri(10) * r(1, 10), ri(10) * r(1, 10)];
    if generator != [ri(1), ri(1)] {
        return Err(format!("generator mismatch: {generator:?}"));
    }
    // Check (1, -1) is not a scalar multiple of (1, 1): determinant of [[1, 1], [1, -1]] = -2 != 0.
    let det = generator[0].clone() * ri(-1) - generator[1].clone() * ri(1);
    if det == ri(0) {
        return Err("(1, -1) unexpectedly collinear with (1, 1)".to_owned());
    }
    Ok("generator (1, 1) N*m; (1, -1) outside image (det=-2)".to_owned())
}

fn late_rotor_energy_impl() -> Result<String, String> {
    let c = [ri(10), ri(10)];
    let j_r = r(1, 100);
    let mut m_refl = [[ri(0), ri(0)], [ri(0), ri(0)]];
    for r_idx in 0..2 {
        for col in 0..2 {
            m_refl[r_idx][col] = c[r_idx].clone() * j_r.clone() * c[col].clone();
        }
    }
    if m_refl != [[ri(1), ri(1)], [ri(1), ri(1)]] {
        return Err(format!("reflected matrix mismatch: {m_refl:?}"));
    }
    let quad = |m: &[[Rat; 2]; 2], q: &[Rat; 2]| -> Rat {
        r(1, 2)
            * (q[0].clone() * (m[0][0].clone() * q[0].clone() + m[0][1].clone() * q[1].clone())
                + q[1].clone() * (m[1][0].clone() * q[0].clone() + m[1][1].clone() * q[1].clone()))
    };
    let diag = [[ri(1), ri(0)], [ri(0), ri(1)]];
    let q_opp = [ri(1), ri(-1)];
    let q_same = [ri(1), ri(1)];
    if quad(&m_refl, &q_opp) != ri(0)
        || quad(&m_refl, &q_same) != ri(2)
        || quad(&diag, &q_opp) != ri(1)
        || quad(&diag, &q_same) != ri(1)
    {
        return Err("rotor energy comparison failed".to_owned());
    }
    Ok(
        "C^T J_r C = [[1,1],[1,1]]: 0 J at (1,-1) and 2 J at (1,1) vs diagonal 1 J twice"
            .to_owned(),
    )
}

fn late_sign_impl() -> Result<String, String> {
    let e = [ri(2), ri(3)];
    let k = ri(4);
    let r_pos = [k.clone() * e[1].clone(), -k.clone() * e[0].clone()];
    let r_neg = [-k.clone() * e[1].clone(), k * e[0].clone()];
    let p_pos = e[0].clone() * r_pos[0].clone() + e[1].clone() * r_pos[1].clone();
    let p_neg = e[0].clone() * r_neg[0].clone() + e[1].clone() * r_neg[1].clone();
    if r_pos != [ri(12), ri(-8)] || r_neg != [ri(-12), ri(8)] || p_pos != ri(0) || p_neg != ri(0) {
        return Err(format!(
            "sign-blind power check failed: {r_pos:?} / {r_neg:?}"
        ));
    }
    Ok("(12, -8) and (-12, 8) both give power 2*12 + 3*(-8) = 0".to_owned())
}

// ---------------------------------------------------------------------------
// Registry, seeding, join, and negative-control tests (N15-CX Test Plan)
// ---------------------------------------------------------------------------

fn cx_registry_sinew_complete_impl(root: &Path) -> Result<String, String> {
    let (cxs, rows) = load_sinew_rows(root)?;
    if rows.len() != 13 {
        return Err(format!(
            "expected 13 Sinew CX entries, found {}",
            rows.len()
        ));
    }
    let report = validate_cx(&cxs, &CxValidationOptions::for_root(root));
    if !report.is_ok() {
        return Err(format!("counterexamples.toml invalid: {:?}", report.errors));
    }
    let ch = report
        .chapters
        .iter()
        .find(|c| c.bead == "N15-CX")
        .ok_or_else(|| "missing N15-CX chapter count".to_owned())?;
    if ch.present != 9 || ch.expected != 9 || ch.pending {
        return Err(format!("N15-CX chapter mismatch: {ch:?}"));
    }
    for row in &rows {
        if !row.numeric || row.plan_case != PlanCase::Numbers {
            return Err(format!(
                "{}: expected numeric=true, plan_case=numbers",
                row.id
            ));
        }
    }

    // power-balance-sign-blind MUST be FACT with rerun = false.
    let late = late_sinew_ids(root)?;
    let sign_row = cxs
        .get(&late[2])
        .ok_or_else(|| format!("missing {}", late[2]))?;
    if !sign_row.label.starts_with("FACT ")
        || !sign_row.label.contains("interconnection.rs:91")
        || sign_row.rerun != Some(false)
    {
        return Err(format!(
            "{} must be FACT with rerun=false, got label={:?} rerun={:?}",
            sign_row.id, sign_row.label, sign_row.rerun
        ));
    }

    // Seed twice + join on an isolated scratch copy (13 entries -> 15 controls).
    let scratch = scratch_dir("sinew-seed-join")?;
    stage_registry_tree(root, &scratch)?;
    let pilots = load_pilots(&scratch).ok();
    let first_seed = seed_tree(&scratch, pilots.as_ref())
        .map_err(|e| format!("first scratch seed_tree failed: {e}"))?;
    let second_seed = seed_tree(&scratch, pilots.as_ref())
        .map_err(|e| format!("second scratch seed_tree failed: {e}"))?;
    if second_seed.controls_changed || second_seed.seed_map_changed {
        return Err("second seed_tree was not idempotent".to_owned());
    }

    let sinew_id_set: BTreeSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    let sinew_controls: Vec<_> = first_seed
        .controls
        .iter()
        .filter(|c| sinew_id_set.contains(c.seed.as_str()))
        .collect();
    if sinew_controls.len() != 15 {
        return Err(format!(
            "expected 15 seeded controls for N15-CX (1 per plant), got {}",
            sinew_controls.len()
        ));
    }
    let sign_ctrl = sinew_controls
        .iter()
        .find(|c| c.seed == sign_row.id)
        .ok_or("missing seeded control for power-balance-sign-blind")?;
    if sign_ctrl.state != ControlState::Obligation {
        return Err(format!(
            "FACT rerun=false control {} must be Obligation, got {:?}",
            sign_ctrl.id, sign_ctrl.state
        ));
    }
    for ctrl in &sinew_controls {
        if ctrl.gate.is_empty() {
            return Err(format!(
                "seeded control {} ({}) has no resolved gate",
                ctrl.id, ctrl.seed
            ));
        }
    }

    let join = join_tree(&scratch, JoinOptions::default())?;
    let sinew_join_errs: Vec<_> = join
        .findings
        .iter()
        .filter(|f| sinew_id_set.contains(f.record.as_str()))
        .collect();
    if !sinew_join_errs.is_empty() {
        return Err(format!("N15-CX join findings: {sinew_join_errs:?}"));
    }

    // Negative control: boundary-not-control must be rejected by BD-025's loader for CX-135 itself.
    let gates = GateRegistry::load(&scratch).map_err(|e| format!("load gates.toml: {e}"))?;
    let mut sample = first_seed
        .controls
        .into_iter()
        .find(|c| c.seed == "CX-135")
        .ok_or("missing seeded CX-135 control")?;
    let sample_id = sample.id.clone();
    sample.expect = "the request is refused at the limit".to_owned();
    sample.removed_check = None;
    let bad_toml = serialize_controls_file(&[sample]);
    let err_findings = validate_controls(&bad_toml, CONTROLS_PATH, None, &gates, &scratch)
        .expect_err("boundary-only expect must fail controls loader");
    if !err_findings
        .iter()
        .any(|f| f.record == sample_id && f.reason == ControlReason::BoundaryNotControl)
    {
        return Err(format!(
            "expected BoundaryNotControl finding for {sample_id}, got: {err_findings:?}"
        ));
    }

    Ok(
        "13 Sinew CX entries -> 15 seeded controls (1 Obligation, idempotent, join clean)"
            .to_owned(),
    )
}

fn cx_entries_have_kind_and_plant_impl(root: &Path) -> Result<String, String> {
    let (_cxs, rows) = load_sinew_rows(root)?;
    let gates = GateRegistry::load(root).map_err(|e| format!("load gates.toml: {e}"))?;
    let gate_ids: BTreeSet<String> = gates.all().iter().map(|g| g.id.clone()).collect();
    check_plant_rows(&rows, &gate_ids)?;
    let plant_count: usize = rows.iter().map(|r| r.plant.len()).sum();
    if plant_count != 15 {
        return Err(format!("expected 15 Sinew plants, found {plant_count}"));
    }

    // Negative control: empty plant on a mutation row must fail.
    let mut bad = rows;
    bad[0].plant.clear();
    if check_plant_rows(&bad, &gate_ids).is_ok() {
        return Err("empty plant was not rejected".to_owned());
    }
    Ok("13 Sinew entries carry mutation kind and 15 valid `<bead>:<feature>` plants".to_owned())
}

fn cx_sinew_block_request_impl(root: &Path) -> Result<String, String> {
    let ledger = AllocationLedger::load(root).map_err(|e| format!("load allocations.toml: {e}"))?;
    validate_ledger(&ledger, ALLOCATIONS_PATH)
        .map_err(|e| format!("allocations.toml invalid: {e}"))?;
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N15-CX")
        .ok_or_else(|| "missing N15-CX block in allocations.toml".to_owned())?;
    if blk.count != 4 || blk.section != "§15.15" || blk.tags != LATE_SINEW_SLUGS {
        return Err(format!("N15-CX block metadata mismatch: {blk:?}"));
    }
    let late = late_sinew_ids(root)?;
    let (cxs, _) =
        Counterexamples::load(root).map_err(|e| format!("load counterexamples.toml: {e}"))?;

    // Negative control: numbering outside N15-CX's block must fail `unallocated-number`.
    let mut mutated = cxs.all().to_vec();
    let first_late = mutated
        .iter_mut()
        .find(|r| r.id == late[0])
        .ok_or("missing first late Sinew row")?;
    first_late.id = "CX-9998".to_owned();
    let report = validate_cx(&cxs, &CxValidationOptions::for_root(root));
    let pending: Vec<(u64, u64)> = report
        .pending_chapters
        .iter()
        .map(|p| (p.start, p.end))
        .collect();
    let err = validate_cx_rows(
        &ledger,
        &mutated,
        COUNTEREXAMPLES_PATH,
        true,
        Some(&pending),
    )
    .expect_err("out-of-block CX-9998 must fail validate_cx_rows");
    if err.reason != HarnessReason::UnallocatedNumber {
        return Err(format!("expected unallocated-number, got {:?}", err.reason));
    }
    Ok(format!("N15-CX block {}..={} verified", late[0], late[3]))
}

fn cx_late_tags_mapped_impl(root: &Path) -> Result<String, String> {
    let ledger = AllocationLedger::load(root).map_err(|e| format!("load allocations.toml: {e}"))?;
    let late = late_sinew_ids(root)?;
    let (cxs, _) =
        Counterexamples::load(root).map_err(|e| format!("load counterexamples.toml: {e}"))?;
    for (id, slug) in late.iter().zip(LATE_SINEW_SLUGS) {
        let row = cxs.get(id).ok_or_else(|| format!("missing {id}"))?;
        if row.slug.as_deref() != Some(slug) {
            return Err(format!("{id}: expected slug `{slug}`, got {:?}", row.slug));
        }
        if row.id.contains("CX-SINEW-")
            || row.case.contains("CX-SINEW-")
            || row.rule.contains("CX-SINEW-")
        {
            return Err(format!(
                "{id}: provisional tag CX-SINEW-* leaked outside slug"
            ));
        }
    }
    // Negative control A: clearing an id inside the filled N15-CX block must fail with MissingNumber.
    let mut mutated = cxs.all().to_vec();
    let row0 = mutated
        .iter_mut()
        .find(|r| r.id == late[0])
        .ok_or("missing first late Sinew row")?;
    row0.id.clear();
    let report = validate_cx(&cxs, &CxValidationOptions::for_root(root));
    let pending: Vec<(u64, u64)> = report
        .pending_chapters
        .iter()
        .map(|p| (p.start, p.end))
        .collect();
    match validate_cx_rows(
        &ledger,
        &mutated,
        COUNTEREXAMPLES_PATH,
        true,
        Some(&pending),
    ) {
        Ok(()) => return Err("clearing id in filled N15-CX block must fail".to_owned()),
        Err(err) if err.reason == HarnessReason::MissingNumber => {}
        Err(err) => {
            return Err(format!("expected MissingNumber, got {:?}", err.reason));
        }
    }

    // Negative control B: leaving an unmapped provisional tag in counterexamples.toml at M1
    // must fail validate_provisional_tags with ProvisionalTagPastDue.
    let tmp = scratch_dir("late-tag-past-due")?;
    stage_registry_tree(root, &tmp)?;
    let cx_path = tmp.join(COUNTEREXAMPLES_PATH);
    let raw = fs::read_to_string(&cx_path).map_err(|e| format!("read scratch cx: {e}"))?;
    let needle = format!("id = \"{}\"", late[0]);
    let planted = raw.replacen(&needle, &format!("id = \"{}\"", LATE_SINEW_SLUGS[0]), 1);
    if planted == raw {
        return Err(format!("failed planting provisional tag for {}", late[0]));
    }
    fs::write(&cx_path, planted).map_err(|e| format!("write planted cx: {e}"))?;
    let scratch_ledger =
        AllocationLedger::load(&tmp).map_err(|e| format!("load scratch allocations: {e}"))?;
    match validate_provisional_tags(&tmp, &scratch_ledger, "M1", &[]) {
        Ok(()) => {
            return Err("unmapped provisional tag at M1 was not refused".to_owned());
        }
        Err(violations)
            if violations.iter().any(|v| {
                v.reason == HarnessReason::ProvisionalTagPastDue && v.tag == LATE_SINEW_SLUGS[0]
            }) => {}
        Err(violations) => {
            return Err(format!(
                "expected provisional-tag-past-due for {}, got {:?}",
                LATE_SINEW_SLUGS[0], violations
            ));
        }
    }
    Ok(format!(
        "N15-CX late tags mapped cleanly ({}..={})",
        late[0], late[3]
    ))
}

fn wrap(name: &'static str, res: Result<String, String>) -> Outcome {
    match res {
        Ok(detail) => Outcome::Pass {
            measured: Some(Measured::exact(name, detail, "exact", "exact")),
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
        },
        Err(msg) => Outcome::fail(format!("{name}: {msg}")),
    }
}

fn run_cx135(_: &mut Ctx) -> Outcome {
    wrap("registry::sinew_cx::cx135_gear", cx135_gear_impl())
}
fn run_cx136(_: &mut Ctx) -> Outcome {
    wrap("registry::sinew_cx::cx136_thermal", cx136_thermal_impl())
}
fn run_cx137(_: &mut Ctx) -> Outcome {
    wrap("registry::sinew_cx::cx137_slope", cx137_slope_impl())
}
fn run_cx138(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::sinew_cx::cx138_cold_start",
        cx138_cold_start_impl(),
    )
}
fn run_cx139(_: &mut Ctx) -> Outcome {
    wrap("registry::sinew_cx::cx139_envelope", cx139_envelope_impl())
}
fn run_cx140(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::sinew_cx::cx140_differential",
        cx140_differential_impl(),
    )
}
fn run_cx141(_: &mut Ctx) -> Outcome {
    wrap("registry::sinew_cx::cx141_bus", cx141_bus_impl())
}
fn run_late_torque_box(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::sinew_cx::late_torque_box",
        late_torque_box_impl(),
    )
}
fn run_late_rotor_energy(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::sinew_cx::late_rotor_energy",
        late_rotor_energy_impl(),
    )
}
fn run_late_sign(_: &mut Ctx) -> Outcome {
    wrap("registry::sinew_cx::late_sign", late_sign_impl())
}
fn run_complete(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::sinew_cx::cx_registry_sinew_complete",
        cx_registry_sinew_complete_impl(&active_root()),
    )
}
fn run_kind_plant(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::sinew_cx::cx_entries_have_kind_and_plant",
        cx_entries_have_kind_and_plant_impl(&active_root()),
    )
}
fn run_block(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::sinew_cx::cx_sinew_block_request",
        cx_sinew_block_request_impl(&active_root()),
    )
}
fn run_late_tags(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::sinew_cx::cx_late_tags_mapped",
        cx_late_tags_mapped_impl(&active_root()),
    )
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    if base.tier() != Tier::G0Laws {
        return Ok(base);
    }
    let mut entries = base.entries().to_vec();
    type Spec = (&'static str, fn(&mut Ctx) -> Outcome);
    let specs: &[Spec] = &[
        ("registry::sinew_cx::cx135_gear", run_cx135),
        ("registry::sinew_cx::cx136_thermal", run_cx136),
        ("registry::sinew_cx::cx137_slope", run_cx137),
        ("registry::sinew_cx::cx138_cold_start", run_cx138),
        ("registry::sinew_cx::cx139_envelope", run_cx139),
        ("registry::sinew_cx::cx140_differential", run_cx140),
        ("registry::sinew_cx::cx141_bus", run_cx141),
        ("registry::sinew_cx::late_torque_box", run_late_torque_box),
        (
            "registry::sinew_cx::late_rotor_energy",
            run_late_rotor_energy,
        ),
        ("registry::sinew_cx::late_sign", run_late_sign),
        (
            "registry::sinew_cx::cx_registry_sinew_complete",
            run_complete,
        ),
        (
            "registry::sinew_cx::cx_entries_have_kind_and_plant",
            run_kind_plant,
        ),
        ("registry::sinew_cx::cx_sinew_block_request", run_block),
        ("registry::sinew_cx::cx_late_tags_mapped", run_late_tags),
    ];
    for &(id, run) in specs {
        entries.push(Entry {
            id,
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &["GATE-GAUNT-01", "GATE-SINEW-08"],
            controls: &[],
            milestone: Milestone::M1,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    }
    TierTable::new(Tier::G0Laws, &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

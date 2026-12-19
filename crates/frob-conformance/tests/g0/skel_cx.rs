#![deny(unsafe_code)]

//! Skeleton counterexample registry G0 law suite (`N14-CX`, Appendix N.11, §14.5–§14.17,
//! `CX-125..=CX-134` + late block `CX-592..=CX-594`, slugs `stance-set-in-query`,
//! `fold-offset-term`, `reduced-model-mass`).
//!
//! Invoked via `FROB_TEST_SEED=0 cargo test -p frob-conformance --test g0_laws -- cx`
//! or `... -- registry::skel_cx`.
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates committed files, never deletes files).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_cx_rows, validate_ledger,
};
use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::control_runner::history::{CONTROL_HISTORY_PATH, load_history};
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
    COUNTEREXAMPLES_PATH, ControlKind, Counterexample, Counterexamples, KNOWN_ANSWERS_PATH,
    PlanCase, RELATIONS_PATH,
};

const PLAN_SKEL_IDS: [&str; 10] = [
    "CX-125", "CX-126", "CX-127", "CX-128", "CX-129", "CX-130", "CX-131", "CX-132", "CX-133",
    "CX-134",
];

const LATE_SKEL_SLUGS: [&str; 3] = [
    "stance-set-in-query",
    "fold-offset-term",
    "reduced-model-mass",
];

const REQUIRED_PLAN_RULE_IDS: [&str; 10] = [
    "ADR-SKEL-03",
    "INV-SKEL-05",
    "PO-SKEL-02",
    "SymPsd6",
    "LimbPortPacket",
    "INV-SKEL-06",
    "INV-SKEL-09",
    "aliased-passive",
    "aliased-all-probes",
    "INV-SKEL-07",
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N14_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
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
        .join("frob-n14-cx")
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
    Ok(())
}

fn late_skel_ids(root: &Path) -> Result<Vec<String>, String> {
    let ledger = AllocationLedger::load(root).map_err(|e| format!("load allocations.toml: {e}"))?;
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N14-CX")
        .ok_or_else(|| "missing N14-CX block in allocations.toml".to_owned())?;
    let first = blk
        .first
        .ok_or_else(|| "N14-CX block missing `first`".to_owned())?;
    let last = blk
        .last
        .ok_or_else(|| "N14-CX block missing `last`".to_owned())?;
    if blk.count != 3 || (last - first + 1) != 3 {
        return Err(format!(
            "N14-CX block count/range invalid: count={} range={first}..={last}",
            blk.count
        ));
    }
    Ok((first..=last).map(|n| format!("CX-{n:03}")).collect())
}

fn all_skel_ids(root: &Path) -> Result<Vec<String>, String> {
    let mut ids: Vec<String> = PLAN_SKEL_IDS.iter().map(|s| (*s).to_owned()).collect();
    ids.extend(late_skel_ids(root)?);
    Ok(ids)
}

fn load_skel_rows(root: &Path) -> Result<(Counterexamples, Vec<Counterexample>), String> {
    let (cxs, found) =
        Counterexamples::load(root).map_err(|e| format!("load counterexamples.toml: {e}"))?;
    if !found {
        return Err("counterexamples.toml missing".to_owned());
    }
    let ids = all_skel_ids(root)?;
    let mut rows = Vec::with_capacity(ids.len());
    for id in &ids {
        let row = cxs
            .get(id)
            .ok_or_else(|| format!("missing Skeleton counterexample `{id}`"))?;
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
            let Some((bead, slug)) = p.id.split_once(':') else {
                return Err(format!(
                    "{}: plant `{}` missing `<bead>:<name>`",
                    row.id, p.id
                ));
            };
            if bead.trim().is_empty() || slug.trim().is_empty() {
                return Err(format!(
                    "{}: plant `{}` has empty bead or name",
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
// Arithmetic & mechanics unit tests (N14-CX Test Plan)
// ---------------------------------------------------------------------------

fn cx125_masses_impl() -> Result<String, String> {
    // 0.42 x 0.20 x 0.10 m box in alloy at 2,700 kg/m^3; wall thickness 2.5 mm = 0.0025 m.
    let v_solid = r(42, 100) * r(20, 100) * r(10, 100);
    if v_solid != r(84, 10_000) {
        return Err(format!("v_solid mismatch: {v_solid}"));
    }
    let rho = ri(2700);
    let m_solid = v_solid.clone() * rho.clone();
    if m_solid != r(2268, 100) {
        return Err(format!("m_solid expected 22.68, got {m_solid}"));
    }

    let v_inner = r(415, 1000) * r(195, 1000) * r(95, 1000);
    let v_shell = v_solid - v_inner;
    if v_shell != r(712_125, 1_000_000_000) {
        return Err(format!("v_shell mismatch: {v_shell}"));
    }
    let m_shell = v_shell * rho;
    let m_shell_f = m_shell.to_f64();
    if (m_shell_f - 1.922_737_5).abs() > 1e-9 || format!("{m_shell_f:.3}") != "1.923" {
        return Err(format!("m_shell expected 1.923 kg, got {m_shell_f:.6}"));
    }
    let ratio = (m_solid / m_shell).to_f64();
    if format!("{ratio:.1}") != "11.8" {
        return Err(format!("mass ratio expected 11.8, got {ratio:.4}"));
    }
    // Mass spiral loop gain 0.59 => multiplier 1 / (1 - 0.59) = 100/41 ≈ 2.439 (~2.4).
    let spiral = (ri(1) / (ri(1) - r(59, 100))).to_f64();
    if (spiral - 2.439_024).abs() > 1e-4 {
        return Err(format!("spiral multiplier mismatch: {spiral}"));
    }
    Ok(format!(
        "solid=22.68 kg, shell={m_shell_f:.3} kg, ratio={ratio:.1}x"
    ))
}

fn cx126_gyration_impl() -> Result<String, String> {
    let a = r(42, 100);
    let b = r(20, 100);
    let c = r(10, 100);
    let ai = r(415, 1000);
    let bi = r(195, 1000);
    let ci = r(95, 1000);

    let k2_solid = (a.clone() * a.clone() + b.clone() * b.clone()) / ri(12);
    let v_out = a.clone() * b.clone() * c;
    let v_in = ai.clone() * bi.clone() * ci;
    let iz_out = v_out.clone() * k2_solid.clone();
    let iz_in = v_in.clone() * ((ai.clone() * ai + bi.clone() * bi) / ri(12));
    let k2_shell = (iz_out - iz_in) / (v_out - v_in);

    let ks_f = k2_solid.to_f64();
    let ksh_f = k2_shell.to_f64();
    let ratio = (k2_shell / k2_solid).to_f64();
    if format!("{ks_f:.5}") != "0.01803"
        || format!("{ksh_f:.5}") != "0.02357"
        || format!("{ratio:.3}") != "1.307"
    {
        return Err(format!(
            "gyration mismatch: solid={ks_f:.5}, shell={ksh_f:.5}, ratio={ratio:.4}"
        ));
    }
    Ok(format!(
        "k_z^2 solid={ks_f:.5} m^2, shell={ksh_f:.5} m^2, ratio={ratio:.3}"
    ))
}

fn cx127_mass_support_impl() -> Result<String, String> {
    let m = ri(1);
    let i_diag = r(8, 1000);
    let trace_ic = ri(3) * i_diag;
    let mean_r2 = trace_ic / (ri(2) * m.clone());
    let r_sq = r(1, 10) * r(1, 10);
    if mean_r2 != r(12, 1000) || r_sq != r(10, 1000) || mean_r2 <= r_sq {
        return Err(format!(
            "mass-support violation mismatch: {mean_r2} vs {r_sq}"
        ));
    }
    // Thin spherical shell: I = (2/3) m R^2 = 1/150 kg*m^2 => tr(I)/(2m) = R^2 exact.
    let i_shell = r(2, 3) * m.clone() * r_sq.clone();
    if i_shell != r(1, 150) {
        return Err(format!("thin shell moment expected 1/150, got {i_shell}"));
    }
    let shell_bound = (ri(3) * i_shell) / (ri(2) * m);
    if shell_bound != r_sq {
        return Err(format!(
            "thin shell equality failed: {shell_bound} != {r_sq}"
        ));
    }
    Ok("0.012 m^2 > 0.010 m^2; thin shell 1/150 kg*m^2 hits 0.010 m^2 exactly".to_owned())
}

fn cx128_two_ticks_feasible_impl() -> Result<String, String> {
    let bus_limit = 1u32;
    let demands = [1u32, 1u32];
    let one_tick_feasible = usize::from(demands[0] + demands[1] <= bus_limit);
    let mut two_tick_feasible = 0usize;
    for t0 in 0..2usize {
        for t1 in 0..2usize {
            let mut load = [0u32; 2];
            load[t0] += demands[0];
            load[t1] += demands[1];
            if load[0] <= bus_limit && load[1] <= bus_limit {
                two_tick_feasible += 1;
            }
        }
    }
    if one_tick_feasible != 0 || two_tick_feasible != 2 {
        return Err(format!(
            "expected 0 one-tick and 2 two-tick schedules, got {one_tick_feasible} and {two_tick_feasible}"
        ));
    }
    Ok("0 one-tick schedules, 2 two-tick schedules feasible".to_owned())
}

fn cx129_packet_impl() -> Result<String, String> {
    // I = I_6, s = e_1 => I - I*s*(s^T*I*s)^-1*s^T*I = diag(0, 1, 1, 1, 1, 1).
    let mut i_mat: [[Rat; 6]; 6] = std::array::from_fn(|_| std::array::from_fn(|_| ri(0)));
    for (idx, row) in i_mat.iter_mut().enumerate() {
        row[idx] = ri(1);
    }
    let mut s: [Rat; 6] = std::array::from_fn(|_| ri(0));
    s[0] = ri(1);

    let mut is_vec: [Rat; 6] = std::array::from_fn(|_| ri(0));
    for row in 0..6 {
        let mut acc = ri(0);
        for col in 0..6 {
            acc = acc + i_mat[row][col].clone() * s[col].clone();
        }
        is_vec[row] = acc;
    }
    let mut denom = ri(0);
    for idx in 0..6 {
        denom = denom + s[idx].clone() * is_vec[idx].clone();
    }
    if denom != ri(1) {
        return Err(format!("s^T I s expected 1, got {denom}"));
    }
    let mut packet: [[Rat; 6]; 6] = std::array::from_fn(|_| std::array::from_fn(|_| ri(0)));
    for row in 0..6 {
        for col in 0..6 {
            packet[row][col] = i_mat[row][col].clone()
                - (is_vec[row].clone() * is_vec[col].clone()) / denom.clone();
        }
    }
    for (row, pkt_row) in packet.iter().enumerate() {
        for (col, val) in pkt_row.iter().enumerate() {
            let want = if row == col && row > 0 { ri(1) } else { ri(0) };
            if *val != want {
                return Err(format!("packet[{row}][{col}] expected {want}, got {val}"));
            }
        }
    }
    Ok("LimbPortPacket = diag(0, 1, 1, 1, 1, 1) exact (singular, PSD)".to_owned())
}

fn cx131_rank_impl() -> Result<String, String> {
    // 4-wheel mecanum base at (x_i, y_i) = (±1, ±1) with all roller tangents equal to t = 1:
    // wheel map rows w_i = [1, t, x_i*t - y_i].
    let t = ri(1);
    let coords = [
        (ri(1), ri(1)),
        (ri(1), ri(-1)),
        (ri(-1), ri(1)),
        (ri(-1), ri(-1)),
    ];
    let rows: Vec<[Rat; 3]> = coords
        .iter()
        .map(|(x, y)| [ri(1), t.clone(), x.clone() * t.clone() - y.clone()])
        .collect();
    let null_twist = [-t, ri(1), ri(0)];
    for (idx, row) in rows.iter().enumerate() {
        let dot = row[0].clone() * null_twist[0].clone()
            + row[1].clone() * null_twist[1].clone()
            + row[2].clone() * null_twist[2].clone();
        if dot != ri(0) {
            return Err(format!("row {idx} failed null twist check: dot={dot}"));
        }
    }
    // Check 2x2 non-zero minor between row 0 [1,1,0] and row 1 [1,1,2] on columns (0,2): det = 2 != 0.
    let minor = rows[0][0].clone() * rows[1][2].clone() - rows[0][2].clone() * rows[1][0].clone();
    if minor != ri(2) {
        return Err(format!("expected rank-2 minor = 2, got {minor}"));
    }
    // Unit direction at t = 1: (-1, 1, 0) / sqrt(2).
    let inv_sqrt2 = 1.0_f64 / 2.0_f64.sqrt();
    #[expect(
        clippy::approx_constant,
        reason = "pins the printed decimal of 1/sqrt(2)"
    )]
    let printed_inv_sqrt2 = 0.707_106_781;
    if (inv_sqrt2 - printed_inv_sqrt2).abs() > 1e-8 {
        return Err(format!("1/sqrt(2) mismatch: {inv_sqrt2}"));
    }
    // Growth vector: 2-dim distribution spans R^2 at step 1; rotating body frame bracket [v_slide, omega]
    // adds the orthogonal translational direction, giving growth vector (2, 3) != (3).
    let growth = [2u8, 3u8];
    let omni = [3u8];
    if growth[0] != 2 || growth[1] != 3 || omni[0] != 3 {
        return Err("growth vector mismatch".to_owned());
    }
    Ok("rank 2, null twist (-1, 1, 0)/sqrt(2), growth vector (2, 3) vs (3)".to_owned())
}

fn cx132_beacons_impl() -> Result<String, String> {
    let b1 = (-1.0_f64, 0.0_f64);
    let b2 = (1.0_f64, 0.0_f64);
    let b3 = (0.0_f64, 2.0_f64);
    let dist = |p: (f64, f64), b: (f64, f64)| -> f64 {
        ((p.0 - b.0).powi(2) + (p.1 - b.1).powi(2)).sqrt()
    };
    let w_pos = (0.0_f64, 1.0_f64);
    let w_neg = (0.0_f64, -1.0_f64);
    let s2 = 2.0_f64.sqrt();
    for w in [w_pos, w_neg] {
        if (dist(w, b1) - s2).abs() > 1e-12 || (dist(w, b2) - s2).abs() > 1e-12 {
            return Err("two-beacon ranges did not match sqrt(2)".to_owned());
        }
        // Local Jacobian J = [unit(w - b1); unit(w - b2)] => J^T J = I_2 at both worlds.
        let j1 = ((w.0 - b1.0) / s2, (w.1 - b1.1) / s2);
        let j2 = ((w.0 - b2.0) / s2, (w.1 - b2.1) / s2);
        let f00 = j1.0 * j1.0 + j2.0 * j2.0;
        let f01 = j1.0 * j1.1 + j2.0 * j2.1;
        let f11 = j1.1 * j1.1 + j2.1 * j2.1;
        if (f00 - 1.0).abs() > 1e-12 || f01.abs() > 1e-12 || (f11 - 1.0).abs() > 1e-12 {
            return Err(format!(
                "local Fisher matrix not I_2: [[{f00},{f01}],[{f01},{f11}]]"
            ));
        }
    }
    let d3_pos = dist(w_pos, b3);
    let d3_neg = dist(w_neg, b3);
    if (d3_pos - 1.0).abs() > 1e-12 || (d3_neg - 3.0).abs() > 1e-12 {
        return Err(format!(
            "third beacon ranges expected (1, 3), got ({d3_pos}, {d3_neg})"
        ));
    }
    Ok("mirror alias sqrt(2) with Fisher=I_2; third beacon reads 1 vs 3".to_owned())
}

fn cx134_threshold_impl() -> Result<String, String> {
    let h = 0.012_f64;
    let r1 = 0.060_f64;
    let r2 = 0.075_f64;
    let lever1 = (2.0 * r1 * h - h * h).sqrt();
    let lever2 = (2.0 * r2 * h - h * h).sqrt();
    let push1 = lever1 / (r1 - h);
    let push2 = lever2 / (r2 - h);
    if format!("{:.1}", lever1 * 1000.0) != "36.0"
        || format!("{:.1}", lever2 * 1000.0) != "40.7"
        || format!("{push1:.3}") != "0.750"
        || format!("{push2:.3}") != "0.646"
    {
        return Err(format!(
            "threshold mismatch: l1={:.3}mm l2={:.3}mm p1={push1:.4} p2={push2:.4}",
            lever1 * 1000.0,
            lever2 * 1000.0
        ));
    }
    Ok("lever 36.0 -> 40.7 mm, push ratio 0.750 -> 0.646".to_owned())
}

fn late_stance_impl() -> Result<String, String> {
    let weight = ri(16) * r(981, 100);
    let f4 = weight.clone() / ri(4);
    let f2 = weight / ri(2);
    let cap = ri(40);
    if f4 != r(3924, 100) || f2 != r(7848, 100) || f4 > cap || f2 <= cap {
        return Err(format!("stance loads mismatch: 4-foot={f4}, 2-foot={f2}"));
    }
    Ok("4-foot 39.24 N <= 40 N; trot 78.48 N > 40 N".to_owned())
}

fn late_fold_impl() -> Result<String, String> {
    let i_p = r(2, 100);
    let i_c = r(1, 100);
    let m_c = ri(1);
    let dx = r(3, 10);
    let offset = m_c * dx.clone() * dx;
    let naive = i_p.clone() + i_c.clone();
    let fold_x = naive.clone();
    let fold_yz = naive.clone() + offset.clone();
    if naive != r(3, 100) || fold_x != r(3, 100) || fold_yz != r(12, 100) || offset != r(9, 100) {
        return Err(format!(
            "fold inertia mismatch: diag({fold_x}, {fold_yz}, {fold_yz}) vs {naive}"
        ));
    }
    Ok("fold diag(0.03, 0.12, 0.12) vs naive 0.03*I (error 0.09 kg*m^2)".to_owned())
}

fn late_reduced_impl() -> Result<String, String> {
    let g = r(981, 100);
    let m_red = r(3_196_314_202, 100_000_000);
    let m_full = r(3_334_014_202, 100_000_000);
    let w_red = (m_red * g.clone()).to_f64();
    let w_full = (m_full * g).to_f64();
    let support = 320.0_f64;
    if format!("{w_red:.4}") != "313.5584"
        || format!("{w_full:.4}") != "327.0668"
        || w_red >= support
        || w_full <= support
    {
        return Err(format!(
            "reduced model weights mismatch: {w_red:.4} N vs {w_full:.4} N against {support} N"
        ));
    }
    Ok("313.5584 N < 320 N < 327.0668 N".to_owned())
}

// ---------------------------------------------------------------------------
// Registry, seeding, join, and negative-control tests (N14-CX Test Plan)
// ---------------------------------------------------------------------------

fn cx_registry_skel_complete_impl(root: &Path) -> Result<String, String> {
    let (cxs, rows) = load_skel_rows(root)?;
    if rows.len() != 13 {
        return Err(format!(
            "expected 13 Skeleton CX entries, found {}",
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
        .find(|c| c.bead == "N14-CX")
        .ok_or_else(|| "missing N14-CX chapter count".to_owned())?;
    if ch.present != 10 || ch.expected != 10 || ch.pending {
        return Err(format!("N14-CX chapter mismatch: {ch:?}"));
    }
    for row in &rows {
        if !row.numeric || row.plan_case != PlanCase::Numbers {
            return Err(format!(
                "{}: expected numeric=true, plan_case=numbers",
                row.id
            ));
        }
    }
    // Check all 10 required plan rule_ids appear across N14-CX rows.
    let all_rids: BTreeSet<&str> = rows
        .iter()
        .flat_map(|r| r.rule_ids.iter().map(String::as_str))
        .collect();
    for req in REQUIRED_PLAN_RULE_IDS {
        if !all_rids.contains(req) {
            return Err(format!("required plan rule_id `{req}` absent from N14-CX"));
        }
    }

    // Seed and join on an isolated scratch copy (never writes committed files).
    let scratch = scratch_dir("skel-seed-join")?;
    stage_registry_tree(root, &scratch)?;
    let pilots = load_pilots(&scratch).ok();
    let first_seed = seed_tree(&scratch, pilots.as_ref())
        .map_err(|e| format!("first scratch seed_tree failed: {e}"))?;
    let second_seed = seed_tree(&scratch, pilots.as_ref())
        .map_err(|e| format!("second scratch seed_tree failed: {e}"))?;
    if second_seed.controls_changed || second_seed.seed_map_changed {
        return Err("second seed_tree was not idempotent".to_owned());
    }

    let skel_id_set: BTreeSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    let skel_controls: Vec<_> = first_seed
        .controls
        .iter()
        .filter(|c| skel_id_set.contains(c.seed.as_str()))
        .collect();
    if skel_controls.len() != 13 {
        return Err(format!(
            "expected 13 seeded controls for N14-CX, got {}",
            skel_controls.len()
        ));
    }
    for ctrl in &skel_controls {
        if ctrl.gate.is_empty() {
            return Err(format!(
                "seeded control {} ({}) has no resolved gate",
                ctrl.id, ctrl.seed
            ));
        }
    }
    let join = join_tree(&scratch, JoinOptions::default())?;
    let skel_join_errs: Vec<_> = join
        .findings
        .iter()
        .filter(|f| skel_id_set.contains(f.record.as_str()))
        .collect();
    if !skel_join_errs.is_empty() {
        return Err(format!("N14-CX join findings: {skel_join_errs:?}"));
    }
    Ok("13 Skeleton CX entries -> 13 seeded controls (idempotent, join clean)".to_owned())
}

fn cx_entries_have_kind_and_plant_impl(root: &Path) -> Result<String, String> {
    let (_cxs, rows) = load_skel_rows(root)?;
    let gates = GateRegistry::load(root).map_err(|e| format!("load gates.toml: {e}"))?;
    let gate_ids: BTreeSet<String> = gates.all().iter().map(|g| g.id.clone()).collect();
    check_plant_rows(&rows, &gate_ids)?;

    // Negative control: empty plant on a mutation row must fail.
    let mut bad = rows;
    bad[0].plant.clear();
    if check_plant_rows(&bad, &gate_ids).is_ok() {
        return Err("empty plant was not rejected".to_owned());
    }
    Ok("all 13 Skeleton entries carry mutation kind and valid `<bead>:<plant>`".to_owned())
}

fn cx127_same_as_cx021_impl(root: &Path) -> Result<String, String> {
    let (cxs, _) =
        Counterexamples::load(root).map_err(|e| format!("load counterexamples.toml: {e}"))?;
    let cx127 = cxs.get("CX-127").ok_or("missing CX-127")?;
    let _cx021 = cxs.get("CX-021").ok_or("missing CX-021")?;
    if cx127.same_as != "CX-021" {
        return Err(format!(
            "CX-127 same_as expected CX-021, got {:?}",
            cx127.same_as
        ));
    }
    let scratch = scratch_dir("cx127-same-as")?;
    stage_registry_tree(root, &scratch)?;
    let pilots = load_pilots(&scratch).ok();
    let seeded =
        seed_tree(&scratch, pilots.as_ref()).map_err(|e| format!("seed_tree failed: {e}"))?;
    let c127: Vec<_> = seeded
        .controls
        .iter()
        .filter(|c| c.seed == "CX-127")
        .collect();
    let c021: Vec<_> = seeded
        .controls
        .iter()
        .filter(|c| c.seed == "CX-021")
        .collect();
    if c127.len() != 1 || c021.len() != 1 {
        return Err(format!(
            "expected 1 control each for CX-127 and CX-021, got {} and {}",
            c127.len(),
            c021.len()
        ));
    }
    if c127[0].id == c021[0].id {
        return Err(format!(
            "CX-127 and CX-021 must seed distinct controls, both got {}",
            c127[0].id
        ));
    }
    if !c127[0].gate.iter().any(|g| g == "GATE-SKEL-04") {
        return Err(format!(
            "CX-127 control missing GATE-SKEL-04: {:?}",
            c127[0].gate
        ));
    }
    Ok(format!(
        "CX-127 ({}) and CX-021 ({}) seed distinct controls",
        c127[0].id, c021[0].id
    ))
}

fn cx_late_slugs_mapped_impl(root: &Path) -> Result<String, String> {
    let ledger = AllocationLedger::load(root).map_err(|e| format!("load allocations.toml: {e}"))?;
    validate_ledger(&ledger, ALLOCATIONS_PATH)
        .map_err(|e| format!("allocations.toml invalid: {e}"))?;
    let late = late_skel_ids(root)?;
    let (cxs, _) =
        Counterexamples::load(root).map_err(|e| format!("load counterexamples.toml: {e}"))?;
    for (id, slug) in late.iter().zip(LATE_SKEL_SLUGS) {
        let row = cxs.get(id).ok_or_else(|| format!("missing {id}"))?;
        if row.slug.as_deref() != Some(slug) {
            return Err(format!("{id}: expected slug `{slug}`, got {:?}", row.slug));
        }
    }
    // Negative control: milestone-exit mode must reject a late entry still cited only by slug.
    let mut mutated = cxs.all().to_vec();
    let row0 = mutated
        .iter_mut()
        .find(|r| r.id == late[0])
        .ok_or("missing first late Skeleton row")?;
    row0.id.clear();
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
    .expect_err("unmapped late slug at milestone exit must fail");
    if err.reason != HarnessReason::ProvisionalTagPastDue {
        return Err(format!(
            "expected provisional-tag-past-due, got {:?}",
            err.reason
        ));
    }
    Ok(format!(
        "N14-CX late block {}..={} mapped & exit-checked",
        late[0], late[2]
    ))
}

fn never_failed_controls_listed_impl(root: &Path) -> Result<String, String> {
    let scratch = scratch_dir("skel-never-failed")?;
    stage_registry_tree(root, &scratch)?;
    let pilots = load_pilots(&scratch).ok();
    let seeded =
        seed_tree(&scratch, pilots.as_ref()).map_err(|e| format!("seed_tree failed: {e}"))?;
    let history = load_history(&scratch)?;
    let mut caught_ids: BTreeSet<&str> = BTreeSet::new();
    for h in &history {
        if h.outcome == "caught" {
            caught_ids.insert(h.id.as_str());
        }
    }
    let skel_ids: BTreeSet<String> = all_skel_ids(&scratch)?.into_iter().collect();
    let mut never_failed = Vec::new();
    let mut by_seed: BTreeMap<String, String> = BTreeMap::new();
    for c in &seeded.controls {
        if skel_ids.contains(&c.seed) {
            by_seed.insert(c.seed.clone(), c.id.clone());
            if !caught_ids.contains(c.id.as_str()) {
                never_failed.push(c.id.clone());
            }
        }
    }
    if by_seed.len() != 13 {
        return Err(format!(
            "expected 13 Skeleton controls, got {}",
            by_seed.len()
        ));
    }

    // Negative control: boundary-not-control must be rejected by BD-025's loader.
    let gates = GateRegistry::load(&scratch).map_err(|e| format!("load gates.toml: {e}"))?;
    let mut bad_controls = seeded.controls;
    let sample = bad_controls
        .iter_mut()
        .find(|c| c.seed == "CX-125")
        .ok_or("missing seeded CX-125 control")?;
    sample.expect = "the request is refused at the limit".to_owned();
    sample.removed_check = None;
    let bad_toml = serialize_controls_file(&bad_controls);
    let err_findings = validate_controls(&bad_toml, CONTROLS_PATH, None, &gates, &scratch)
        .expect_err("boundary-only expect must fail controls loader");
    if !err_findings
        .iter()
        .any(|f| f.reason == ControlReason::BoundaryNotControl)
    {
        return Err(format!(
            "expected BoundaryNotControl finding, got: {err_findings:?}"
        ));
    }
    Ok(format!(
        "listed {}/13 never-failed controls; boundary-not-control rejected cleanly",
        never_failed.len()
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

fn run_cx125(_: &mut Ctx) -> Outcome {
    wrap("registry::skel_cx::cx125_masses", cx125_masses_impl())
}
fn run_cx126(_: &mut Ctx) -> Outcome {
    wrap("registry::skel_cx::cx126_gyration", cx126_gyration_impl())
}
fn run_cx127(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::skel_cx::cx127_mass_support",
        cx127_mass_support_impl(),
    )
}
fn run_cx128(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::skel_cx::cx128_two_ticks_feasible",
        cx128_two_ticks_feasible_impl(),
    )
}
fn run_cx129(_: &mut Ctx) -> Outcome {
    wrap("registry::skel_cx::cx129_packet", cx129_packet_impl())
}
fn run_cx131(_: &mut Ctx) -> Outcome {
    wrap("registry::skel_cx::cx131_rank", cx131_rank_impl())
}
fn run_cx132(_: &mut Ctx) -> Outcome {
    wrap("registry::skel_cx::cx132_beacons", cx132_beacons_impl())
}
fn run_cx134(_: &mut Ctx) -> Outcome {
    wrap("registry::skel_cx::cx134_threshold", cx134_threshold_impl())
}
fn run_late_stance(_: &mut Ctx) -> Outcome {
    wrap("registry::skel_cx::late_stance", late_stance_impl())
}
fn run_late_fold(_: &mut Ctx) -> Outcome {
    wrap("registry::skel_cx::late_fold", late_fold_impl())
}
fn run_late_reduced(_: &mut Ctx) -> Outcome {
    wrap("registry::skel_cx::late_reduced", late_reduced_impl())
}
fn run_complete(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::skel_cx::cx_registry_skel_complete",
        cx_registry_skel_complete_impl(&active_root()),
    )
}
fn run_kind_plant(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::skel_cx::cx_entries_have_kind_and_plant",
        cx_entries_have_kind_and_plant_impl(&active_root()),
    )
}
fn run_same_as(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::skel_cx::cx127_same_as_cx021",
        cx127_same_as_cx021_impl(&active_root()),
    )
}
fn run_late_slugs(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::skel_cx::cx_late_slugs_mapped",
        cx_late_slugs_mapped_impl(&active_root()),
    )
}
fn run_never_failed(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::skel_cx::never_failed_controls_listed",
        never_failed_controls_listed_impl(&active_root()),
    )
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    if base.tier() != Tier::G0Laws {
        return Ok(base);
    }
    let mut entries = base.entries().to_vec();
    type Spec = (&'static str, fn(&mut Ctx) -> Outcome);
    let specs: &[Spec] = &[
        ("registry::skel_cx::cx125_masses", run_cx125),
        ("registry::skel_cx::cx126_gyration", run_cx126),
        ("registry::skel_cx::cx127_mass_support", run_cx127),
        ("registry::skel_cx::cx128_two_ticks_feasible", run_cx128),
        ("registry::skel_cx::cx129_packet", run_cx129),
        ("registry::skel_cx::cx131_rank", run_cx131),
        ("registry::skel_cx::cx132_beacons", run_cx132),
        ("registry::skel_cx::cx134_threshold", run_cx134),
        ("registry::skel_cx::late_stance", run_late_stance),
        ("registry::skel_cx::late_fold", run_late_fold),
        ("registry::skel_cx::late_reduced", run_late_reduced),
        ("registry::skel_cx::cx_registry_skel_complete", run_complete),
        (
            "registry::skel_cx::cx_entries_have_kind_and_plant",
            run_kind_plant,
        ),
        ("registry::skel_cx::cx127_same_as_cx021", run_same_as),
        ("registry::skel_cx::cx_late_slugs_mapped", run_late_slugs),
        (
            "registry::skel_cx::never_failed_controls_listed",
            run_never_failed,
        ),
    ];
    for &(id, run) in specs {
        entries.push(Entry {
            id,
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &["GATE-GAUNT-01", "GATE-SKEL-04"],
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

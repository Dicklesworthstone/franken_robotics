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
    validate_provisional_tags,
};
use frob_conformance::compendium::{
    d1,
    d5::MatQ,
    d6,
    rat::{Rat, mat3_eye, mat3_scale, r, ri, vec3_zero},
};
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
    // Seeding validates the pilot register, which refuses a result whose committed receipt or
    // protocol is absent (`pilot-receipt-uncommitted`), so the scratch tree carries both.
    for dir_rel in ["docs/pilots", "receipts/pilots"] {
        let from = src.join(dir_rel);
        if !from.is_dir() {
            continue;
        }
        let to = dst.join(dir_rel);
        fs::create_dir_all(&to).map_err(|e| format!("mkdir `{}`: {e}", to.display()))?;
        for entry in fs::read_dir(&from).map_err(|e| format!("read `{dir_rel}`: {e}"))? {
            let path = entry.map_err(|e| format!("read `{dir_rel}`: {e}"))?.path();
            if let Some(name) = path.file_name().filter(|_| path.is_file()) {
                fs::copy(&path, to.join(name))
                    .map_err(|e| format!("copy `{}`: {e}", path.display()))?;
            }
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

/// Every gate a plant may name: the ordinary rows `all()` lists and the kill rows, which are
/// control targets too (`GateRegistry::is_control_target`).
fn control_target_ids(gates: &GateRegistry) -> BTreeSet<String> {
    gates
        .all()
        .iter()
        .map(|g| g.id.clone())
        .chain(gates.kill_gate_ids().map(str::to_owned))
        .collect()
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
    let dimensions = [r(42, 100), r(20, 100), r(10, 100)];
    let [x, y, z] = &dimensions;
    let shell = d1::box_shell_pseudo_inertia(x, y, z, &r(1, 400), &ri(2700));
    if shell[3][3] != m_shell || !d1::pseudo_inertia_is_consistent(&shell) {
        return Err(format!("inconsistent shell pseudo-inertia {shell:?}"));
    }
    let ratio = (&m_solid / &m_shell).to_f64();
    if format!("{ratio:.1}") != "11.8" {
        return Err(format!("mass ratio expected 11.8, got {ratio:.4}"));
    }
    // Mass spiral loop gain 0.59 => multiplier 1 / (1 - 0.59) = 100/41 ≈ 2.439 (~2.4).
    let spiral = (ri(1) / (ri(1) - r(59, 100))).to_f64();
    if (spiral - 2.439_024).abs() > 1e-4 {
        return Err(format!("spiral multiplier mismatch: {spiral}"));
    }
    // The published factor rounds to 2.4. Propagate the actual structural
    // error through the unrounded gain of the 30 cm GB-03 design.
    let excess = m_solid - m_shell;
    let total = &excess / &(ri(1) - r(2943, 5000));
    if format!("{:.1}", excess.to_f64()) != "20.8" || format!("{:.0}", total.to_f64()) != "50" {
        return Err(format!("structural error {excess} amplified to {total} kg"));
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

    let shell = d1::box_shell_pseudo_inertia(&a, &b, &r(1, 10), &r(1, 400), &ri(2700));
    let shell_zz = &shell[0][0] + &shell[1][1];
    let matched_solid = &shell[3][3] * &k2_solid;
    if &shell_zz / &shell[3][3] != k2_shell || matched_solid >= shell_zz {
        return Err("matching shell mass must still underestimate the yaw inertia".to_owned());
    }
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
    let center = vec3_zero();
    let inertia = mat3_scale(&i_diag, &mat3_eye());
    let pseudo = d1::pseudo_inertia_from_rotational(&m, &center, &inertia);
    if !d1::pseudo_inertia_is_consistent(&pseudo)
        || d1::mass_support_holds(&center, &center, &m, &inertia, &r(1, 10))
    {
        return Err("positive pseudo-inertia must still fail the ball support bound".to_owned());
    }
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
    let wall = mat3_scale(&i_shell, &mat3_eye());
    let offset = [r(1, 1000), ri(0), ri(0)];
    if !d1::mass_support_holds(&center, &center, &m, &wall, &r(1, 10))
        || d1::mass_support_holds(&offset, &center, &m, &wall, &r(1, 10))
    {
        return Err("1 mm centre shift must break exact shell equality".to_owned());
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
    let projected = MatQ::from_rows(packet.map(Vec::from).into());
    if projected.inv().is_some() || projected.nullspace_basis() != [s.to_vec()] {
        return Err("the eliminated joint must span the packet kernel".to_owned());
    }
    Ok("LimbPortPacket = diag(0, 1, 1, 1, 1, 1) exact (singular, PSD)".to_owned())
}

fn cx130_leaf_reuse_impl() -> Result<String, String> {
    use frob_core::{
        id::hash_blob,
        proof::{CellRef, ProofRef},
    };
    use frob_mission::revalidate::{
        Amendment, FieldRef, Provenance, RevalidationIndex, RevalidationScope,
    };

    let inputs = ["fl", "fr", "rl", "rr", "bus", "sink"].map(|name| FieldRef::new(name).unwrap());
    let before: BTreeMap<_, _> = inputs.iter().cloned().map(|field| (field, false)).collect();
    let source = hash_blob(&[0; 6]);
    let globals = [
        "stability",
        "controller",
        "rollout",
        "verdict",
        "certificate",
    ];
    let mut obligations = BTreeMap::new();
    for (i, name) in ["fl", "fr", "rl", "rr"].into_iter().enumerate() {
        obligations.insert(
            ProofRef::new(name).unwrap(),
            (
                CellRef::new(name).unwrap(),
                Provenance::product([inputs[i].clone()]),
            ),
        );
    }
    for name in globals {
        obligations.insert(
            ProofRef::new(name).unwrap(),
            (
                CellRef::new(name).unwrap(),
                Provenance::product(inputs.iter().cloned()),
            ),
        );
    }
    let index = RevalidationIndex::new(source, obligations);
    for i in [0, 4, 5] {
        let mut after = before.clone();
        after.insert(inputs[i].clone(), true);
        let mut changed = [0; 6];
        changed[i] = 1;
        let edit = Amendment::between(source, hash_blob(&changed), &before, &after);
        let mask = index
            .revalidate(&edit, RevalidationScope::TouchedObligationsOnly)
            .map_err(|e| format!("edit {i}: {e:?}"))?;
        let mut expected: BTreeSet<_> = globals.map(|name| CellRef::new(name).unwrap()).into();
        if i == 0 {
            expected.insert(CellRef::new("fl").unwrap());
        }
        if !mask.verifies(&index, &edit)
            || mask.invalidated != expected
            || mask.inherited.len() + expected.len() != 9
        {
            return Err(format!(
                "edit {i}: invalidated {:?}, expected {expected:?}",
                mask.invalidated
            ));
        }
    }
    Ok(
        "leaf preserves three siblings, bus and sink invalidate all five global products"
            .to_owned(),
    )
}

// Wheel centres in metres, FL, FR, RL, RR (N14b-11). The common wheel
// radius scales all rows equally and drops out of the rank calculation.
fn wheel_map(tangents: [Rat; 4]) -> MatQ {
    let corners = [(1, 1), (1, -1), (-1, 1), (-1, -1)];
    MatQ::from_rows(
        corners
            .into_iter()
            .zip(tangents)
            .map(|((x, y), t)| {
                let yaw = &r(x, 4) * &t - r(y, 5);
                vec![ri(1), t, yaw]
            })
            .collect(),
    )
}

// Minimum-norm commanded twists span the row space. In se(2), a
// two-plane either closes under the bracket or gains the third axis at
// depth two. A line cannot grow. Embed (vx, vy, wz) in the angular-first
// convention used by the same D.1 bracket as the spatial laws.
fn planar_growth(map: &MatQ) -> Vec<usize> {
    let (basis, pivots) = map.rref();
    let rank = pivots.len();
    let mut flag = vec![rank];
    if rank == 2 {
        let twist = |row: &[Rat]| {
            d1::Twist::new(
                [ri(0), ri(0), row[2].clone()],
                [row[0].clone(), row[1].clone(), ri(0)],
            )
        };
        let commutator = d1::bracket(&twist(&basis.data[0]), &twist(&basis.data[1]));
        let mut extended = map.data.clone();
        let [vx, vy, _] = commutator.v;
        let [_, _, wz] = commutator.omega;
        extended.push(vec![vx, vy, wz]);
        let next = MatQ::from_rows(extended).rank();
        if next > rank {
            flag.push(next);
        }
    }
    flag
}

fn cx131_rank_impl() -> Result<String, String> {
    let parallel = wheel_map([1, 1, 1, 1].map(ri));
    let null = parallel.nullspace_basis();
    if null != [vec![ri(-1), ri(1), ri(0)]]
        || parallel.mul_vec(&null[0]).iter().any(|v| !v.is_zero())
        || null[0].iter().map(|x| x * x).fold(ri(0), |sum, x| sum + x) != ri(2)
    {
        return Err(format!(
            "missing unit twist must be (-1,1,0)/sqrt(2), got {null:?}"
        ));
    }
    let growth = planar_growth(&parallel);
    for t in [ri(0), ri(-1), r(4, 5), r(-7, 3)] {
        let map = wheel_map(std::array::from_fn(|_| t.clone()));
        let missing = [-&t, ri(1), ri(0)];
        if planar_growth(&map) != [2, 3] || map.mul_vec(&missing).iter().any(|v| !v.is_zero()) {
            return Err(format!("common tangent {t}: wrong null twist or growth"));
        }
    }
    // Roller repair t_i = -sign(x_i y_i) restores lateral motion without a bracket.
    let repaired = wheel_map([-1, 1, 1, -1].map(ri));
    let omni = planar_growth(&repaired);
    if growth != [2, 3] || omni != [3] || !repaired.nullspace_basis().is_empty() {
        return Err(format!("parallel growth {growth:?}, repaired {omni:?}"));
    }
    // Reaching dimension three eventually would wrongly admit the parallel
    // layout as omnidirectional. Also catch an unconditional rank-2 -> 3 step.
    let translations = MatQ::from_ints(&[&[1, 0, 0], &[0, 1, 0]]);
    if planar_growth(&translations) != [2] {
        return Err("commuting pure translations gained a spurious yaw axis".to_owned());
    }
    let perturbed = wheel_map([ri(1), ri(1), ri(1), ri(1) + r(1, 1_000_000_000)]);
    if planar_growth(&perturbed) != [3] {
        return Err("an unequal roller tangent was rounded to parallel".to_owned());
    }
    Ok(format!(
        "parallel={growth:?}, null=(-1,1,0)/sqrt(2), repaired={omni:?}"
    ))
}

fn cx132_beacons_impl() -> Result<String, String> {
    let anchors = [(&ri(-1), &ri(0)), (&ri(1), &ri(0))];
    for y in [ri(1), ri(-1)] {
        let point = (&ri(0), &y);
        let gram = d6::range_observability_gramian_2d(point, &anchors);
        if gram != Some([[ri(1), ri(0)], [ri(0), ri(1)]])
            || !anchors
                .iter()
                .all(|&b| d6::range_squared_2d(point, b) == ri(2))
            || d6::range_squared_2d(point, (&ri(0), &ri(2))) != (ri(2) - y).powu(2)
        {
            return Err("exact local information or global range alias mismatch".to_owned());
        }
    }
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

fn cx133_lidar_impl() -> Result<String, String> {
    use frob_algebra::group::{
        context::Breaker,
        quad::{Cohort, observations},
    };
    // Test the actual observation action on the calibrated planar quad.
    // The symmetric control changes only the range sensor installation.
    let symmetric = observations(Cohort::Symmetric).map_err(|e| format!("{e:?}"))?;
    let front = observations(Cohort::FrontLidar).map_err(|e| format!("{e:?}"))?;
    let declared = symmetric.elements().elements();
    let observed = front.elements().elements();
    if symmetric.mechanical() != front.mechanical()
        || declared != [0, 1, 2, 3]
        || observed != [0, 1]
    {
        return Err(format!(
            "expected C2xC2 restricted to C2, got {declared:?} -> {observed:?}"
        ));
    }
    for &g in declared {
        let admissible = observed.contains(&g);
        if front.channels(g).is_ok() != admissible
            || front.breaker(g) != (!admissible).then_some(Breaker::Calibration)
        {
            return Err(format!(
                "forward lidar action {g} disagrees with the stabilizer"
            ));
        }
    }
    Ok(format!(
        "front lidar reduces the observation action {declared:?} -> {observed:?}"
    ))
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
    let body = |mass: &Rat, moment: &Rat| {
        let p = d1::pseudo_inertia_from_rotational(
            mass,
            &vec3_zero(),
            &mat3_scale(moment, &mat3_eye()),
        );
        MatQ::from_rows(p.map(Vec::from).into())
    };
    let mut pose = MatQ::eye(4);
    pose.data[0][3] = dx.clone();
    let child = body(&m_c, &i_c);
    let merged = body(&ri(2), &i_p).add(&pose.mul(&child).mul(&pose.transpose()));
    let sigma = std::array::from_fn(|i| std::array::from_fn(|j| merged.data[i][j].clone()));
    let inertia = d1::rotational_inertia_from_sigma(&sigma);
    let offset = m_c * dx.clone() * dx;
    let naive = i_p.clone() + i_c.clone();
    let fold_x = naive.clone();
    let fold_yz = naive.clone() + offset.clone();
    if naive != r(3, 100) || fold_x != r(3, 100) || fold_yz != r(12, 100) || offset != r(9, 100) {
        return Err(format!(
            "fold inertia mismatch: diag({fold_x}, {fold_yz}, {fold_yz}) vs {naive}"
        ));
    }
    let expected =
        frob_conformance::compendium::rat::mat3_diag(&[fold_x, fold_yz.clone(), fold_yz]);
    if merged.data[3][3] != ri(3) || merged.data[0][3] != r(3, 10) || inertia != expected {
        return Err(format!(
            "welded body lost mass, first moment or parallel-axis shift: {merged:?}"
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
    // Exercise selection on the same table as the binary, without running
    // any selected entry recursively. An exact leaf must stay a single test.
    use frob_conformance::tiers::{RunOptions, select_entries};
    let table = crate::g0_table().map_err(|e| e.to_string())?;
    let select = |filter: &str| {
        let mut opts = RunOptions::for_scratch(root.into(), root.join("receipts"));
        opts.filter = Some(filter.to_owned());
        select_entries(&table, &opts)
            .map(|s| s.entries.into_iter().map(|e| e.id).collect::<BTreeSet<_>>())
            .map_err(|e| e.to_string())
    };
    let chapter = select("registry::skel_cx")?;
    let leaf = "registry::skel_cx::cx131_rank";
    if chapter.len() != 18
        || !chapter
            .iter()
            .all(|id| id.starts_with("registry::skel_cx::"))
        || !chapter.is_subset(&select("cx")?)
        || select(leaf)? != BTreeSet::from([leaf])
        || select("registry::skel_missing_cx").is_ok()
    {
        return Err(format!(
            "incorrect G0 Skeleton chapter selection: {chapter:?}"
        ));
    }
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
    let gate_ids = control_target_ids(&gates);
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
    // Negative control A: clearing an id inside the filled N14-CX block leaves a hole.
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
    match validate_cx_rows(
        &ledger,
        &mutated,
        COUNTEREXAMPLES_PATH,
        true,
        Some(&pending),
    ) {
        Ok(()) => return Err("clearing id in filled N14-CX block must fail".to_owned()),
        Err(err) if err.reason == HarnessReason::MissingNumber => {}
        Err(err) => {
            return Err(format!("expected MissingNumber, got {:?}", err.reason));
        }
    }

    // Negative control B: a late entry still cited by its slug at milestone exit is past due.
    let tmp = scratch_dir("skel-late-tag-past-due")?;
    stage_registry_tree(root, &tmp)?;
    let cx_path = tmp.join(COUNTEREXAMPLES_PATH);
    let raw = fs::read_to_string(&cx_path).map_err(|e| format!("read scratch cx: {e}"))?;
    let needle = format!("id = \"{}\"", late[0]);
    let planted = raw.replacen(&needle, &format!("id = \"{}\"", LATE_SKEL_SLUGS[0]), 1);
    if planted == raw {
        return Err(format!("failed planting provisional tag for {}", late[0]));
    }
    fs::write(&cx_path, planted).map_err(|e| format!("write planted cx: {e}"))?;
    let scratch_ledger =
        AllocationLedger::load(&tmp).map_err(|e| format!("load scratch allocations: {e}"))?;
    match validate_provisional_tags(&tmp, &scratch_ledger, "M1", &[]) {
        Ok(()) => return Err("unmapped provisional tag at M1 was not refused".to_owned()),
        Err(violations)
            if violations.iter().any(|v| {
                v.reason == HarnessReason::ProvisionalTagPastDue && v.tag == LATE_SKEL_SLUGS[0]
            }) => {}
        Err(violations) => {
            return Err(format!(
                "expected provisional-tag-past-due for {}, got {violations:?}",
                LATE_SKEL_SLUGS[0]
            ));
        }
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
fn run_cx130(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::skel_cx::cx130_leaf_reuse",
        cx130_leaf_reuse_impl(),
    )
}
fn run_cx131(_: &mut Ctx) -> Outcome {
    wrap("registry::skel_cx::cx131_rank", cx131_rank_impl())
}
fn run_cx132(_: &mut Ctx) -> Outcome {
    wrap("registry::skel_cx::cx132_beacons", cx132_beacons_impl())
}
fn run_cx133(_: &mut Ctx) -> Outcome {
    wrap("registry::skel_cx::cx133_lidar", cx133_lidar_impl())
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
        ("registry::skel_cx::cx130_leaf_reuse", run_cx130),
        ("registry::skel_cx::cx131_rank", run_cx131),
        ("registry::skel_cx::cx132_beacons", run_cx132),
        ("registry::skel_cx::cx133_lidar", run_cx133),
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

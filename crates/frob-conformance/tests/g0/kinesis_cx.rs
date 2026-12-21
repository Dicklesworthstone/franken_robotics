#![deny(unsafe_code)]

//! Kinesis counterexample registry G0 law suite (`N16-CX`, Appendix N.13, §16.4–§16.24,
//! `CX-144..=CX-152` + late block `CX-530..=CX-544`, slugs `kin-k1..=kin-k15`).
//!
//! Invoked via `FROB_TEST_SEED=0 cargo test -p frob-conformance --test g0_laws -- registry::kinesis_cx`.
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates tracked files, never deletes files).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_cx_rows, validate_ledger,
};
use frob_conformance::compendium::rat::{r, ri};
use frob_conformance::counterexamples::{
    CxValidationOptions, serialize_counterexamples_file, validate_report as validate_cx,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::reasons::HarnessReason;
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable,
};
use frob_core::evidence::DetClass;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, Counterexample, Counterexamples, PlanCase,
};

const PLAN_KINESIS_IDS: [&str; 9] = [
    "CX-144", "CX-145", "CX-146", "CX-147", "CX-148", "CX-149", "CX-150", "CX-151", "CX-152",
];

const LATE_KINESIS_SLUGS: [&str; 15] = [
    "kin-k1", "kin-k2", "kin-k3", "kin-k4", "kin-k5", "kin-k6", "kin-k7", "kin-k8", "kin-k9",
    "kin-k10", "kin-k11", "kin-k12", "kin-k13", "kin-k14", "kin-k15",
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N16_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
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

fn scratch_dir(tag: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n16-cx")
        .join(format!("{tag}-{}-{seq}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn late_kinesis_ids(root: &Path) -> Result<Vec<String>, String> {
    let ledger = AllocationLedger::load(root).map_err(|e| format!("load allocations.toml: {e}"))?;
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N16-CX")
        .ok_or_else(|| "missing N16-CX block in allocations.toml".to_owned())?;
    let first = blk
        .first
        .ok_or_else(|| "N16-CX block missing `first`".to_owned())?;
    let last = blk
        .last
        .ok_or_else(|| "N16-CX block missing `last`".to_owned())?;
    if blk.count != 15 || (last - first + 1) != 15 {
        return Err(format!(
            "N16-CX block count/range invalid: count={} range={first}..={last}",
            blk.count
        ));
    }
    Ok((first..=last).map(|n| format!("CX-{n:03}")).collect())
}

fn all_kinesis_ids(root: &Path) -> Result<Vec<String>, String> {
    let mut ids: Vec<String> = PLAN_KINESIS_IDS.iter().map(|s| (*s).to_owned()).collect();
    ids.extend(late_kinesis_ids(root)?);
    Ok(ids)
}

fn load_kinesis_rows(root: &Path) -> Result<(Counterexamples, Vec<Counterexample>), String> {
    let (cxs, found) =
        Counterexamples::load(root).map_err(|e| format!("load counterexamples.toml: {e}"))?;
    if !found {
        return Err("counterexamples.toml missing".to_owned());
    }
    let ids = all_kinesis_ids(root)?;
    let mut rows = Vec::with_capacity(ids.len());
    for id in &ids {
        let row = cxs
            .get(id)
            .ok_or_else(|| format!("missing Kinesis counterexample `{id}`"))?;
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

fn check_linkage_rows(
    rows: &[Counterexample],
    gate_ids: &BTreeSet<String>,
    built_owners: &BTreeSet<String>,
) -> Result<(usize, usize), String> {
    let mut seen_ids = BTreeSet::new();
    let mut pending = 0usize;
    let mut built = 0usize;
    for row in rows {
        if !seen_ids.insert(row.id.as_str()) {
            return Err(format!("duplicate counterexample id `{}`", row.id));
        }
        if row.plant.is_empty() {
            return Err(format!("{}: missing plant", row.id));
        }
        for p in &row.plant {
            let Some((carrier, _name)) = p.id.split_once(':') else {
                return Err(format!(
                    "{}: plant `{}` does not name `<carrier>:<name>`",
                    row.id, p.id
                ));
            };
            if carrier.trim().is_empty() {
                return Err(format!("{}: empty carrier in plant `{}`", row.id, p.id));
            }
            for g in p.gates.iter().flatten() {
                if !gate_ids.contains(g) {
                    return Err(format!(
                        "{}: plant `{}` references unknown gate `{g}`",
                        row.id, p.id
                    ));
                }
            }
            if built_owners.contains(carrier) {
                built += 1;
            } else {
                pending += 1;
            }
        }
        for r_id in &row.rule_ids {
            if (r_id.starts_with("GATE-") || r_id.starts_with("KILL-")) && !gate_ids.contains(r_id)
            {
                return Err(format!("{}: unknown gate `{r_id}` in rule_ids", row.id));
            }
        }
    }
    Ok((built, pending))
}

fn cx_registry_rows_complete_impl(root: &Path) -> Result<String, String> {
    let (cxs, rows) = load_kinesis_rows(root)?;
    if rows.len() != 24 {
        return Err(format!("expected 24 Kinesis rows, found {}", rows.len()));
    }
    let report = validate_cx(&cxs, &CxValidationOptions::for_root(root));
    if !report.is_ok() {
        return Err(format!(
            "counterexamples.toml validation failed: {:?}",
            report.errors
        ));
    }
    let kin_ch = report
        .chapters
        .iter()
        .find(|c| c.bead == "N16-CX")
        .ok_or_else(|| "missing N16-CX chapter count".to_owned())?;
    if kin_ch.present != 9 || kin_ch.expected != 9 || kin_ch.pending {
        return Err(format!("N16-CX chapter count mismatch: {kin_ch:?}"));
    }

    // Word-only plan cases supplied by N16-CX
    for id in ["CX-149", "CX-150"] {
        let row = cxs.get(id).ok_or_else(|| format!("missing {id}"))?;
        if row.plan_case != PlanCase::Words
            || !row.numeric
            || row.case_supplied_by.trim().is_empty()
        {
            return Err(format!("{id} word-only supplier fields invalid"));
        }
    }

    // Both printed-catalogue corrections
    let cx146 = cxs.get("CX-146").ok_or("missing CX-146")?;
    if !cx146.rule.contains("-0.0") && !cx146.rule.contains("−0.0") {
        return Err("CX-146 missing canonical -0.0 padding correction".to_owned());
    }
    let cx151 = cxs.get("CX-151").ok_or("missing CX-151")?;
    if !cx151.rule.contains("90%") {
        return Err("CX-151 missing 90% coverage correction".to_owned());
    }

    Ok("24 Kinesis CX entries validated (9 numbered + 15 late, 2 corrections)".to_owned())
}

#[expect(
    clippy::eq_op,
    reason = "CX-152 pins its printed throughputs as constant arithmetic"
)]
fn cx_arithmetic_recomputed_impl(root: &Path) -> Result<String, String> {
    let (_cxs, rows) = load_kinesis_rows(root)?;
    let by_id: BTreeMap<&str, &Counterexample> = rows.iter().map(|r| (r.id.as_str(), r)).collect();

    // CX-144: 1/2 + 1/2 * 1/2 = 3/4
    if r(1, 2) + r(1, 2) * r(1, 2) != r(3, 4) {
        return Err("CX-144 rational check failed".to_owned());
    }
    // CX-145: 1 kg*m/s / 2 kg = 0.5 m/s
    if r(1, 2) != r(5, 10) {
        return Err("CX-145 rational check failed".to_owned());
    }
    // CX-146: f32 non-associativity: (1e8 + -1e8) + 1 = 1 vs 1e8 + (-1e8 + 1) = 0
    let a: f32 = 1e8_f32;
    let b: f32 = -1e8_f32;
    let c: f32 = 1.0_f32;
    if (a + b) + c != 1.0_f32 || a + (b + c) != 0.0_f32 {
        return Err("CX-146 f32 non-associativity check failed".to_owned());
    }
    // CX-147: 0.125 J vs 0.05 J
    let e_pop = r(1, 2) * r(1, 2) * r(1, 2);
    let e_comp = r(1, 2) * ri(100_000) * r(1, 1_000) * r(1, 1_000);
    if e_pop != r(1, 8) || e_comp != r(1, 20) {
        return Err("CX-147 energy comparison failed".to_owned());
    }
    // CX-148: sqrt(2)
    #[expect(
        clippy::approx_constant,
        reason = "pins CX-148's printed decimal of sqrt(2)"
    )]
    let printed_sqrt2 = 1.414_213_562;
    if (2.0_f64.sqrt() - printed_sqrt2).abs() > 1e-8 {
        return Err("CX-148 sqrt(2) check failed".to_owned());
    }
    // CX-152: 3,400 and 4,000; 576 and 1,600
    if 1_700_000_i64 * 2 / 1000 != 3400 || 2_000_000_i64 * 2 / 1000 != 4000 {
        return Err("CX-152 throughput check failed".to_owned());
    }
    if ri(16) * r(9, 100) / r(1, 400) != ri(576) || ri(16) * r(25, 100) / r(1, 400) != ri(1600) {
        return Err("CX-152 episode count check failed".to_owned());
    }
    // K2: 1 - (3/4)^32
    let p_idle = 0.75_f64.powi(32);
    if (p_idle - 1.0045e-4).abs() > 1e-6 {
        return Err(format!("K2 (3/4)^32 mismatch: {p_idle}"));
    }
    // K4: sqrt(0.02) = 0.141421 s
    let t_gap = 0.02_f64.sqrt();
    if !(0.1414..=0.1415).contains(&t_gap) {
        return Err(format!("K4 sqrt(0.02) mismatch: {t_gap}"));
    }
    // K5: p >= 0.924 at L=64, o=0.01; max 9.1 at L=10, o=0.01
    let p_min: f64 = (1.0 - 0.1 + 0.01) / (1.0 - 1.0 / 64.0);
    let max_l10: f64 = 1.0 / (0.1 + 0.01);
    if (p_min - 0.924444).abs() > 1e-4 || (max_l10 - 9.0909).abs() > 0.02 {
        return Err(format!(
            "K5 ceiling mismatch: p_min={p_min} max_l10={max_l10}"
        ));
    }
    // K6: 2.45 at N=4, 7.16 at N=8 for phi=0.1, o=0.02
    let r_n4: f64 = (0.9 + 0.1 * 16.0) / 1.02;
    let r_n8: f64 = (0.9 + 0.1 * 64.0) / 1.02;
    if (r_n4 - 2.451).abs() > 1e-3 || (r_n8 - 7.157).abs() > 1e-3 {
        return Err(format!("K6 dense ratio mismatch: n4={r_n4} n8={r_n8}"));
    }
    // K7: 4.905 N and 2.0e-4 s/kg
    let f_break = 0.5_f64 * 1.0 * 9.81;
    let reg_grad = 0.01_f64 / (1.0 + 49.05);
    if (f_break - 4.905).abs() > 1e-12 || (reg_grad - 1.998e-4).abs() > 1e-6 {
        return Err("K7 stick derivative mismatch".to_owned());
    }
    // K8: 1/4 closed and 1 open
    if r(2, 2 + 6) != r(1, 4) {
        return Err("K8 one-sided derivative mismatch".to_owned());
    }
    // K13 & K14: (1 + sqrt(3))/2 in [1.36602, 1.36603] and (5 + sqrt(57))/16 ≈ 0.784
    let rho1 = (1.0_f64 + 3.0_f64.sqrt()) / 2.0;
    let rho2 = (5.0_f64 + 57.0_f64.sqrt()) / 16.0;
    if !(1.36602..=1.36603).contains(&rho1) || !(0.7843..=0.7844).contains(&rho2) {
        return Err(format!("K13/K14 spectral radii mismatch: {rho1}, {rho2}"));
    }

    if !by_id.contains_key("CX-144") || !by_id.contains_key("CX-152") {
        return Err("missing CX-144 or CX-152".to_owned());
    }
    Ok("all 15 Kinesis arithmetic identities verified".to_owned())
}

fn cx_linkage_impl(root: &Path) -> Result<String, String> {
    let (_cxs, rows) = load_kinesis_rows(root)?;
    let gates = GateRegistry::load(root).map_err(|e| format!("load gates.toml: {e}"))?;
    let gate_ids = control_target_ids(&gates);
    let built_owners = BTreeSet::new();
    let (built, pending) = check_linkage_rows(&rows, &gate_ids, &built_owners)?;

    // Negative control: misspelled gate id must fail linkage.
    let mut bad_rows = rows;
    bad_rows[0].rule_ids.push("GATE-KIN-999".to_owned());
    if check_linkage_rows(&bad_rows, &gate_ids, &built_owners).is_ok() {
        return Err("misspelled gate GATE-KIN-999 was not caught by linkage".to_owned());
    }
    Ok(format!("linkage ok (built={built}, pending={pending})"))
}

fn cx_kinds_and_plants_impl(root: &Path) -> Result<String, String> {
    let (cxs, rows) = load_kinesis_rows(root)?;
    let late = late_kinesis_ids(root)?;
    let expected_kinds: Vec<(&str, ControlKind)> = vec![
        ("CX-144", ControlKind::Mutation),
        ("CX-145", ControlKind::Mutation),
        ("CX-146", ControlKind::Mutation),
        ("CX-147", ControlKind::Mutation),
        ("CX-148", ControlKind::Mutation),
        ("CX-149", ControlKind::PlantedInput),
        ("CX-150", ControlKind::Mutation),
        ("CX-151", ControlKind::Mutation),
        ("CX-152", ControlKind::PlantedInput),
        (late[0].as_str(), ControlKind::Mutation),
        (late[1].as_str(), ControlKind::Mutation),
        (late[2].as_str(), ControlKind::Mutation),
        (late[3].as_str(), ControlKind::Mutation),
        (late[4].as_str(), ControlKind::PlantedInput),
        (late[5].as_str(), ControlKind::PlantedInput),
        (late[6].as_str(), ControlKind::Mutation),
        (late[7].as_str(), ControlKind::Mutation),
        (late[8].as_str(), ControlKind::Mutation),
        (late[9].as_str(), ControlKind::Mutation),
        (late[10].as_str(), ControlKind::Mutation),
        (late[11].as_str(), ControlKind::PlantedInput),
        (late[12].as_str(), ControlKind::Mutation),
        (late[13].as_str(), ControlKind::PlantedInput),
        (late[14].as_str(), ControlKind::PlantedInput),
    ];
    for (id, kind) in expected_kinds {
        let row = cxs.get(id).ok_or_else(|| format!("missing {id}"))?;
        if row.control_kind != kind {
            return Err(format!(
                "{id}: expected {kind:?}, got {:?}",
                row.control_kind
            ));
        }
        if row.plant.is_empty() || !row.plant.iter().all(|p| p.id.contains(':')) {
            return Err(format!("{id}: invalid plant {:?}", row.plant));
        }
    }

    // Round-4 Note #1: CX-144 single plant carries 3 gates + feature cx-144
    let cx144 = cxs.get("CX-144").ok_or("missing CX-144")?;
    let p144 = cx144.plant.first().ok_or("CX-144 missing plant")?;
    if p144.id != "BD-083:cx-144"
        || p144.feature.as_deref() != Some("cx-144")
        || p144.gates
            != Some(vec![
                "GATE-KIN-04".to_owned(),
                "GATE-GAUNT-03".to_owned(),
                "GATE-GAUNT-06".to_owned(),
            ])
    {
        return Err(format!("CX-144 plant mismatch: {p144:?}"));
    }

    // CX-151 FACT with rerun = false and source
    let cx151 = cxs.get("CX-151").ok_or("missing CX-151")?;
    if !cx151.label.starts_with("FACT ") || cx151.rerun != Some(false) {
        return Err(format!("CX-151 FACT/rerun invalid: {:?}", cx151.label));
    }

    // K5 and K6 carry D-10 and KILL-INTERACT
    for idx in [4usize, 5usize] {
        let row = cxs.get(&late[idx]).ok_or("missing K5/K6")?;
        if !row.rule_ids.iter().any(|x| x == "D-10")
            || !row.rule_ids.iter().any(|x| x == "KILL-INTERACT")
        {
            return Err(format!("{} missing D-10/KILL-INTERACT", row.id));
        }
    }

    // Negative controls: empty plant, carrier-less plant, and CX-151 relabelled DESIGN
    let mut bad = rows;
    bad[0].plant.clear();
    let gate_ids: BTreeSet<String> = GateRegistry::load(root)
        .map_err(|e| format!("load gates.toml: {e}"))?
        .all()
        .iter()
        .map(|g| g.id.clone())
        .collect();
    if check_linkage_rows(&bad, &gate_ids, &BTreeSet::new()).is_ok() {
        return Err("empty plant was not rejected".to_owned());
    }
    let mut bad_cxs_rows = cxs.all().to_vec();
    let r151 = bad_cxs_rows
        .iter_mut()
        .find(|r| r.id == "CX-151")
        .ok_or("missing CX-151")?;
    r151.label = "DESIGN".to_owned();
    match Counterexamples::parse_str(
        &serialize_counterexamples_file(&bad_cxs_rows),
        COUNTEREXAMPLES_PATH,
    ) {
        Ok(_) => {
            return Err(
                "relabelled DESIGN CX-151 with `rerun` was not refused by parser".to_owned(),
            );
        }
        Err(e) => {
            let msg = e.to_string();
            if !msg.contains("CX-151") || !msg.contains("FACT") {
                return Err(format!(
                    "expected CX-151 FACT-only rerun refusal, got: {msg}"
                ));
            }
        }
    }
    Ok("all 24 kinds, plants, CX-144 gates, and CX-151 FACT verified".to_owned())
}

fn cx_block_request_impl(root: &Path) -> Result<String, String> {
    let ledger = AllocationLedger::load(root).map_err(|e| format!("load allocations.toml: {e}"))?;
    validate_ledger(&ledger, ALLOCATIONS_PATH)
        .map_err(|e| format!("allocations.toml invalid: {e}"))?;
    let late = late_kinesis_ids(root)?;
    let (cxs, _) =
        Counterexamples::load(root).map_err(|e| format!("load counterexamples.toml: {e}"))?;
    for (id, slug) in late.iter().zip(LATE_KINESIS_SLUGS) {
        let row = cxs.get(id).ok_or_else(|| format!("missing {id}"))?;
        if row.slug.as_deref() != Some(slug) {
            return Err(format!("{id}: expected slug `{slug}`, got {:?}", row.slug));
        }
    }

    // Negative control: numbering outside N16-CX's block must fail `unallocated-number`.
    let mut mutated = cxs.all().to_vec();
    let first_late = mutated
        .iter_mut()
        .find(|r| r.id == late[0])
        .ok_or("missing first late Kinesis row")?;
    first_late.id = "CX-9999".to_owned();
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
    .expect_err("out-of-block CX-9999 must fail validate_cx_rows");
    if err.reason != HarnessReason::UnallocatedNumber {
        return Err(format!("expected unallocated-number, got {:?}", err.reason));
    }
    Ok(format!("N16-CX block {}..={} verified", late[0], late[14]))
}

fn cx_k9_branches_impl(root: &Path) -> Result<String, String> {
    let (cxs, _) =
        Counterexamples::load(root).map_err(|e| format!("load counterexamples.toml: {e}"))?;
    let late = late_kinesis_ids(root)?;
    let k9 = cxs.get(&late[8]).ok_or("missing K9")?;
    // Parallelogram a=c=1, b=d=2 at theta=90 deg:
    // crank tip P=(0,1), ground pivot O2=(2,0); reflect open coupler end (2,1) across line P-O2:
    // line direction u=(2,-1)/sqrt(5), normal n=(1,2)/sqrt(5), signed dist of (2,1) from (2,0) along n is 2/sqrt(5)
    // reflected point = (2,1) - 2*(2/5)*(1,2) = (2 - 0.8, 1 - 1.6) = (1.2, -0.6)
    let x = 2.0_f64 - 0.8;
    let y = 1.0_f64 - 1.6;
    let phi_crossed = (y).atan2(x - 2.0).to_degrees();
    let phi_open = (1.0_f64).atan2(0.0).to_degrees();
    if (x - 1.2).abs() > 1e-12 || (y - (-0.6)).abs() > 1e-12 {
        return Err(format!("K9 crossed coupler end mismatch: ({x}, {y})"));
    }
    if (phi_crossed - (-143.1301)).abs() > 1e-3 || (phi_open - 90.0).abs() > 1e-12 {
        return Err(format!(
            "K9 branch angles mismatch: open={phi_open} crossed={phi_crossed}"
        ));
    }
    if !k9.case.contains("-143.13") || !k9.case.contains("(1.2, -0.6)") {
        return Err("K9 case text missing -143.13 / (1.2, -0.6)".to_owned());
    }
    Ok("K9 open (90 deg) and crossed (-143.13 deg, (1.2, -0.6)) verified".to_owned())
}

fn cx_planted_missing_owner_fails_impl(root: &Path) -> Result<String, String> {
    let (_cxs, mut rows) = load_kinesis_rows(root)?;
    let gates = GateRegistry::load(root).map_err(|e| format!("load gates.toml: {e}"))?;
    let gate_ids = control_target_ids(&gates);
    let _scratch = scratch_dir("missing-owner");
    rows[0].plant[0].id = ":cx-144".to_owned();
    if check_linkage_rows(&rows, &gate_ids, &BTreeSet::new()).is_ok() {
        return Err("planted missing owner was not caught".to_owned());
    }
    Ok("planted missing owner rejected cleanly".to_owned())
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

fn run_complete(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::kinesis_cx::cx_registry_rows_complete",
        cx_registry_rows_complete_impl(&active_root()),
    )
}
fn run_arithmetic(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::kinesis_cx::cx_arithmetic_recomputed",
        cx_arithmetic_recomputed_impl(&active_root()),
    )
}
fn run_linkage(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::kinesis_cx::cx_linkage",
        cx_linkage_impl(&active_root()),
    )
}
fn run_kinds(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::kinesis_cx::cx_kinds_and_plants",
        cx_kinds_and_plants_impl(&active_root()),
    )
}
fn run_block(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::kinesis_cx::cx_block_request",
        cx_block_request_impl(&active_root()),
    )
}
fn run_k9(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::kinesis_cx::cx_k9_branches",
        cx_k9_branches_impl(&active_root()),
    )
}
fn run_missing_owner(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::kinesis_cx::cx_planted_missing_owner_fails",
        cx_planted_missing_owner_fails_impl(&active_root()),
    )
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    if base.tier() != Tier::G0Laws {
        return Ok(base);
    }
    let mut entries = base.entries().to_vec();
    type Spec = (&'static str, fn(&mut Ctx) -> Outcome);
    let specs: &[Spec] = &[
        (
            "registry::kinesis_cx::cx_registry_rows_complete",
            run_complete,
        ),
        (
            "registry::kinesis_cx::cx_arithmetic_recomputed",
            run_arithmetic,
        ),
        ("registry::kinesis_cx::cx_linkage", run_linkage),
        ("registry::kinesis_cx::cx_kinds_and_plants", run_kinds),
        ("registry::kinesis_cx::cx_block_request", run_block),
        ("registry::kinesis_cx::cx_k9_branches", run_k9),
        (
            "registry::kinesis_cx::cx_planted_missing_owner_fails",
            run_missing_owner,
        ),
    ];
    for &(id, run) in specs {
        entries.push(Entry {
            id,
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &["GATE-GAUNT-01", "GATE-KIN-04"],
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

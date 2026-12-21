#![deny(unsafe_code)]

//! Numerics and determinism counterexample registry (`N35-CX`, Appendix N.32,
//! §35.3–§35.10, §35.15; `ADR-NUM-03`, `ADR-NUM-04`, `ADR-NUM-06`,
//! `INV-NUM-02`, `INV-NUM-03`, `INV-NUM-04`, `PO-NUM-01`, `PO-NUM-02`,
//! `FROB-REF-249`, `FROB-REF-561`, `FROB-REF-562`; `GATE-SPARK-05`,
//! `GATE-SPARK-15`, `GATE-SPARK-16`, `GATE-SPARK-17`, `GATE-SPARK-18`,
//! plus Round-4 Review Note #1 `GATE-GAUNT-03` on CX-368/369/371/372 and
//! `GATE-KIN-05` on CX-368).
//!
//! Holds the compiled-in binding table (`NUMERICS_CX_TABLE`) keyed by
//! `CX-364..=CX-373` attaching `test`, `owner`, `tier`, `plant_id`, `gates`,
//! and `reproduces` literals — no extra non-schema fields are placed in
//! `counterexamples.toml`. Operates strictly on real workspace registries and
//! isolated scratch copies (zero mocks, zero `unsafe`, D0 deterministic,
//! never mutates tracked files, never deletes files per `AGENTS.md` Rule 6).
//!
//! Named unit tests (`N35-CX` test plan):
//! - `cx_numerics_rows_load`
//! - `cx_numerics_literals`
//! - `cx_numerics_gates_exist`
//! - `cx_numerics_owner_binding`
//! - `cx_numerics_seeded_once`
//!
//! E2E driver (`scripts/e2e/registry_n35_cx.sh`):
//! - `e2e_n35_cx_verify_and_seed` (`#[ignore]`)

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{ALLOCATIONS_PATH, AllocationLedger};
use frob_conformance::catalogue;
use frob_conformance::controls::{CONTROLS_PATH, ControlFinding, load_and_validate};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_FINDINGS_PATH, SEED_MAP_PATH, SeedMap, join_tree, seed_tree,
    serialize_counterexamples_file, validate as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::reasons::HarnessReason;
use frob_core::id::hash_blob;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, Controls, Counterexample, Counterexamples,
    KNOWN_ANSWERS_PATH, PlanCase,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const IDMAP_PATH: &str = "planning/fable/beads/integration/load_state/main/idmap.json";
const ISSUES_JSONL_PATH: &str = ".beads/issues.jsonl";

const NUMERICS_CX_IDS: [&str; 10] = [
    "CX-364", "CX-365", "CX-366", "CX-367", "CX-368", "CX-369", "CX-370", "CX-371", "CX-372",
    "CX-373",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NumericsTestBinding {
    fn_name: &'static str,
    owner: &'static str,
    tier: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NumericsCxSpec {
    id: &'static str,
    defined_in: &'static str,
    plant_id: &'static str,
    control_kind: ControlKind,
    gates: &'static [&'static str],
    due: &'static str,
    related_kas: &'static [&'static str],
    case_literals: &'static [&'static str],
    tests: &'static [NumericsTestBinding],
}

/// Compiled-in binding table for `CX-364..=CX-373` (`N35-CX`).
/// Carries `test`, `owner`, `tier`, `gates` (including Round-4 Note #1
/// `GATE-GAUNT-03` on CX-368/369/371/372 and `GATE-KIN-05` on CX-368),
/// and required case literals outside `counterexamples.toml`.
const NUMERICS_CX_TABLE: &[NumericsCxSpec] = &[
    NumericsCxSpec {
        id: "CX-364",
        defined_in: "§35.4",
        plant_id: "N35-09:states-only-comparator",
        control_kind: ControlKind::Mutation,
        gates: &["GATE-SPARK-16"],
        due: "M2",
        related_kas: &["KA-788"],
        case_literals: &["1.0000001 m", "0.9999999 m", "2*10^-7 m"],
        tests: &[
            NumericsTestBinding {
                fn_name: "decision_differs_inside_envelope",
                owner: "N35-09",
                tier: "G1",
            },
            NumericsTestBinding {
                fn_name: "states_differ_decision_agrees",
                owner: "N35-09",
                tier: "G1",
            },
        ],
    },
    NumericsCxSpec {
        id: "CX-365",
        defined_in: "§35.4",
        plant_id: "N35-10:zero-discordant-small-n",
        control_kind: ControlKind::Mutation,
        gates: &["GATE-SPARK-16"],
        due: "M2",
        related_kas: &["KA-789"],
        case_literals: &["2.95%", "1.0002%", "0.9969%", "298", "299", "300"],
        tests: &[NumericsTestBinding {
            fn_name: "zero_discordant_small_n_is_insufficient",
            owner: "N35-10",
            tier: "G1",
        }],
    },
    NumericsCxSpec {
        id: "CX-366",
        defined_in: "§35.3",
        plant_id: "N35-02:seeded-reordered-arm",
        control_kind: ControlKind::PlantedInput,
        gates: &["GATE-SPARK-17"],
        due: "M3",
        related_kas: &["KA-802", "KA-803"],
        case_literals: &["16.64", "0.95", "0.50", "10 times"],
        tests: &[
            NumericsTestBinding {
                fn_name: "seeded_but_reordered_arm_is_not_d2",
                owner: "N35-02",
                tier: "G1",
            },
            NumericsTestBinding {
                fn_name: "horizon_known_answer",
                owner: "N35-08",
                tier: "G1",
            },
            NumericsTestBinding {
                fn_name: "episode_multiplier_known_answer",
                owner: "N35-08",
                tier: "G1",
            },
        ],
    },
    NumericsCxSpec {
        id: "CX-367",
        defined_in: "§35.5",
        plant_id: "N35-13:pad-plus-zero",
        control_kind: ControlKind::Mutation,
        gates: &["GATE-SPARK-15"],
        due: "M2",
        related_kas: &["KA-786"],
        case_literals: &["0x80000000", "0x00000000", "-0.0", "+0.0"],
        tests: &[NumericsTestBinding {
            fn_name: "plus_zero_padding_changes_bits",
            owner: "N35-13",
            tier: "G1",
        }],
    },
    NumericsCxSpec {
        id: "CX-368",
        defined_in: "§35.5",
        plant_id: "N35-15:normalizer-in-segment",
        control_kind: ControlKind::Mutation,
        gates: &["GATE-SPARK-15", "GATE-GAUNT-03", "GATE-KIN-05"],
        due: "M2",
        related_kas: &["KA-787"],
        case_literals: &["1 and 3", "-1 and +1", "sees 0"],
        tests: &[NumericsTestBinding {
            fn_name: "batch_mean_normalizer_breaks_isolation",
            owner: "N35-14",
            tier: "G3",
        }],
    },
    NumericsCxSpec {
        id: "CX-369",
        defined_in: "§35.8",
        plant_id: "N35-30:uncentred-offset-range",
        control_kind: ControlKind::Mutation,
        gates: &["GATE-SPARK-05", "GATE-GAUNT-03"],
        due: "M2",
        related_kas: &["KA-790", "KA-791"],
        case_literals: &["-2^-25", "2^-21", "8.0", "0x41000000"],
        tests: &[NumericsTestBinding {
            fn_name: "uncentred_shift_returns_eight",
            owner: "N35-30",
            tier: "G1",
        }],
    },
    NumericsCxSpec {
        id: "CX-370",
        defined_in: "§35.8",
        plant_id: "BD-179:absolute-f32-positions",
        control_kind: ControlKind::Mutation,
        gates: &["GATE-SPARK-05"],
        due: "M2",
        related_kas: &["KA-792"],
        case_literals: &[
            "7.63 um", "2^-17 m", "61.0 um", "2^-14 m", "75 N", "0.75 mm", "8%", "2^-22 m",
            "0.238 um",
        ],
        tests: &[NumericsTestBinding {
            fn_name: "f32_spacing_table",
            owner: "N35-30",
            tier: "G1",
        }],
    },
    NumericsCxSpec {
        id: "CX-371",
        defined_in: "§35.9",
        plant_id: "N35-24:sequential-stream",
        control_kind: ControlKind::Mutation,
        gates: &["GATE-SPARK-15", "GATE-GAUNT-03"],
        due: "M2",
        related_kas: &["KA-793"],
        case_literals: &["r0, r1, r2", "push (r0)", "push is r1"],
        tests: &[NumericsTestBinding {
            fn_name: "extra_leg_shifts_sequential_draws",
            owner: "N35-24",
            tier: "G3",
        }],
    },
    NumericsCxSpec {
        id: "CX-372",
        defined_in: "§35.10",
        plant_id: "N35-30:chol-scale-by-ten",
        control_kind: ControlKind::Mutation,
        gates: &["GATE-SPARK-18", "GATE-GAUNT-03"],
        due: "M2",
        related_kas: &["KA-796"],
        case_literals: &["D*H*D", "powers of two"],
        tests: &[NumericsTestBinding {
            fn_name: "chol_pow2_scaling_is_bitwise_invariant",
            owner: "N35-30",
            tier: "G3",
        }],
    },
    NumericsCxSpec {
        id: "CX-373",
        defined_in: "§35.10",
        plant_id: "BD-156:unscaled-residual-tolerance",
        control_kind: ControlKind::Mutation,
        gates: &["GATE-SPARK-18"],
        due: "M2",
        related_kas: &["KA-798"],
        case_literals: &[
            "diag(1, 10^-8)",
            "(0, 10^-7)",
            "10^-6",
            "= 10",
            "diag(1, 10^4)",
            "(0, 10^-3)",
            "8,192",
            "0.671",
            "8.192*10^-4",
        ],
        tests: &[NumericsTestBinding {
            fn_name: "unscaled_tolerance_passes_wrong_answer",
            owner: "N35-30",
            tier: "G1",
        }],
    },
];

/// BD-025 load of `tree`'s `controls.toml` against `tree`'s `gates.toml`, with fixture and
/// mutation-feature checks resolved in the real workspace: the five-argument
/// `controls::load_and_validate`, called the way `cx_part0_8` and `counterexamples_perf` call it.
fn validate_tree_controls(tree: &Path) -> Result<Controls, Vec<ControlFinding>> {
    let gates = GateRegistry::load(tree).expect("load gates.toml");
    let raw = fs::read_to_string(tree.join(CONTROLS_PATH)).expect("read controls.toml");
    load_and_validate(&raw, CONTROLS_PATH, None, &gates, &real_workspace_root())
}

fn real_workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("locate workspace root")
}

fn active_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_N35_CX_ROOT")
        && !ov.is_empty()
    {
        return PathBuf::from(ov);
    }
    real_workspace_root()
}

fn scratch_dir(tag: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("CARGO_TARGET_TMPDIR"))
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n35-cx")
        .join(format!("{tag}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

#[cfg(not(unix))]
fn copy_dir_all(src: &Path, dst: &Path) {
    if !src.is_dir() {
        return;
    }
    fs::create_dir_all(dst).expect("mkdir dst");
    let mut entries: Vec<PathBuf> = fs::read_dir(src)
        .expect("read_dir src")
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().expect("file_name");
        let target = dst.join(name);
        if p.is_dir() {
            copy_dir_all(&p, &target);
        } else if p.is_file() {
            fs::copy(&p, &target).expect("copy file");
        }
    }
}

fn copy_registry_tree(src: &Path, dst: &Path) {
    let files = [
        "franken-stack.lock",
        "Cargo.toml",
        GATES_PATH,
        "registries/risks.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        ALLOCATIONS_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        "crates/frob-conformance/registry/relations.toml",
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/certifiers.toml",
        "crates/frob-conformance/registry/safety.toml",
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "crates/frob-conformance/registry/carried_v02.toml",
        "crates/frob-conformance/registry/control_history.ndjson",
        "crates/frob-conformance/registry/control_reviews.toml",
    ];
    for rel in files {
        let s = src.join(rel);
        if s.is_file() {
            let d = dst.join(rel);
            if let Some(parent) = d.parent() {
                fs::create_dir_all(parent).expect("mkdir parent");
            }
            fs::copy(&s, &d).expect("copy registry file");
        }
    }
    #[cfg(unix)]
    for dir_rel in ["docs", "receipts", "fixtures"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to).expect("symlink support dir");
        }
    }
    #[cfg(not(unix))]
    for dir_rel in ["docs/derivations", "docs/pilots", "receipts/pilots"] {
        copy_dir_all(&src.join(dir_rel), &dst.join(dir_rel));
    }
}

fn numerics_rows(cxs: &Counterexamples) -> Vec<Counterexample> {
    NUMERICS_CX_IDS
        .iter()
        .map(|id| {
            let row = cxs.get(id);
            assert!(row.is_some(), "missing numerics counterexample {id}");
            row.expect("checked above").clone()
        })
        .collect()
}

/// 2x2 Cholesky without pivoting (`L * L^T = H`) on symmetric positive-definite `[[a, b], [b, c]]`.
fn chol_2x2(a: f64, b: f64, c: f64) -> (f64, f64, f64) {
    let l00 = a.sqrt();
    let l10 = b / l00;
    let l11 = (c - l10 * l10).sqrt();
    (l00, l10, l11)
}

/// Deterministic counter-based 64-bit hash draw keyed by `(seed, address, entity)`.
fn counter_draw(seed: u64, address: u64, entity: &str) -> u64 {
    let payload = format!("{seed}:{address}:{entity}");
    let digest = hash_blob(payload.as_bytes());
    let b = digest.as_bytes();
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

fn check_numerics_rows_and_literals(root: &Path) -> Result<(), Vec<String>> {
    let mut errs = Vec::new();
    let (cxs, _) = match Counterexamples::load(root) {
        Ok(loaded) => loaded,
        Err(e) => return Err(vec![format!("load counterexamples.toml failed: {e}")]),
    };
    let ledger =
        AllocationLedger::load(root).map_err(|e| vec![format!("load allocations: {e}")])?;
    let mut opts = CxValidationOptions::for_root(root);
    opts.allocations = Some(&ledger);
    if let Err(v_errs) = validate_cx(&cxs, &opts) {
        for ve in v_errs {
            errs.push(format!("validate_cx: {ve}"));
        }
    }

    let table_by_id: BTreeMap<&str, &NumericsCxSpec> =
        NUMERICS_CX_TABLE.iter().map(|s| (s.id, s)).collect();

    // Every §35 entry in counterexamples.toml MUST appear in NUMERICS_CX_TABLE.
    for row in cxs.all() {
        if row.defined_in.starts_with("§35") && !table_by_id.contains_key(row.id.as_str()) {
            errs.push(format!(
                "§35 counterexample `{}` is missing from NUMERICS_CX_TABLE",
                row.id
            ));
        }
    }

    for spec in NUMERICS_CX_TABLE {
        let Some(row) = cxs.get(spec.id) else {
            errs.push(format!("missing required row {}", spec.id));
            continue;
        };
        if !row.numeric {
            errs.push(format!("{} must have numeric = true", spec.id));
        }
        if row.plan_case != PlanCase::Numbers {
            errs.push(format!("{} must have plan_case = \"numbers\"", spec.id));
        }
        if !row.case_supplied_by.is_empty() {
            errs.push(format!("{} must have empty case_supplied_by", spec.id));
        }
        if !row.same_as.is_empty() {
            errs.push(format!(
                "{} must not carry same_as (found `{}`; extra-same-as violates N35-CX / Appendix N count of 13)",
                spec.id, row.same_as
            ));
        }
        if row.defined_in != spec.defined_in {
            errs.push(format!(
                "{} defined_in `{}` != expected `{}`",
                spec.id, row.defined_in, spec.defined_in
            ));
        }
        if row.label != "DESIGN" {
            errs.push(format!("{} must carry label DESIGN", spec.id));
        }
        if row.control_kind != spec.control_kind {
            errs.push(format!(
                "{} control_kind {:?} != expected {:?}",
                spec.id, row.control_kind, spec.control_kind
            ));
        }
        if row.due.as_deref() != Some(spec.due) {
            errs.push(format!(
                "{} due {:?} != expected {:?}",
                spec.id, row.due, spec.due
            ));
        }
        if row.plant.len() != 1 {
            errs.push(format!(
                "{} drop-plant / plant count {} != 1",
                spec.id,
                row.plant.len()
            ));
        } else {
            let p = &row.plant[0];
            if p.id != spec.plant_id {
                errs.push(format!(
                    "{} plant.id `{}` != expected `{}`",
                    spec.id, p.id, spec.plant_id
                ));
            }
            let p_gates: BTreeSet<&str> = p
                .gates
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(String::as_str)
                .collect();
            let exp_gates: BTreeSet<&str> = spec.gates.iter().copied().collect();
            if p_gates != exp_gates {
                errs.push(format!(
                    "{} plant.gates {:?} != expected {:?}",
                    spec.id, p_gates, exp_gates
                ));
            }
            for g in spec.gates {
                if !row.rule_ids.iter().any(|r| r == g) {
                    errs.push(format!("{} rule_ids missing gate `{g}`", spec.id));
                }
            }
            if spec.control_kind == ControlKind::PlantedInput
                && p.removed_check
                    .as_deref()
                    .is_none_or(|s| s.trim().is_empty())
            {
                errs.push(format!(
                    "{} planted-input control must carry non-empty removed_check (Rule 5)",
                    spec.id
                ));
            }
        }
        for lit in spec.case_literals {
            if !row.case.contains(lit) {
                errs.push(format!(
                    "{} digit-changed / literal mismatch: case text missing `{lit}`",
                    spec.id
                ));
            }
        }
    }

    // Check every gate cited by CX-364..CX-373 resolves in registries/gates.toml.
    match GateRegistry::load(root) {
        Ok(gates) => {
            for spec in NUMERICS_CX_TABLE {
                if let Some(row) = cxs.get(spec.id) {
                    for gid in row
                        .rule_ids
                        .iter()
                        .filter(|g| g.starts_with("GATE-") || g.starts_with("KILL-"))
                    {
                        if gates.get(gid).is_none() {
                            errs.push(format!(
                                "{} unknown-gate: `{gid}` absent from registries/gates.toml",
                                spec.id
                            ));
                        }
                    }
                    for p in &row.plant {
                        for gid in p.gates.as_deref().unwrap_or(&[]) {
                            if gates.get(gid).is_none() {
                                errs.push(format!(
                                    "{} unknown-gate: plant gate `{gid}` absent from registries/gates.toml",
                                    spec.id
                                ));
                            }
                        }
                    }
                }
            }
        }
        Err(e) => errs.push(format!("load gates.toml failed: {e}")),
    }

    // Cross-check CX-215 -> CX-371 link whenever N20-CX has landed CX-215.
    if let Some(cx215) = cxs.get("CX-215")
        && cx215.case_supplied_by != "CX-371"
    {
        errs.push(format!(
            "CX-215 case_supplied_by `{}` != expected `CX-371`",
            cx215.case_supplied_by
        ));
    }

    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

fn read_closed_bead_keys(ws: &Path) -> BTreeSet<String> {
    let mut closed = BTreeSet::new();
    let Ok(raw) = fs::read_to_string(ws.join(ISSUES_JSONL_PATH)) else {
        return closed;
    };
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.contains("\"status\":\"closed\"") {
            continue;
        }
        if let Some(start) = trimmed.find("\"[")
            && let Some(end_rel) = trimmed[start + 2..].find(']')
        {
            let key = &trimmed[start + 2..start + 2 + end_rel];
            if !key.is_empty() {
                closed.insert(key.to_owned());
            }
        }
    }
    closed
}

fn scan_rust_test_fns(dir: &Path, out: &mut BTreeSet<String>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if matches!(name, "target" | ".git" | "node_modules") {
                continue;
            }
            scan_rust_test_fns(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("rs")
            && let Ok(text) = fs::read_to_string(&p)
        {
            for line in text.lines() {
                let t = line.trim();
                if let Some(rest) = t.strip_prefix("fn ")
                    && let Some((name, _)) = rest.split_once('(')
                {
                    let name = name.trim();
                    if !name.is_empty() {
                        out.insert(name.to_owned());
                    }
                }
            }
        }
    }
}

// ============================================================================
// Named Unit Tests from N35-CX Test Plan (5 required tests)
// ============================================================================

#[test]
fn cx_numerics_rows_load() {
    let root = active_root();
    if let Err(errs) = check_numerics_rows_and_literals(&root) {
        assert!(
            errs.is_empty(),
            "N35-CX validation failed:\n{}",
            errs.join("\n")
        );
    }

    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    let mut opts = CxValidationOptions::for_root(&root);
    opts.allocations = Some(&ledger);
    let report = validate_cx(&cxs, &opts).expect("validate counterexamples.toml");

    let num_ch = report
        .chapters
        .iter()
        .find(|c| c.chapter == "Numerics")
        .expect("Numerics chapter present");
    assert!(!num_ch.pending, "Numerics chapter must not be pending");
    assert_eq!(num_ch.present, 10);
    assert_eq!(num_ch.bead, "N35-CX");
    assert!(
        !report.pending_beads.iter().any(|b| b == "N35-CX"),
        "N35-CX must no longer be pending"
    );

    let rows = numerics_rows(&cxs);
    assert_eq!(rows.len(), 10);
    for (idx, row) in rows.iter().enumerate() {
        assert_eq!(row.id, NUMERICS_CX_IDS[idx]);
        assert_eq!(row.plan_case, PlanCase::Numbers);
        assert!(row.same_as.is_empty(), "{} must not set same_as", row.id);
    }

    // Cross-check every paired N35-KA identifier named in NUMERICS_CX_TABLE exists in known_answers.toml.
    let ka_raw =
        fs::read_to_string(root.join(KNOWN_ANSWERS_PATH)).expect("read known_answers.toml");
    for spec in NUMERICS_CX_TABLE {
        for ka_id in spec.related_kas {
            let needle = format!("id = \"{ka_id}\"");
            assert!(
                ka_raw.contains(&needle),
                "{} related KA `{ka_id}` missing from {KNOWN_ANSWERS_PATH}",
                spec.id
            );
        }
    }

    // Committed docs/registers/COUNTEREXAMPLES.md matches catalogue::print byte-for-byte.
    if root == real_workspace_root() {
        let raw = fs::read(root.join(COUNTEREXAMPLES_PATH)).expect("read counterexamples.toml");
        let rendered = catalogue::print(&raw).expect("catalogue::print");
        let committed = fs::read_to_string(root.join(catalogue::COUNTEREXAMPLES_PRINTOUT_PATH))
            .expect("read docs/registers/COUNTEREXAMPLES.md");
        assert_eq!(
            committed, rendered,
            "docs/registers/COUNTEREXAMPLES.md must match catalogue::print byte-for-byte"
        );
    }

    // Duplicate identifier is rejected by loader.
    let mut dup_rows = rows.clone();
    dup_rows[1].id = "CX-364".to_owned();
    let dup_err = Counterexamples::parse_str(
        &serialize_counterexamples_file(&dup_rows),
        COUNTEREXAMPLES_PATH,
    )
    .expect_err("duplicate CX-364 must be rejected");
    assert!(
        dup_err.to_string().contains("duplicate id"),
        "unexpected duplicate error: {dup_err}"
    );

    // Confirm a 14th plan-time same_as entry (setting same_as = "CX-215" on CX-371) exceeds 13.
    let mut synthetic_rows: Vec<Counterexample> = Vec::new();
    let base_template = rows[0].clone();
    for idx in 1..=14usize {
        let mut r = base_template.clone();
        r.id = format!("CX-{idx:03}");
        r.defined_in = "§0.7".to_owned();
        r.same_as = String::new();
        synthetic_rows.push(r);
    }
    for idx in 15..=28usize {
        let mut r = base_template.clone();
        r.id = format!("CX-{idx:03}");
        r.defined_in = "§10".to_owned();
        r.same_as = format!("CX-{:03}", idx - 14);
        synthetic_rows.push(r);
    }
    let syn_cxs = Counterexamples::parse_str(
        &serialize_counterexamples_file(&synthetic_rows),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse synthetic 14-same_as catalogue");
    let syn_errs =
        validate_cx(&syn_cxs, &opts).expect_err("14th plan-time same_as must fail validation");
    assert!(
        syn_errs
            .iter()
            .any(|e| e.reason == HarnessReason::CxCountMismatch && e.detail.contains("14")),
        "expected CxCountMismatch on 14 plan-time same_as entries, got {syn_errs:?}"
    );
}

#[test]
fn cx_numerics_literals() {
    let root = active_root();
    if let Err(errs) = check_numerics_rows_and_literals(&root) {
        assert!(
            errs.is_empty(),
            "N35-CX literal validation failed:\n{}",
            errs.join("\n")
        );
    }

    // CX-364: 1.0000001 m vs 0.9999999 m -> state error 2e-7 m (inside envelope), verdicts differ.
    let x_a: f64 = 1.0000001;
    let x_b: f64 = 0.9999999;
    let state_err = (x_a - x_b).abs();
    assert!((state_err - 2.0e-7).abs() < 1e-15);
    let envelope = 1.0e-3;
    let shortcut_agrees = state_err < envelope;
    let verdict_a = x_a >= 1.0;
    let verdict_b = x_b >= 1.0;
    assert!(shortcut_agrees, "shortcut sees state error inside envelope");
    assert_ne!(verdict_a, verdict_b, "actual task verdicts disagree");
    // Converse: 1 m apart, both fell (< 0.0) -> decisions agree.
    let (fall_a, fall_b) = (-1.0_f64, -2.0_f64);
    assert!((fall_a - fall_b).abs() == 1.0);
    assert_eq!(fall_a < 0.0, fall_b < 0.0);

    // CX-365: 1 - 0.05^(1/n) at n = 100, 298, 299.
    let upper_95 = |n: u32| -> f64 { 1.0 - 0.05_f64.powf(1.0 / f64::from(n)) };
    let u100 = upper_95(100) * 100.0;
    let u298 = upper_95(298) * 100.0;
    let u299 = upper_95(299) * 100.0;
    assert_eq!(format!("{u100:.2}%"), "2.95%");
    assert_eq!(format!("{u298:.4}%"), "1.0002%");
    assert_eq!(format!("{u299:.4}%"), "0.9969%");
    assert!(
        upper_95(100) > 0.01,
        "n=100 cannot show <1% (shortcut wrong)"
    );
    assert!(upper_95(298) > 0.01, "n=298 still above 1%");
    assert!(upper_95(299) < 0.01, "n=299 is first n below 1%");

    // CX-366: ln(2^24) = 16.64 and (1 - 0.50)/(1 - 0.95) = 10.
    let horizon_coeff = (2.0_f64.powi(24)).ln();
    assert_eq!(format!("{horizon_coeff:.2}"), "16.64");
    let ep_mult = (1.0_f64 - 0.50) / (1.0_f64 - 0.95);
    assert!((ep_mult - 10.0).abs() < 1e-12);

    // CX-367: bit-for-bit (-0.0f32) + (+0.0f32) = 0x00000000 vs (-0.0f32) + (-0.0f32) = 0x80000000.
    let neg_zero: f32 = -0.0_f32;
    let pos_zero: f32 = 0.0_f32;
    let padded_wrong: f32 = neg_zero + pos_zero;
    let padded_right: f32 = neg_zero + neg_zero;
    assert_eq!(neg_zero.to_bits(), 0x8000_0000);
    assert_eq!(padded_wrong.to_bits(), 0x0000_0000);
    assert_eq!(padded_right.to_bits(), 0x8000_0000);
    assert_eq!(neg_zero, padded_wrong, "values compare equal");
    assert_ne!(neg_zero.to_bits(), padded_wrong.to_bits(), "bits differ!");

    // CX-368: batch mean normalizer on [1, 3] gives [-1, +1], alone [1] gives [0].
    let batch = [1.0_f64, 3.0_f64];
    let batch_mean = (batch[0] + batch[1]) / 2.0;
    let norm_batch = [batch[0] - batch_mean, batch[1] - batch_mean];
    let norm_alone = batch[0] - batch[0];
    assert_eq!(norm_batch, [-1.0, 1.0]);
    assert_eq!(norm_alone, 0.0);
    assert_ne!(
        norm_batch[0], norm_alone,
        "world 0 sees different obs in batch vs alone"
    );

    // CX-369: (-2^-25f32) + 8.0f32 == 8.0f32 (0x41000000) vs centred [-4, 4).
    let drift: f32 = -2.0_f32.powi(-25);
    let spacing_below_8: f32 = 8.0_f32 - f32::from_bits(8.0_f32.to_bits() - 1);
    assert_eq!(spacing_below_8, 2.0_f32.powi(-21));
    let uncentred_shifted: f32 = drift + 8.0_f32;
    assert_eq!(uncentred_shifted, 8.0_f32);
    assert_eq!(uncentred_shifted.to_bits(), 0x4100_0000);
    assert!(
        uncentred_shifted >= 8.0_f32,
        "uncentred shift leaves [0, 8) and loses the -2^-25 m offset"
    );
    assert!(
        (-4.0_f32..4.0_f32).contains(&drift),
        "centred [-4, 4) keeps -2^-25 m exact without re-anchoring"
    );

    // CX-370: f32 spacing at 100 m (2^-17 = 7.63 um), 1 km (2^-14 = 61.0 um), [-4, 4) (2^-22 = 0.238 um),
    // and 75 N / 10^5 N/m = 0.75 mm -> 61 um / 0.75 mm ~= 8%.
    let ulp_100 = f32::from_bits(100.0_f32.to_bits() + 1) - 100.0_f32;
    let ulp_1000 = f32::from_bits(1000.0_f32.to_bits() + 1) - 1000.0_f32;
    let ulp_cell = 4.0_f32 - f32::from_bits(4.0_f32.to_bits() - 1);
    assert_eq!(ulp_100, 2.0_f32.powi(-17));
    assert_eq!(ulp_1000, 2.0_f32.powi(-14));
    assert_eq!(ulp_cell, 2.0_f32.powi(-22));
    assert_eq!(format!("{:.2}", f64::from(ulp_100) * 1e6), "7.63");
    assert_eq!(format!("{:.1}", f64::from(ulp_1000) * 1e6), "61.0");
    assert_eq!(format!("{:.3}", f64::from(ulp_cell) * 1e6), "0.238");
    let penetration_m = 75.0_f64 / 1.0e5_f64;
    assert!((penetration_m - 0.00075).abs() < 1e-15);
    let force_noise_pct = f64::from(ulp_1000) / penetration_m * 100.0;
    assert!((force_noise_pct - 8.138).abs() < 0.05);

    // CX-371: sequential draws r0, r1, r2 shift when Design B inserts one extra leg draw;
    // counter-based draws keyed by entity keep push and friction identical.
    let seq = [
        counter_draw(42, 0, "seq"),
        counter_draw(42, 1, "seq"),
        counter_draw(42, 2, "seq"),
    ];
    let (design_a_push_seq, design_a_fric_seq) = (seq[0], seq[1]);
    let (design_b_push_seq, design_b_fric_seq) = (seq[1], seq[2]);
    assert_ne!(
        design_a_push_seq, design_b_push_seq,
        "sequential stream shifts push r0 -> r1"
    );
    assert_ne!(
        design_a_fric_seq, design_b_fric_seq,
        "sequential stream shifts friction r1 -> r2"
    );
    let push_a = counter_draw(42, 0, "body:torso:push");
    let push_b = counter_draw(42, 0, "body:torso:push");
    let fric_a = counter_draw(42, 0, "contact:floor:mu");
    let fric_b = counter_draw(42, 0, "contact:floor:mu");
    assert_eq!(push_a, push_b);
    assert_eq!(fric_a, fric_b);

    // CX-372: Cholesky without pivoting is bitwise invariant under power-of-two scaling,
    // whereas scaling by 10 changes bits.
    let (a, b, c) = (3.0_f64, 1.0_f64, 7.0_f64);
    let (l00, l10, l11) = chol_2x2(a, b, c);
    let (d0, d1) = (8.0_f64, 0.25_f64); // 2^3, 2^-2
    let (s00, s10, s11) = chol_2x2(d0 * d0 * a, d0 * d1 * b, d1 * d1 * c);
    assert_eq!(s00.to_bits(), (d0 * l00).to_bits());
    assert_eq!(s10.to_bits(), (d1 * l10).to_bits());
    assert_eq!(s11.to_bits(), (d1 * l11).to_bits());
    let (t0, t1) = (10.0_f64, 0.1_f64);
    let (u00, u10, u11) = chol_2x2(t0 * t0 * a, t0 * t1 * b, t1 * t1 * c);
    let diff_bits = (u00.to_bits() != (t0 * l00).to_bits())
        || (u10.to_bits() != (t1 * l10).to_bits())
        || (u11.to_bits() != (t1 * l11).to_bits());
    assert!(
        diff_bits,
        "scaling by 10 must alter at least one bit vs D*L"
    );

    // CX-373: H = diag(1, 1e-8), r = (0, 1e-7), tol = 1e-6.
    let h22 = 1.0e-8_f64;
    let r2 = 1.0e-7_f64;
    let tol = 1.0e-6_f64;
    assert!(
        r2 < tol,
        "unscaled residual passes tolerance 1e-6 (shortcut wrong)"
    );
    let err2 = r2 / h22;
    assert!((err2 - 10.0).abs() < 1e-12, "true unknown error is 10");
    // Plan illustration D = diag(1, 10^4) -> scaled residual = 1e-3 > 1e-6.
    let d22_plan = 1.0e4_f64;
    let scaled_r_plan = d22_plan * r2;
    assert!((scaled_r_plan - 1.0e-3).abs() < 1e-15);
    assert!(scaled_r_plan > tol);
    // Power-of-two rule D22 = 2^13 = 8,192 -> scaled diag = 0.67108864 in [0.5, 2), residual = 8.192e-4 > 1e-6.
    let d22_pow2 = 2.0_f64.powi(13);
    assert_eq!(d22_pow2, 8192.0);
    let scaled_diag = d22_pow2 * d22_pow2 * h22;
    assert!((0.5..2.0).contains(&scaled_diag));
    assert_eq!(format!("{scaled_diag:.3}"), "0.671");
    let scaled_r_pow2 = d22_pow2 * r2;
    assert!((scaled_r_pow2 - 8.192e-4).abs() < 1e-15);
    assert!(scaled_r_pow2 > tol);
}

#[test]
fn cx_numerics_gates_exist() {
    let root = active_root();
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let (cxs, _) = Counterexamples::load(&root).expect("load counterexamples.toml");

    for spec in NUMERICS_CX_TABLE {
        let row = cxs.get(spec.id).expect("row exists");
        for gid in spec.gates {
            assert!(
                gates.get(gid).is_some(),
                "{} table gate `{gid}` missing from registries/gates.toml",
                spec.id
            );
        }
        for p in &row.plant {
            for gid in p.gates.as_deref().unwrap_or(&[]) {
                assert!(
                    gates.get(gid).is_some(),
                    "{} plant gate `{gid}` missing from registries/gates.toml",
                    spec.id
                );
            }
        }
    }
}

#[test]
fn cx_numerics_owner_binding() {
    let ws = real_workspace_root();
    let idmap = fs::read_to_string(ws.join(IDMAP_PATH)).expect("read idmap.json");
    let closed_beads = read_closed_bead_keys(&ws);
    let mut workspace_fns = BTreeSet::new();
    scan_rust_test_fns(&ws.join("crates"), &mut workspace_fns);

    let mut bound = 0usize;
    let mut unbound = 0usize;
    for spec in NUMERICS_CX_TABLE {
        let (plant_bead, _) = spec
            .plant_id
            .split_once(':')
            .expect("plant_id must be <bead>:<slug>");
        let bead_key = format!("\"{plant_bead}\":");
        assert!(
            idmap.lines().any(|l| l.trim().starts_with(&bead_key)),
            "{} planting bead `{plant_bead}` missing from {IDMAP_PATH}",
            spec.id
        );
        let mut row_bound = true;
        for t in spec.tests {
            assert!(
                matches!(t.tier, "G0" | "G1" | "G2" | "G3" | "G4" | "G5"),
                "{} invalid tier `{}` for {}",
                spec.id,
                t.tier,
                t.fn_name
            );
            let t_key = format!("\"{}\":", t.owner);
            assert!(
                idmap.lines().any(|l| l.trim().starts_with(&t_key)),
                "{} owner bead `{}` missing from {IDMAP_PATH}",
                spec.id,
                t.owner
            );
            let present = workspace_fns.contains(t.fn_name);
            if closed_beads.contains(t.owner) {
                assert!(
                    present,
                    "{} owner bead {} is closed, yet test `{}` is missing from crates/",
                    spec.id, t.owner, t.fn_name
                );
            }
            if !present {
                row_bound = false;
            }
        }
        if row_bound {
            bound += 1;
        } else {
            unbound += 1;
        }
    }
    assert_eq!(bound + unbound, NUMERICS_CX_TABLE.len());
}

#[test]
fn cx_numerics_seeded_once() {
    let root = active_root();
    let live_ws = real_workspace_root();

    // N35-CX writes no control rows. N38a-16 now consumes three of its
    // plants and CX-144. Only the seeder's mapped records may be present.
    let live_controls = validate_tree_controls(&live_ws).expect("validate live controls.toml");
    let (live_map, present) = SeedMap::load(&live_ws).unwrap();
    assert!(present);

    let tmp = scratch_dir("seeded_once");
    copy_registry_tree(&root, &tmp);

    let out1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    assert!(
        out1.validation.is_ok(),
        "seed pass 1 validation errors: {:?}",
        out1.validation.errors
    );
    let ctrl_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read scratch controls pass 1");
    let map_1 = fs::read(tmp.join(SEED_MAP_PATH)).expect("read scratch seed_map pass 1");

    let out2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    assert!(out2.is_noop(), "second seeding pass must be a no-op");
    assert_eq!(
        fs::read(tmp.join(CONTROLS_PATH)).expect("read scratch controls pass 2"),
        ctrl_1,
        "second seeding changed controls.toml"
    );
    assert_eq!(
        fs::read(tmp.join(SEED_MAP_PATH)).expect("read scratch seed_map pass 2"),
        map_1,
        "second seeding changed seed_map.toml"
    );

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree on scratch copy");
    assert!(join.is_ok(), "join findings: {:?}", join.findings);

    let seeded_controls =
        validate_tree_controls(&tmp).expect("BD-025 validate scratch controls.toml");
    let plants = NUMERICS_CX_TABLE
        .iter()
        .map(|spec| (spec.id, spec.plant_id))
        .chain([("CX-144", "BD-083:cx-144")]);
    for (id, plant) in plants {
        let mapped = live_map.get(id, plant);
        let committed: Vec<_> = live_controls
            .all()
            .iter()
            .filter(|c| c.seed == id)
            .collect();
        if matches!(id, "CX-144" | "CX-368" | "CX-371" | "CX-372") {
            assert!(mapped.is_some(), "missing N38a-16 plant {id} {plant}");
        }
        let Some(nc) = mapped else {
            assert!(committed.is_empty(), "unmapped live control for {id}");
            continue;
        };
        let [original] = committed.as_slice() else {
            panic!("{id} must have exactly one live control for {plant}");
        };
        assert_eq!(original.id, nc);
        assert_eq!(out1.seed_map.get(id, plant), Some(nc));
        assert_eq!(out2.seed_map.get(id, plant), Some(nc));
        assert!(!out1.newly_allocated_controls.contains(&original.id));
        assert_eq!(seeded_controls.get(nc), Some(*original), "{id} changed");
    }
    for spec in NUMERICS_CX_TABLE {
        let matching: Vec<_> = seeded_controls
            .all()
            .iter()
            .filter(|c| c.seed == spec.id)
            .collect();
        assert_eq!(
            matching.len(),
            1,
            "{} must seed exactly one control, got {}",
            spec.id,
            matching.len()
        );
        let c = matching[0];
        let got_gates: BTreeSet<&str> = c.gate.iter().map(String::as_str).collect();
        let exp_gates: BTreeSet<&str> = spec.gates.iter().copied().collect();
        assert_eq!(got_gates, exp_gates, "{} seeded gates mismatch", spec.id);
        assert!(!c.target.trim().is_empty(), "{} target empty", spec.id);
        assert!(!c.defect.trim().is_empty(), "{} defect empty", spec.id);
        assert!(!c.expect.trim().is_empty(), "{} expect empty", spec.id);
    }
}

// ============================================================================
// E2E driver for scripts/e2e/registry_n35_cx.sh
// ============================================================================

fn apply_plant_on_scratch(plant: &str, scratch: &Path) {
    let cx_path = scratch.join(COUNTEREXAMPLES_PATH);
    let raw = fs::read_to_string(&cx_path).expect("read scratch counterexamples.toml");
    let mutated = match plant {
        "drop-plant" => {
            let needle = "  { id = \"N35-09:states-only-comparator\",";
            assert!(raw.contains(needle), "missing CX-364 plant line");
            let mut out = String::with_capacity(raw.len());
            let mut in_364_plant = false;
            for line in raw.lines() {
                if line.starts_with(needle) {
                    in_364_plant = true;
                    continue;
                }
                if in_364_plant && line.trim() == "]" {
                    in_364_plant = false;
                    out.push_str("]\n");
                    continue;
                }
                out.push_str(line);
                out.push('\n');
            }
            out
        }
        "unknown-gate" => {
            let target = "gates = [\"GATE-SPARK-16\"], feature = \"states-only-comparator\"";
            assert!(raw.contains(target), "missing CX-364 gates line");
            raw.replacen(
                target,
                "gates = [\"GATE-SPARK-99\"], feature = \"states-only-comparator\"",
                1,
            )
        }
        "digit-changed" => {
            let target = "0.9969% at n = 299";
            assert!(raw.contains(target), "missing CX-365 0.9969% literal");
            raw.replacen(target, "0.9996% at n = 299", 1)
        }
        "extra-same-as" => {
            let marker = "id = \"CX-371\"";
            let pos = raw.find(marker).expect("missing CX-371");
            let rest = &raw[pos..];
            let sa = "same_as = \"\"";
            let sa_pos = rest.find(sa).expect("missing CX-371 same_as");
            let mut out = String::with_capacity(raw.len() + 8);
            out.push_str(&raw[..pos + sa_pos]);
            out.push_str("same_as = \"CX-215\"");
            out.push_str(&raw[pos + sa_pos + sa.len()..]);
            out
        }
        other => {
            assert!(other.is_empty(), "unknown FROB_N35_CX_PLANT `{other}`");
            raw
        }
    };
    fs::write(&cx_path, mutated).expect("write mutated scratch counterexamples.toml");
}

#[test]
#[ignore = "driven by scripts/e2e/registry_n35_cx.sh"]
fn e2e_n35_cx_verify_and_seed() {
    let ws = real_workspace_root();
    let plant = env::var("FROB_N35_CX_PLANT").ok().filter(|s| !s.is_empty());

    let tmp = scratch_dir(plant.as_deref().unwrap_or("e2e"));
    copy_registry_tree(&ws, &tmp);

    if let Some(ref p) = plant {
        apply_plant_on_scratch(p, &tmp);
        let errs = check_numerics_rows_and_literals(&tmp)
            .expect_err("planted defect MUST fail N35-CX validation");
        assert!(
            errs.is_empty(),
            "N35_CX_PLANT_REJECTED plant={p} scratch={} reasons={}",
            tmp.display(),
            errs.join(" | ")
        );
    }

    if let Err(errs) = check_numerics_rows_and_literals(&tmp) {
        assert!(
            errs.is_empty(),
            "N35-CX validation failed:\n{}",
            errs.join("\n")
        );
    }

    let cat_digest = hash_blob(&fs::read(tmp.join(COUNTEREXAMPLES_PATH)).expect("read cx"));
    let out1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    assert!(out1.validation.is_ok(), "{:?}", out1.validation.errors);
    let ctrl_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls pass 1");
    let d1 = hash_blob(&ctrl_1);

    let out2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    assert!(out2.is_noop(), "second seeding pass must be a no-op");
    let ctrl_2 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls pass 2");
    let d2 = hash_blob(&ctrl_2);
    assert_eq!(d1, d2, "second seeding changed controls.toml");

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join findings: {:?}", join.findings);

    let seeded_controls =
        validate_tree_controls(&tmp).expect("BD-025 validate scratch controls.toml");
    let mut controls_seeded = 0usize;
    let mut stale = 0usize;
    for spec in NUMERICS_CX_TABLE {
        let matched: Vec<_> = seeded_controls
            .all()
            .iter()
            .filter(|c| c.seed == spec.id)
            .collect();
        assert_eq!(matched.len(), 1, "{} seeded count", spec.id);
        controls_seeded += 1;
        if matched[0].last_seen.is_none() {
            stale += 1;
        }
    }

    let mut workspace_fns = BTreeSet::new();
    scan_rust_test_fns(&ws.join("crates"), &mut workspace_fns);
    let mut bound = 0usize;
    let mut unbound = 0usize;
    for spec in NUMERICS_CX_TABLE {
        if spec.tests.iter().all(|t| workspace_fns.contains(t.fn_name)) {
            bound += 1;
        } else {
            unbound += 1;
        }
    }

    #[allow(clippy::print_stdout)]
    {
        println!(
            "N35_CX_METRICS entries={} controls_seeded={} bound={} unbound={} stale={}",
            NUMERICS_CX_TABLE.len(),
            controls_seeded,
            bound,
            unbound,
            stale
        );
        println!(
            "N35_CX_DIGESTS catalogue={} controls_pass1={} controls_pass2={}",
            cat_digest.to_hex(),
            d1.to_hex(),
            d2.to_hex()
        );
    }
}

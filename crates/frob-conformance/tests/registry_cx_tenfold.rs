#![deny(unsafe_code)]

//! Counterexample and negative-control registry tests for the ten-fold harness
//! (`N39-CX`, §39.9, §39.14, §39.16, §39.17, §39.20, §39.21, §39.22, `GATE-TENFOLD-01`..`-13`).
//!
//! Operates strictly on real workspace registries and isolated scratch copies (no mocks,
//! zero `unsafe`, D0 deterministic arithmetic, never deletes files per AGENTS.md Rule 6).
//!
//! Named unit tests (`N39-CX` test plan):
//! - `entries_load`
//! - `block_request_of_27`
//! - `each_gate_has_control`
//! - `seven_named_controls_on_gate_03`
//! - `planting_beads_live`
//! - `expect_differs_from_truth`
//! - `normal_tail_rows`
//! - `reused_entries_reported`
//! - `tag_past_due_fails`

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, BlockStatus, RegistryKind, issue_pending, validate_ledger,
    validate_provisional_tags,
};
use frob_conformance::catalogue;
use frob_conformance::control_runner::{
    ControlEval, ControlRunnerConfig, evaluate_control_default,
};
use frob_conformance::controls::{CONTROLS_PATH, validate as validate_controls};
use frob_conformance::counterexamples::{
    CxValidationOptions, JoinOptions, RULE_GATES_PATH, SEED_FINDINGS_PATH, SEED_MAP_PATH,
    SeedFindings, SeedMap, join_tree, seed_tree, serialize_counterexamples_file,
    validate as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::reasons::HarnessReason;
use frob_conformance::tiers::Milestone;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Control, ControlKind, Controls, Counterexample, Counterexamples,
    KNOWN_ANSWERS_PATH, PlanCase,
};

/// The controls of a counterexample. One that already stood under a gate keeps that gate as its seed, so the seed map tells.
fn controls_of<'a>(controls: &'a [Control], map: &SeedMap, id: &str) -> Vec<&'a Control> {
    let mapped = map.all();
    let of = |c: &&Control| mapped.iter().any(|e| e.seed == id && e.nc == c.id);
    controls.iter().filter(of).collect()
}

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const DERIVATION_PATH: &str = "docs/derivations/tenfold/tf-cx.md";
const IDMAP_PATH: &str = "planning/fable/beads/integration/load_state/main/idmap.json";
const TENFOLD_BLOCK_OWNER: &str = "N39-CX";
const TENFOLD_BLOCK_SECTION: &str = "§39.9, §39.14, §39.16, §39.17, §39.20, §39.21, §39.22";

const TENFOLD_GATES: [&str; 13] = [
    "GATE-TENFOLD-01",
    "GATE-TENFOLD-02",
    "GATE-TENFOLD-03",
    "GATE-TENFOLD-04",
    "GATE-TENFOLD-05",
    "GATE-TENFOLD-06",
    "GATE-TENFOLD-07",
    "GATE-TENFOLD-08",
    "GATE-TENFOLD-09",
    "GATE-TENFOLD-10",
    "GATE-TENFOLD-11",
    "GATE-TENFOLD-12",
    "GATE-TENFOLD-13",
];

struct TenfoldEntrySpec {
    id: &'static str,
    slug: &'static str,
    kind: ControlKind,
    plant_id: &'static str,
    gates: &'static [&'static str],
    due: &'static str,
    /// Required defective observation marker vs true value marker (both must be distinct).
    defect_marker: &'static str,
    truth_marker: &'static str,
}

const TENFOLD_SPECS: [TenfoldEntrySpec; 27] = [
    TenfoldEntrySpec {
        id: "CX-401",
        slug: "TF-CX-01",
        kind: ControlKind::Mutation,
        plant_id: "N39a-27:avg_ratios",
        gates: &["GATE-TENFOLD-03"],
        due: "M3",
        defect_marker: "6.23",
        truth_marker: "2.647",
    },
    TenfoldEntrySpec {
        id: "CX-402",
        slug: "TF-CX-02",
        kind: ControlKind::Mutation,
        plant_id: "N39a-27:drop_censored",
        gates: &["GATE-TENFOLD-03"],
        due: "M3",
        defect_marker: "7.05",
        truth_marker: "2.647",
    },
    TenfoldEntrySpec {
        id: "CX-403",
        slug: "TF-CX-03",
        kind: ControlKind::Mutation,
        plant_id: "N39a-37:wrong_arm_ceiling",
        gates: &["GATE-TENFOLD-03", "GATE-TENFOLD-09"],
        due: "M1",
        defect_marker: "1.11",
        truth_marker: "2.206",
    },
    TenfoldEntrySpec {
        id: "CX-404",
        slug: "TF-CX-04",
        kind: ControlKind::Mutation,
        plant_id: "N39a-17:limit_as_warm",
        gates: &["GATE-TENFOLD-03"],
        due: "M3",
        defect_marker: "8.617",
        truth_marker: "2.120",
    },
    TenfoldEntrySpec {
        id: "CX-405",
        slug: "TF-CX-05",
        kind: ControlKind::PlantedInput,
        plant_id: "N39a-17:standing_asset_omitted",
        gates: &["GATE-TENFOLD-03"],
        due: "M3",
        defect_marker: "N* = 1",
        truth_marker: "N* = 5",
    },
    TenfoldEntrySpec {
        id: "CX-406",
        slug: "TF-CX-06",
        kind: ControlKind::Mutation,
        plant_id: "N39a-29:normal_guard",
        gates: &["GATE-TENFOLD-03"],
        due: "M3",
        defect_marker: "9/12",
        truth_marker: "10/12",
    },
    TenfoldEntrySpec {
        id: "CX-407",
        slug: "TF-CX-07",
        kind: ControlKind::PlantedInput,
        plant_id: "N39a-33:four_family_cell",
        gates: &["GATE-TENFOLD-03", "GATE-TENFOLD-04"],
        due: "M3",
        defect_marker: "0.0625",
        truth_marker: "0.05",
    },
    TenfoldEntrySpec {
        id: "CX-408",
        slug: "TF-CX-08",
        kind: ControlKind::Mutation,
        plant_id: "N39a-30:bootstrap_zero_counts",
        gates: &["GATE-TENFOLD-03"],
        due: "M3",
        defect_marker: "width 0",
        truth_marker: "0.117346",
    },
    TenfoldEntrySpec {
        id: "CX-409",
        slug: "TF-CX-09",
        kind: ControlKind::PlantedInput,
        plant_id: "N39a-35:peek_verdict",
        gates: &["GATE-TENFOLD-03"],
        due: "M3",
        defect_marker: "stopping time",
        truth_marker: "INV-TENFOLD-07",
    },
    TenfoldEntrySpec {
        id: "CX-410",
        slug: "TF-CX-10",
        kind: ControlKind::Mutation,
        plant_id: "N39a-35:futility_on_running_p",
        gates: &["GATE-TENFOLD-03"],
        due: "M3",
        defect_marker: "17.09",
        truth_marker: "25.63",
    },
    TenfoldEntrySpec {
        id: "CX-411",
        slug: "TF-CX-11",
        kind: ControlKind::PlantedInput,
        plant_id: "N39a-07:false_certificate",
        gates: &["GATE-TENFOLD-03"],
        due: "M3",
        defect_marker: "false certificate",
        truth_marker: "disqualifies",
    },
    TenfoldEntrySpec {
        id: "CX-412",
        slug: "TF-CX-12",
        kind: ControlKind::PlantedInput,
        plant_id: "N39b-02:canary_in_transcript",
        gates: &["GATE-TENFOLD-03"],
        due: "M3",
        defect_marker: "canary",
        truth_marker: "voids",
    },
    TenfoldEntrySpec {
        id: "CX-413",
        slug: "TF-CX-13",
        kind: ControlKind::PlantedInput,
        plant_id: "N39a-24:ledger_three_percent_open",
        gates: &["GATE-TENFOLD-03", "GATE-TENFOLD-02"],
        due: "M1",
        defect_marker: "3%",
        truth_marker: "2%",
    },
    TenfoldEntrySpec {
        id: "CX-414",
        slug: "TF-CX-14",
        kind: ControlKind::PlantedInput,
        plant_id: "N39a-18:freeze_after_open",
        gates: &["GATE-TENFOLD-03", "GATE-TENFOLD-04"],
        due: "M3",
        defect_marker: "after suite opening",
        truth_marker: "INV-TENFOLD-03",
    },
    TenfoldEntrySpec {
        id: "CX-415",
        slug: "TF-CX-15",
        kind: ControlKind::PlantedInput,
        plant_id: "N39a-08:judge_in_tuning_logs",
        gates: &["GATE-TENFOLD-03", "GATE-TENFOLD-05"],
        due: "M3",
        defect_marker: "tuning log",
        truth_marker: "disqualifies",
    },
    TenfoldEntrySpec {
        id: "CX-416",
        slug: "TF-CX-16",
        kind: ControlKind::Mutation,
        plant_id: "N39b-35:bootstrap_population_ratio",
        gates: &["GATE-TENFOLD-10"],
        due: "M3",
        defect_marker: "78.6%",
        truth_marker: "0%",
    },
    TenfoldEntrySpec {
        id: "CX-417",
        slug: "TF-CX-17",
        kind: ControlKind::Mutation,
        plant_id: "N39b-35:rate_as_time_ratio",
        gates: &["GATE-TENFOLD-10"],
        due: "M3",
        defect_marker: "9.677",
        truth_marker: "10.081",
    },
    TenfoldEntrySpec {
        id: "CX-418",
        slug: "TF-CX-18",
        kind: ControlKind::PlantedInput,
        plant_id: "N39b-34:missions_as_units",
        gates: &["GATE-TENFOLD-10", "GATE-TENFOLD-12"],
        due: "M3",
        defect_marker: "24",
        truth_marker: "1 replicate",
    },
    TenfoldEntrySpec {
        id: "CX-419",
        slug: "TF-CX-19",
        kind: ControlKind::PlantedInput,
        plant_id: "N39b-18:private_kit_input",
        gates: &["GATE-TENFOLD-08"],
        due: "M7",
        defect_marker: "private",
        truth_marker: "refused",
    },
    TenfoldEntrySpec {
        id: "CX-420",
        slug: "TF-CX-20",
        kind: ControlKind::PlantedInput,
        plant_id: "N39b-37:pack_digest_changed",
        gates: &["GATE-TENFOLD-11"],
        due: "M3",
        defect_marker: "digest mismatch",
        truth_marker: "voids",
    },
    TenfoldEntrySpec {
        id: "CX-421",
        slug: "TF-CX-21",
        kind: ControlKind::PlantedInput,
        plant_id: "N39b-41:missed_withdrawal",
        gates: &["GATE-TENFOLD-12"],
        due: "M7",
        defect_marker: "1 missed",
        truth_marker: "required 0",
    },
    TenfoldEntrySpec {
        id: "CX-422",
        slug: "TF-CX-22",
        kind: ControlKind::PlantedInput,
        plant_id: "N39b-45:ablation_above_bound",
        gates: &["GATE-TENFOLD-13"],
        due: "M3",
        defect_marker: "1.6",
        truth_marker: "1.43",
    },
    TenfoldEntrySpec {
        id: "CX-423",
        slug: "TF-CX-23",
        kind: ControlKind::Mutation,
        plant_id: "N39b-43:word_against_declared_only",
        gates: &["GATE-TENFOLD-13", "GATE-TENFOLD-06"],
        due: "M3",
        defect_marker: "F vs B = 12",
        truth_marker: "F vs W = 4",
    },
    TenfoldEntrySpec {
        id: "CX-424",
        slug: "TF-CX-24",
        kind: ControlKind::PlantedInput,
        plant_id: "N39a-18:arm_patched_after_open",
        gates: &["GATE-TENFOLD-03"],
        due: "M3",
        defect_marker: "post-opening patch",
        truth_marker: "voids",
    },
    TenfoldEntrySpec {
        id: "CX-425",
        slug: "TF-CX-25",
        kind: ControlKind::PlantedInput,
        plant_id: "N39bp3-01:pin_moved_in_freeze",
        gates: &["GATE-TENFOLD-07"],
        due: "M7",
        defect_marker: "pin move",
        truth_marker: "tenfold.protocol-breach",
    },
    TenfoldEntrySpec {
        id: "CX-426",
        slug: "TF-CX-26",
        kind: ControlKind::PlantedInput,
        plant_id: "N39a-35:tournament_futility_stop",
        gates: &["GATE-TENFOLD-07"],
        due: "M7",
        defect_marker: "stop-cell",
        truth_marker: "refused",
    },
    TenfoldEntrySpec {
        id: "CX-427",
        slug: "TF-CX-27",
        kind: ControlKind::PlantedInput,
        plant_id: "N39b-08:incumbent_pin_drift",
        gates: &["GATE-TENFOLD-01"],
        due: "M0",
        defect_marker: "pin drift",
        truth_marker: "FROB-REF-862",
    },
];

/// Seven controls explicitly named in §39.17 attached to GATE-TENFOLD-03:
/// TF-CX-11, -12, -13, -14, -07, -09, -15 -> CX-411, -412, -413, -414, -407, -409, -415.
const SEVEN_NAMED_GATE_03: [(&str, &str); 7] = [
    ("CX-411", "TF-CX-11"),
    ("CX-412", "TF-CX-12"),
    ("CX-413", "TF-CX-13"),
    ("CX-414", "TF-CX-14"),
    ("CX-407", "TF-CX-07"),
    ("CX-409", "TF-CX-09"),
    ("CX-415", "TF-CX-15"),
];

fn real_workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("locate workspace root")
}

fn active_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_TENFOLD_CX_ROOT")
        && !ov.is_empty()
    {
        return PathBuf::from(ov);
    }
    real_workspace_root()
}

fn scratch_dir(tag: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n39-cx")
        .join(format!("{tag}-{}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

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
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        ALLOCATIONS_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        "crates/frob-conformance/registry/relations.toml",
        "crates/frob-conformance/registry/certifiers.toml",
        "crates/frob-conformance/registry/safety.toml",
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "crates/frob-conformance/registry/carried_v02.toml",
        "crates/frob-conformance/registry/control_history.ndjson",
        "crates/frob-conformance/registry/control_reviews.toml",
        DERIVATION_PATH,
        IDMAP_PATH,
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
    copy_dir_all(&src.join("docs/pilots"), &dst.join("docs/pilots"));
    copy_dir_all(&src.join("receipts/pilots"), &dst.join("receipts/pilots"));
}

/// Check that reused plan-time entries CX-003 and CX-008, whenever present in a catalogue,
/// list `GATE-TENFOLD-03` in `rule_ids`. Returns `Err("gate-missing: ...")` if missing.
fn check_reused_entries(cxs: &Counterexamples) -> Result<(), String> {
    for id in ["CX-003", "CX-008"] {
        if let Some(row) = cxs.get(id)
            && !row.rule_ids.iter().any(|r| r == "GATE-TENFOLD-03")
        {
            return Err(format!(
                "gate-missing: reused entry `{id}` must list `GATE-TENFOLD-03` in `rule_ids`"
            ));
        }
    }
    Ok(())
}

/// Check that every ten-fold entry's plant `expect` states a defective observation distinct
/// from the truth of its case (rejects a control whose `expect` equals the truth).
fn check_expects_differ_from_truth(cxs: &Counterexamples) -> Result<(), String> {
    // Numeric expected-defect vs truth pairs that must never collapse to equality.
    const NUMERIC_MISMATCH_PAIRS: &[(&str, &str, &str)] = &[
        ("CX-401", "6.23", "2.647"),
        ("CX-402", "7.05", "2.647"),
        ("CX-403", "1.11", "2.206"),
        ("CX-404", "8.617", "2.120"),
        ("CX-405", "N* = 1", "N* = 5"),
        ("CX-406", "9/12", "10/12"),
        ("CX-408", "width 0", "0.117346"),
        ("CX-410", "17.09", "25.63"),
        ("CX-416", "78.6%", "0%"),
        ("CX-417", "9.677", "10.081"),
        ("CX-422", "1.6", "1.43"),
        ("CX-423", "F vs B = 12", "F vs W = 4"),
    ];

    for spec in &TENFOLD_SPECS {
        let Some(row) = cxs.get(spec.id) else {
            return Err(format!("missing ten-fold entry {}", spec.id));
        };
        let [plant] = row.plant.as_slice() else {
            return Err(format!(
                "{} must declare exactly one plant (found {})",
                spec.id,
                row.plant.len()
            ));
        };
        let Some(expect) = plant.expect.as_deref() else {
            return Err(format!("{} plant `{}` missing `expect`", spec.id, plant.id));
        };
        let trimmed = expect.trim();
        if trimmed.is_empty() {
            return Err(format!(
                "{} plant `{}` has empty `expect`",
                spec.id, plant.id
            ));
        }
        if !trimmed.contains(spec.defect_marker) {
            return Err(format!(
                "{} expect-is-truth: `{trimmed}` does not state defective value `{}`",
                spec.id, spec.defect_marker
            ));
        }
        if trimmed == spec.truth_marker {
            return Err(format!(
                "{} expect-is-truth: `expect` equals true value `{}`",
                spec.id, spec.truth_marker
            ));
        }
    }

    for &(id, defect_val, truth_val) in NUMERIC_MISMATCH_PAIRS {
        let row = cxs
            .get(id)
            .ok_or_else(|| format!("missing entry {id} in numeric mismatch check"))?;
        let expect = row.plant[0]
            .expect
            .as_deref()
            .ok_or_else(|| format!("{id} missing expect"))?;
        if defect_val == truth_val {
            return Err(format!("{id}: defect and truth constants coincide"));
        }
        if !expect.contains(defect_val) {
            return Err(format!(
                "{id} expect-is-truth: `{expect}` missing defect value `{defect_val}`"
            ));
        }
    }
    Ok(())
}

/// Exact `n choose k` in `u128` for `n <= 64`.
fn comb_u128(n: u32, k: u32) -> u128 {
    if k > n {
        return 0;
    }
    let k = k.min(n - k);
    let mut acc: u128 = 1;
    for i in 1..=k {
        acc = acc * u128::from(n - k + i) / u128::from(i);
    }
    acc
}

/// Exact numerator of `P(Bin(m, 1/2) >= k) = num / 2^m`.
fn binom_upper_tail_num(m: u32, k: u32) -> u128 {
    (k..=m).map(|j| comb_u128(m, j)).sum()
}

/// Exact critical count `k*` where `P(Bin(m, 1/2) >= k*) <= alpha_num / alpha_den`.
fn exact_binomial_critical(m: u32, alpha_num: u128, alpha_den: u128) -> Option<u32> {
    let denom = 1u128 << m;
    for k in 0..=m {
        let tail_num = binom_upper_tail_num(m, k);
        if tail_num * alpha_den <= alpha_num * denom {
            return Some(k);
        }
    }
    None
}

/// Pure-Rust `erfc(x)` accurate to `< 1e-14` for all `x >= 0` (series for small `x`,
/// Lentz continued fraction for `x >= 2.2`).
fn erfc_f64(x: f64) -> f64 {
    if x < 0.0 {
        return 2.0 - erfc_f64(-x);
    }
    let sqrt_pi = std::f64::consts::PI.sqrt();
    if x < 2.2 {
        // erf(x) = (2/sqrt(pi)) * sum_{n=0..} (-1)^n x^(2n+1) / (n! (2n+1))
        let mut term = x;
        let mut sum = term;
        for n in 1..=80 {
            term *= -x * x / f64::from(n);
            let add = term / f64::from(2 * n + 1);
            sum += add;
            if add.abs() < 1e-17 * sum.abs().max(1.0) {
                break;
            }
        }
        1.0 - (2.0 / sqrt_pi) * sum
    } else {
        // Continued fraction: erfc(x) = exp(-x^2)/(sqrt(pi)*x) * 1/(1 + (1/2)/(x^2 + (2/2)/(1 + ...)))
        // Equivalently: exp(-x^2)/sqrt(pi) * (1 / (x + (1/2)/(x + (2/2)/(x + ...))))
        let mut c = 0.0_f64;
        for n in (1..=60).rev() {
            c = (0.5 * f64::from(n)) / (x + c);
        }
        (-x * x).exp() / (sqrt_pi * (x + c))
    }
}

fn normal_upper_tail(z: f64) -> f64 {
    0.5 * erfc_f64(z / std::f64::consts::SQRT_2)
}

fn normal_critical(m: u32, alpha: f64, continuity: bool) -> Option<u32> {
    let mf = f64::from(m);
    let mu = mf / 2.0;
    let sd = mf.sqrt() / 2.0;
    let shift = if continuity { 0.5 } else { 0.0 };
    for k in 0..=m {
        let z = (f64::from(k) - shift - mu) / sd;
        if normal_upper_tail(z) <= alpha {
            return Some(k);
        }
    }
    None
}

fn validate_tenfold_root(root: &Path) -> Result<(usize, BTreeMap<String, usize>, usize), String> {
    let ledger = AllocationLedger::load(root).map_err(|e| format!("load allocations: {e}"))?;
    if let Err(violations) = validate_provisional_tags(root, &ledger, "M0", &[]) {
        return Err(violations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; "));
    }

    let (cxs, _) = Counterexamples::load(root).map_err(|e| format!("load counterexamples: {e}"))?;
    let mut cx_opts = CxValidationOptions::for_root(root);
    cx_opts.allocations = Some(&ledger);
    validate_cx(&cxs, &cx_opts).map_err(|errs| {
        errs.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ")
    })?;

    let gates = GateRegistry::load(root).map_err(|e| format!("load gates: {e}"))?;
    for spec in &TENFOLD_SPECS {
        let Some(row) = cxs.get(spec.id) else {
            return Err(format!("missing {}", spec.id));
        };
        if row.slug.as_deref() != Some(spec.slug) {
            return Err(format!(
                "{} slug mismatch: expected `{}`, got `{:?}`",
                spec.id, spec.slug, row.slug
            ));
        }
        if row.plant.is_empty() {
            return Err(format!("{} missing plant", spec.id));
        }
        for rid in &row.rule_ids {
            if (rid.starts_with("GATE-") || rid.starts_with("KILL-")) && gates.get(rid).is_none() {
                return Err(format!(
                    "unknown-gate: {} references unknown gate `{rid}`",
                    spec.id
                ));
            }
        }
        for p in &row.plant {
            if let Some(ref pgates) = p.gates {
                for g in pgates {
                    if gates.get(g).is_none() {
                        return Err(format!(
                            "unknown-gate: {} plant `{}` references unknown gate `{g}`",
                            spec.id, p.id
                        ));
                    }
                }
            }
        }
    }

    check_reused_entries(&cxs)?;
    check_expects_differ_from_truth(&cxs)?;

    // Run seeding & join on an isolated scratch copy of `root`.
    let tmp = scratch_dir("e2e-validate-seed");
    copy_registry_tree(root, &tmp);
    let seed1 = seed_tree(&tmp, None).map_err(|e| format!("seed_tree pass 1: {e}"))?;
    let seed2 = seed_tree(&tmp, None).map_err(|e| format!("seed_tree pass 2: {e}"))?;
    if !seed2.is_noop() {
        return Err("second seeding run was not a no-op".to_owned());
    }
    let join = join_tree(&tmp, JoinOptions::default())?;
    if !join.is_ok() {
        return Err(format!("seed_join failed: {:?}", join.findings));
    }

    let (seeded_ctrls, _) =
        Controls::load(&tmp).map_err(|e| format!("load seeded controls: {e}"))?;
    let (seed_map, _) = SeedMap::load(&tmp).map_err(|e| format!("load seed map: {e}"))?;
    let real_ws = real_workspace_root();
    let ctrl_findings = validate_controls(&seeded_ctrls, None, &gates, &real_ws);
    if !ctrl_findings.is_empty() {
        return Err(format!(
            "seeded controls validation failed: {ctrl_findings:?}"
        ));
    }

    let mut per_gate: BTreeMap<String, usize> = TENFOLD_GATES
        .iter()
        .map(|g| ((*g).to_owned(), 0usize))
        .collect();
    let mut tenfold_seeded = 0usize;
    let mut stale_count = 0usize;
    let runner_cfg = ControlRunnerConfig::new(real_ws, Milestone::M0);

    for spec in &TENFOLD_SPECS {
        let matched = controls_of(seeded_ctrls.all(), &seed_map, spec.id);
        if matched.len() != 1 {
            return Err(format!(
                "{} expected 1 seeded control, found {}",
                spec.id,
                matched.len()
            ));
        }
        let ctrl = matched[0];
        tenfold_seeded += 1;
        for g in &ctrl.gate {
            if let Some(cnt) = per_gate.get_mut(g) {
                *cnt += 1;
            }
        }
        if let Some(first_gate) = ctrl.gate.first()
            && matches!(
                evaluate_control_default(ctrl, first_gate, &runner_cfg),
                ControlEval::Stale { .. }
            )
        {
            stale_count += 1;
        }
    }

    let (findings_file, _) = SeedFindings::load(&tmp).map_err(|e| format!("load findings: {e}"))?;
    for spec in &TENFOLD_SPECS {
        if findings_file.findings.iter().any(|f| f.entry == spec.id) {
            return Err(format!("{} appeared in seed_findings.toml", spec.id));
        }
    }
    for g in TENFOLD_GATES {
        if per_gate.get(g).copied().unwrap_or(0) == 0 {
            return Err(format!("gate `{g}` has empty control list after seeding"));
        }
    }

    let _ = seed1;
    Ok((tenfold_seeded, per_gate, stale_count))
}

// ============================================================================
// 1. Named unit tests (`N39-CX` test plan)
// ============================================================================

#[test]
fn entries_load() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load live counterexamples.toml");
    let ledger = AllocationLedger::load(&ws).expect("load live allocations.toml");
    let mut opts = CxValidationOptions::for_root(&ws);
    opts.allocations = Some(&ledger);
    let report = validate_cx(&cxs, &opts).expect("live counterexamples.toml validates cleanly");
    assert!(report.appended_count >= 27);

    // Lookup all 27 entries by issued CX number AND by lasting tag in `slug`, in table order.
    let mut by_slug: BTreeMap<&str, &Counterexample> = BTreeMap::new();
    for row in cxs.all() {
        if let Some(ref s) = row.slug {
            by_slug.insert(s.as_str(), row);
        }
    }

    for spec in &TENFOLD_SPECS {
        let row = cxs
            .get(spec.id)
            .unwrap_or_else(|| panic!("missing {}", spec.id));
        let by_tag = by_slug
            .get(spec.slug)
            .copied()
            .unwrap_or_else(|| panic!("missing slug {}", spec.slug));
        assert_eq!(row.id, by_tag.id);
        assert_eq!(row.slug.as_deref(), Some(spec.slug));
        assert!(row.numeric, "{} numeric must be true", spec.id);
        assert_eq!(row.plan_case, PlanCase::Numbers, "{} plan_case", spec.id);
        assert!(
            row.case_supplied_by.is_empty(),
            "{} case_supplied_by",
            spec.id
        );
        assert!(row.same_as.is_empty(), "{} same_as", spec.id);
        assert_eq!(row.label, "DESIGN", "{} label", spec.id);
        assert_eq!(row.control_kind, spec.kind, "{} control_kind", spec.id);
        assert_eq!(row.due.as_deref(), Some(spec.due), "{} due", spec.id);
        assert_eq!(row.plant.len(), 1, "{} single plant", spec.id);
        assert_eq!(row.plant[0].id, spec.plant_id, "{} plant.id", spec.id);
        for &g in spec.gates {
            assert!(
                row.rule_ids.iter().any(|r| r == g),
                "{} rule_ids missing gate {g}",
                spec.id
            );
        }
    }

    // Committed printout docs/registers/COUNTEREXAMPLES.md matches catalogue::print byte-for-byte.
    let raw = fs::read(ws.join(COUNTEREXAMPLES_PATH)).expect("read counterexamples.toml");
    let rendered = catalogue::print(&raw).expect("catalogue::print");
    let committed = fs::read_to_string(ws.join(catalogue::COUNTEREXAMPLES_PRINTOUT_PATH))
        .expect("read docs/registers/COUNTEREXAMPLES.md");
    assert_eq!(
        committed, rendered,
        "docs/registers/COUNTEREXAMPLES.md must match catalogue::print byte-for-byte"
    );

    // Pre-issue tag lookup also works in a scratch copy before numbers are mapped.
    let raw_pre = serialize_counterexamples_file(cxs.all());
    let reparsed =
        Counterexamples::parse_str(&raw_pre, COUNTEREXAMPLES_PATH).expect("round-trip parse");
    assert_eq!(reparsed.all().len(), cxs.all().len());
}

#[test]
fn block_request_of_27() {
    let ws = real_workspace_root();
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    let report = validate_ledger(&ledger, ALLOCATIONS_PATH).expect("validate allocations.toml");

    let n39_blocks: Vec<_> = report
        .cx_blocks
        .iter()
        .filter(|b| b.owner == TENFOLD_BLOCK_OWNER)
        .collect();
    assert_eq!(n39_blocks.len(), 1, "expected exactly one N39-CX block");
    let blk = n39_blocks[0];
    assert_eq!(blk.registry, RegistryKind::Cx);
    assert_eq!(blk.first, 401);
    assert_eq!(blk.last, 427);
    assert_eq!(blk.count, 27);
    assert_eq!(blk.section, TENFOLD_BLOCK_SECTION);
    assert_eq!(blk.status, BlockStatus::Filled);

    let raw_blk = ledger
        .blocks
        .iter()
        .find(|b| b.owner == TENFOLD_BLOCK_OWNER)
        .expect("raw N39-CX block");
    assert_eq!(raw_blk.milestone.as_deref(), Some("M0"));
    assert_eq!(raw_blk.tags.len(), 27);
    for (idx, spec) in TENFOLD_SPECS.iter().enumerate() {
        assert_eq!(raw_blk.tags[idx], spec.slug);
    }

    // Also prove issuing a fresh pending 27-number N39-CX request on a scratch ledger assigns
    // 401..=427 in exact table order and is idempotent on the second run.
    let pending_tags: Vec<String> = TENFOLD_SPECS
        .iter()
        .map(|s| format!("\"{}\"", s.slug))
        .collect();
    let scratch_toml = format!(
        "schema = \"frob.gauntlet.alloc/1\"\n\n\
         [[block]]\nregistry = \"ka\"\nfirst = 836\nlast = 849\nowner = \"N38-KA\"\n\
         section = \"§38.17, §38.18\"\ncount = 14\nstatus = \"reserved\"\n\n\
         [[block]]\nregistry = \"cx\"\nfirst = 385\nlast = 400\nowner = \"N38-CX\"\n\
         section = \"§38.17, §38.18\"\ncount = 16\nstatus = \"reserved\"\n\n\
         [[block]]\nregistry = \"cx\"\nowner = \"N39-CX\"\n\
         section = \"{TENFOLD_BLOCK_SECTION}\"\ncount = 27\nstatus = \"reserved\"\n\
         milestone = \"M0\"\ntags = [{}]\n",
        pending_tags.join(", ")
    );
    let mut scratch_ledger =
        AllocationLedger::parse_str(&scratch_toml, ALLOCATIONS_PATH).expect("parse scratch");
    let rep1 = issue_pending(&mut scratch_ledger, ALLOCATIONS_PATH).expect("issue 27");
    assert_eq!(rep1.newly_issued.len(), 1);
    assert_eq!(rep1.newly_issued[0].first, 401);
    assert_eq!(rep1.newly_issued[0].last, 427);
    assert_eq!(rep1.tag_table.len(), 27);
    assert_eq!(rep1.tag_table[0].tag, "TF-CX-01");
    assert_eq!(rep1.tag_table[0].id, "CX-401");
    assert_eq!(rep1.tag_table[26].tag, "TF-CX-27");
    assert_eq!(rep1.tag_table[26].id, "CX-427");

    let snap = scratch_ledger.to_canonical_toml();
    let rep2 = issue_pending(&mut scratch_ledger, ALLOCATIONS_PATH).expect("second issue");
    assert!(rep2.newly_issued.is_empty());
    assert_eq!(scratch_ledger.to_canonical_toml(), snap);
}

#[test]
fn each_gate_has_control() {
    let ws = real_workspace_root();
    let tmp = scratch_dir("each-gate");
    copy_registry_tree(&ws, &tmp);

    let out1 = seed_tree(&tmp, None).expect("first seeding pass must succeed");
    assert!(
        out1.validation.is_ok(),
        "seeded counterexample validation must succeed: {:?}",
        out1.validation.errors
    );
    let ctrl_after_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls");
    let map_after_1 = fs::read(tmp.join(SEED_MAP_PATH)).expect("read seeded map");

    // Second seeding run is a strict byte-for-byte no-op.
    let out2 = seed_tree(&tmp, None).expect("second seeding pass must succeed");
    assert!(out2.is_noop(), "second seeding run must be a no-op");
    assert_eq!(
        fs::read(tmp.join(CONTROLS_PATH)).expect("re-read controls"),
        ctrl_after_1
    );
    assert_eq!(
        fs::read(tmp.join(SEED_MAP_PATH)).expect("re-read seed_map"),
        map_after_1
    );

    // PO-GAUNT-03 join passes with zero errors and no N39-CX entry in seed_findings.toml.
    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree must run");
    assert!(join.is_ok(), "join findings: {:?}", join.findings);
    let (findings, _) = SeedFindings::load(&tmp).expect("load seed_findings.toml");
    for spec in &TENFOLD_SPECS {
        assert!(
            !findings.findings.iter().any(|f| f.entry == spec.id),
            "{} must not appear in seed_findings.toml",
            spec.id
        );
    }

    // All thirteen GATE-TENFOLD-01..13 gates have non-empty seeded control lists matching table.
    let (ctrls, _) = Controls::load(&tmp).expect("load seeded controls");
    let gates = GateRegistry::load(&tmp).expect("load gates");
    let (seed_map, _) = SeedMap::load(&tmp).expect("load seed map");
    let ctrl_findings = validate_controls(&ctrls, None, &gates, &ws);
    assert!(
        ctrl_findings.is_empty(),
        "seeded controls must pass BD-025 validation: {ctrl_findings:?}"
    );

    let mut by_gate: BTreeMap<&str, Vec<&str>> =
        TENFOLD_GATES.iter().map(|&g| (g, Vec::new())).collect();
    for spec in &TENFOLD_SPECS {
        let matched = controls_of(ctrls.all(), &seed_map, spec.id);
        assert_eq!(
            matched.len(),
            1,
            "{} must seed exactly one control",
            spec.id
        );
        let ctrl = matched[0];
        let mut expected_gates: Vec<&str> = spec.gates.to_vec();
        expected_gates.sort_unstable();
        let mut actual_gates: Vec<&str> = ctrl.gate.iter().map(String::as_str).collect();
        actual_gates.sort_unstable();
        assert_eq!(actual_gates, expected_gates, "{} seeded gates", spec.id);
        for &g in &actual_gates {
            if let Some(list) = by_gate.get_mut(g) {
                list.push(spec.id);
            }
        }
    }

    for &g in &TENFOLD_GATES {
        let list = by_gate.get(g).expect("gate entry");
        assert!(
            !list.is_empty(),
            "{g} must have at least one seeded control"
        );
    }
    assert!(by_gate["GATE-TENFOLD-01"].contains(&"CX-427"));
    assert!(by_gate["GATE-TENFOLD-02"].contains(&"CX-413"));
    assert!(by_gate["GATE-TENFOLD-07"].contains(&"CX-425"));
    assert!(by_gate["GATE-TENFOLD-07"].contains(&"CX-426"));

    // Controls whose planting bead has not landed yet report `Stale` cleanly without failing.
    let cfg = ControlRunnerConfig::new(ws, Milestone::M0);
    let c427 = controls_of(ctrls.all(), &seed_map, "CX-427")[0];
    let eval = evaluate_control_default(c427, "GATE-TENFOLD-01", &cfg);
    assert!(
        matches!(eval, ControlEval::Stale { .. }),
        "unlanded planting bead N39b-08 must report Stale, got {eval:?}"
    );
}

#[test]
fn seven_named_controls_on_gate_03() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    for (id, slug) in SEVEN_NAMED_GATE_03 {
        let row = cxs.get(id).unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(row.slug.as_deref(), Some(slug));
        assert!(
            row.rule_ids.iter().any(|r| r == "GATE-TENFOLD-03"),
            "{id} ({slug}) must list GATE-TENFOLD-03 in rule_ids"
        );
    }

    // Confirm all seven are attached to GATE-TENFOLD-03 after seeding too.
    let tmp = scratch_dir("seven-gate-03");
    copy_registry_tree(&ws, &tmp);
    seed_tree(&tmp, None).expect("seed scratch");
    let (ctrls, _) = Controls::load(&tmp).expect("load seeded controls");
    let (seed_map, _) = SeedMap::load(&tmp).expect("load seed map");
    for (id, slug) in SEVEN_NAMED_GATE_03 {
        let [ctrl] = controls_of(ctrls.all(), &seed_map, id)[..] else {
            panic!("missing seeded control for {id} ({slug})");
        };
        assert!(
            ctrl.gate.iter().any(|g| g == "GATE-TENFOLD-03"),
            "seeded control {} ({id}/{slug}) must attach to GATE-TENFOLD-03",
            ctrl.id
        );
    }
}

#[test]
fn planting_beads_live() {
    let ws = real_workspace_root();
    let idmap = fs::read_to_string(ws.join(IDMAP_PATH)).expect("read idmap.json");
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    for spec in &TENFOLD_SPECS {
        let row = cxs.get(spec.id).expect("tenfold entry present");
        let [plant] = row.plant.as_slice() else {
            panic!("{} must have one plant", spec.id);
        };
        let (bead, suffix) = plant
            .id
            .split_once(':')
            .unwrap_or_else(|| panic!("{} plant `{}` missing `:`", spec.id, plant.id));
        assert!(!suffix.is_empty(), "{} plant suffix non-empty", spec.id);
        let key = format!("\"{bead}\":");
        assert!(
            idmap.lines().any(|line| line.trim().starts_with(&key)),
            "{} planting bead `{bead}` must exist in {IDMAP_PATH}",
            spec.id
        );
    }
}

#[test]
fn expect_differs_from_truth() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    check_expects_differ_from_truth(&cxs)
        .expect("every N39-CX expect must differ from the true value of its case");

    // Verify derivation file exists and records all 27 issued numbers and exact key figures.
    let deriv = fs::read_to_string(ws.join(DERIVATION_PATH))
        .expect("read docs/derivations/tenfold/tf-cx.md");
    for spec in &TENFOLD_SPECS {
        assert!(
            deriv.contains(spec.id),
            "{DERIVATION_PATH} must document {}",
            spec.id
        );
    }
    for token in [
        "6.23", "7.05", "2.647", "1.11", "2.206", "8.617", "2.120", "0.117346", "0.1174", "17.09",
        "25.63", "78.6%", "9.677", "10.081", "1.6", "1.43",
    ] {
        assert!(
            deriv.contains(token),
            "{DERIVATION_PATH} must document derived figure `{token}`"
        );
    }

    // Arithmetic checks on the derivation numbers themselves:
    let mean_ratios: f64 = (6.0 + 7.0 + 48.0 / 7.0 + 54.0 / 7.0 + 13.0 / 16.0 + 9.0) / 6.0;
    assert!((mean_ratios - 6.2306547619).abs() < 1e-6);
    assert!((mean_ratios - 2.647).abs() > 3.0);

    let drop_censored: f64 = 42_300.0 / 6_000.0;
    assert!((drop_censored - 7.05).abs() < 1e-12);
    assert!((drop_censored - 2.647).abs() > 4.0);

    let own_ceil: f64 = 1.0 / (1.0 - 0.10);
    let rival_ceil: f64 = 1.0 / (1.0 - 0.5467);
    assert!((own_ceil - 1.1111111).abs() < 1e-5);
    assert!((rival_ceil - 2.2060446).abs() < 1e-4);
    assert!((rival_ceil - own_ceil).abs() > 1.0);

    let zero_bound: f64 = 1.0 - 0.05_f64.powf(1.0 / 24.0);
    assert!((zero_bound - 0.117346).abs() < 1e-6);
    assert!(zero_bound > 0.0);

    let e7: f64 = 1.5_f64.powi(7);
    let e8: f64 = 1.5_f64.powi(8);
    assert!((e7 - 17.0859375).abs() < 1e-9 && e7 < 20.0);
    assert!((e8 - 25.62890625).abs() < 1e-9 && e8 >= 20.0);

    let ablation_bound: f64 = 1.0 / 0.7;
    assert!((ablation_bound - 1.4285714).abs() < 1e-5 && 1.6 > ablation_bound);

    // Negative control: a record whose `expect` equals the truth (CX-401 at 2.647) is rejected.
    let mut rows = cxs.all().to_vec();
    let r401 = rows
        .iter_mut()
        .find(|r| r.id == "CX-401")
        .expect("CX-401 present");
    r401.plant[0].expect = Some("2.647".to_owned());
    let mutated_toml = serialize_counterexamples_file(&rows);
    let mutated =
        Counterexamples::parse_str(&mutated_toml, COUNTEREXAMPLES_PATH).expect("parse mutated");
    let err = check_expects_differ_from_truth(&mutated)
        .expect_err("record whose expect equals truth 2.647 must be rejected");
    assert!(
        err.contains("CX-401") && err.contains("expect-is-truth"),
        "{err}"
    );
}

#[test]
fn normal_tail_rows() {
    let ms: [u32; 8] = [4, 5, 6, 8, 12, 16, 24, 32];

    // Check exact rational binomial tails for the specific rows cited in N39-CX.
    assert_eq!(binom_upper_tail_num(4, 4), 1); // 1/16 = 0.0625
    assert_eq!(binom_upper_tail_num(6, 6), 1); // 1/64 = 0.015625
    assert_eq!(binom_upper_tail_num(12, 9), 299); // 299/4096 = 0.072998
    assert_eq!(binom_upper_tail_num(12, 10), 79); // 79/4096 = 0.019287
    assert_eq!(binom_upper_tail_num(12, 11), 13); // 13/4096 = 0.003174
    assert_eq!(binom_upper_tail_num(32, 21), 236_618_693); // 0.055092
    assert_eq!(binom_upper_tail_num(32, 22), 107_594_213); // 0.025051

    // Verify specific normal tails cited in N39-CX (accurate to 4 decimal places).
    let t_4_4 = normal_upper_tail((4.0 - 2.0) / 1.0);
    assert!((t_4_4 - 0.02275).abs() < 1e-4, "4/4 normal tail = {t_4_4}");
    let t_12_9 = normal_upper_tail((9.0 - 6.0) / (12.0_f64.sqrt() / 2.0));
    assert!(
        (t_12_9 - 0.04163).abs() < 1e-4,
        "9/12 normal tail = {t_12_9}"
    );
    let t_32_21 = normal_upper_tail((21.0 - 16.0) / (32.0_f64.sqrt() / 2.0));
    assert!(
        (t_32_21 - 0.03855).abs() < 1e-4,
        "21/32 normal tail = {t_32_21}"
    );
    let t_6_6 = normal_upper_tail((6.0 - 3.0) / (6.0_f64.sqrt() / 2.0));
    assert!((t_6_6 - 0.00715).abs() < 1e-4, "6/6 normal tail = {t_6_6}");

    // At alpha = 0.05 = 1/20:
    let mut diffs_005_uncorr = Vec::new();
    let mut diffs_005_corr = Vec::new();
    for m in ms {
        let exact = exact_binomial_critical(m, 1, 20);
        let uncorr = normal_critical(m, 0.05, false);
        let corr = normal_critical(m, 0.05, true);
        if uncorr != exact {
            diffs_005_uncorr.push(m);
        }
        if corr != exact {
            diffs_005_corr.push(m);
        }
    }
    assert_eq!(
        diffs_005_uncorr,
        vec![4, 12, 32],
        "uncorrected normal must differ at alpha=0.05 on exactly m=4, 12, 32"
    );
    assert!(
        diffs_005_corr.is_empty(),
        "continuity-corrected normal must differ on none at alpha=0.05 (got {diffs_005_corr:?})"
    );
    assert_eq!(exact_binomial_critical(4, 1, 20), None);
    assert_eq!(normal_critical(4, 0.05, false), Some(4));
    assert_eq!(exact_binomial_critical(12, 1, 20), Some(10));
    assert_eq!(normal_critical(12, 0.05, false), Some(9));
    assert_eq!(exact_binomial_critical(32, 1, 20), Some(22));
    assert_eq!(normal_critical(32, 0.05, false), Some(21));

    // At alpha = 0.0125 = 1/80 (first Holm step with four cells):
    let mut diffs_00125_uncorr = Vec::new();
    for m in ms {
        let exact = exact_binomial_critical(m, 1, 80);
        let uncorr = normal_critical(m, 0.0125, false);
        if uncorr != exact {
            diffs_00125_uncorr.push(m);
        }
    }
    assert_eq!(
        diffs_00125_uncorr,
        vec![6, 12],
        "uncorrected normal must differ at alpha=0.0125 on exactly m=6, 12"
    );
    assert_eq!(exact_binomial_critical(6, 1, 80), None);
    assert_eq!(normal_critical(6, 0.0125, false), Some(6));
    assert_eq!(exact_binomial_critical(12, 1, 80), Some(11));
    assert_eq!(normal_critical(12, 0.0125, false), Some(10));
}

#[test]
fn reused_entries_reported() {
    let ok_toml = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-003"
shortcut = "Declare ten-fold when the point estimate is at least 10 on every brief"
case = "Confirmed a true ratio of 10 in at most 18% of simulated campaigns"
numeric = true
plan_case = "numbers"
rule = "Pooled ten-fold rule and pre-analysis"
rule_ids = ["GATE-TENFOLD-03"]
defined_in = "§2"
label = "DESIGN"
control_kind = "mutation"
plant = "N00-CX:point_estimate_per_brief"

[[cx]]
id = "CX-008"
shortcut = "Report speed on the missions that finished"
case = "With q = 12% unfinished, R <= 1/q = 25/3"
numeric = true
plan_case = "numbers"
rule = "Restricted mean time"
rule_ids = ["GATE-TENFOLD-03"]
defined_in = "§2"
label = "DESIGN"
control_kind = "mutation"
plant = "N00-CX:finished_only_speed"
"#;
    let ok_cxs = Counterexamples::parse_str(ok_toml, "scratch-reused.toml").expect("parse ok");
    check_reused_entries(&ok_cxs)
        .expect("CX-003 and CX-008 carrying GATE-TENFOLD-03 must report nothing");

    // Remove GATE-TENFOLD-03 from CX-008 -> must fail with `gate-missing` naming CX-008.
    let mut rows = ok_cxs.all().to_vec();
    let cx008 = rows
        .iter_mut()
        .find(|r| r.id == "CX-008")
        .expect("CX-008 present");
    cx008.rule_ids = vec!["GATE-GAUNT-01".to_owned()];
    let bad_raw = serialize_counterexamples_file(&rows);
    let bad_cxs = Counterexamples::parse_str(&bad_raw, "scratch-reused-bad.toml").expect("parse");
    let err =
        check_reused_entries(&bad_cxs).expect_err("removing GATE-TENFOLD-03 from CX-008 must fail");
    assert!(
        err.contains("gate-missing") && err.contains("CX-008"),
        "expected gate-missing naming CX-008, got: {err}"
    );
}

#[test]
fn tag_past_due_fails() {
    let ws = real_workspace_root();
    let ledger = AllocationLedger::load(&ws).expect("load live allocations.toml");

    // Live workspace at M0 must have zero provisional-tag-past-due violations.
    let live_res = validate_provisional_tags(&ws, &ledger, "M0", &[]);
    assert!(
        live_res.is_ok(),
        "live workspace must pass provisional tag check at M0: {live_res:?}"
    );

    // Scratch copy at M0 with a provisional tag left as an identifier in counterexamples.toml
    // must fail with `provisional-tag-past-due`.
    let tmp = scratch_dir("tag-past-due");
    copy_registry_tree(&ws, &tmp);
    let cx_path = tmp.join(COUNTEREXAMPLES_PATH);
    let raw = fs::read_to_string(&cx_path).expect("read scratch counterexamples.toml");
    let planted = raw.replacen("id = \"CX-401\"", "id = \"TF-CX-01\"", 1);
    assert_ne!(raw, planted);
    fs::write(&cx_path, planted).expect("write planted counterexamples.toml");

    let scratch_ledger = AllocationLedger::load(&tmp).expect("load scratch allocations");
    let violations = validate_provisional_tags(&tmp, &scratch_ledger, "M0", &[])
        .expect_err("provisional tag TF-CX-01 left as id at M0 must fail");
    assert!(
        violations
            .iter()
            .any(|v| v.reason == HarnessReason::ProvisionalTagPastDue && v.tag == "TF-CX-01"),
        "expected provisional-tag-past-due for TF-CX-01, got: {violations:?}"
    );
}

// ============================================================================
// 2. Ignored E2E driver invoked by scripts/e2e/registry_n39_cx.sh
// ============================================================================

#[test]
#[ignore = "E2E driver invoked by scripts/e2e/registry_n39_cx.sh"]
#[allow(clippy::print_stdout)]
fn tenfold_cx_e2e_check() {
    let root = active_root();
    let (seeded, per_gate, stale) =
        validate_tenfold_root(&root).unwrap_or_else(|e| panic!("N39-CX validation failed: {e}"));

    let mut gate_pairs = Vec::new();
    for g in TENFOLD_GATES {
        let count = per_gate.get(g).copied().unwrap_or(0);
        println!("TENFOLD_GATE gate={g} controls={count}");
        gate_pairs.push(format!("{g}={count}"));
    }
    let unique_gates: BTreeSet<&str> = TENFOLD_GATES.iter().copied().collect();
    assert_eq!(unique_gates.len(), 13);
    println!(
        "TENFOLD_SUMMARY entries=27 controls_seeded={seeded} stale={stale} gates_covered=13 {}",
        gate_pairs.join(" ")
    );
}

#[test]
fn cx_427_incumbent_pin_drift_control_bound() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let row = cxs.get("CX-427").expect("CX-427 present");
    assert_eq!(row.due.as_deref(), Some("M0"));
    assert!(row.rule_ids.iter().any(|r| r == "GATE-TENFOLD-01"));
    assert!(row.rule_ids.iter().any(|r| r == "FROB-REF-862"));
    let [plant] = row.plant.as_slice() else {
        panic!("CX-427 must declare exactly one plant");
    };
    assert_eq!(plant.id, "N39b-08:incumbent_pin_drift");
    assert!(
        plant
            .removed_check
            .as_deref()
            .is_some_and(|s| !s.is_empty())
    );

    let tmp = scratch_dir("cx-427-bound");
    copy_registry_tree(&ws, &tmp);
    seed_tree(&tmp, None).expect("seed scratch tree");
    let (ctrls, _) = Controls::load(&tmp).expect("load seeded controls");
    let (seed_map, _) = SeedMap::load(&tmp).expect("load seed map");
    let c427 = controls_of(ctrls.all(), &seed_map, "CX-427")[0];
    assert!(c427.gate.iter().any(|g| g == "GATE-TENFOLD-01"));
    let cfg = ControlRunnerConfig::new(ws, Milestone::M0);
    let eval = evaluate_control_default(c427, "GATE-TENFOLD-01", &cfg);
    assert!(
        matches!(eval, ControlEval::Stale { .. }),
        "unlanded N39b-08 plant must evaluate Stale, got {eval:?}"
    );
}

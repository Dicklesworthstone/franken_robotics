#![deny(unsafe_code)]

//! Performance counterexample registry (`N36-CX`, Appendix N.33, §36.2–§36.13, §38.11,
//! §39.8; `ADR-PERF-02`, `ADR-PERF-05`, `INV-PERF-01`; `GATE-SPARK-19`, `GATE-SPARK-20`,
//! `GATE-SPARK-21`, `GATE-SPARK-22`, `GATE-TENFOLD-09`, `GATE-FID-07`, `KILL-SHARD`,
//! `FROB-REF-866`).
//!
//! Holds the compiled-in table of executable tests, owners, tiers, and due milestones
//! keyed by `CX-374..=CX-383` (no private `registry/counterexamples/perf.toml` exists).
//! Operates strictly on the real workspace registries, real `frob-core::perf::units`,
//! real `frob-conformance::perf::coverage`, real `frob-conformance::thesis::calc`, and
//! isolated scratch copies (zero mocks, zero `unsafe`, D0 deterministic, never deletes
//! files per `AGENTS.md` Rule 6).
//!
//! Named unit tests (`N36-CX` test plan):
//! - `rows_374_to_383_present`
//! - `every_entry_has_plant_and_gate`
//! - `every_row_has_test_owner_and_due`
//! - `named_tests_exist`
//! - `not_yet_listed_until_due`
//! - `schema_fields_only`
//! - `gates_resolve`
//! - `numbers_reproduce`
//! - `planted_variants_are_rejected`
//! - `argument_guards`

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{ALLOCATIONS_PATH, AllocationLedger, BlockStatus};
use frob_conformance::catalogue;
use frob_conformance::controls::{CONTROLS_PATH, load_and_validate};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_FINDINGS_PATH, SEED_MAP_PATH, SeedFindings, join_tree, seed_tree,
    serialize_counterexamples_file, validate as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::perf::coverage::{
    CoverageRecord, DeviceRate, FINDING_COVERAGE_CLAIM_EXCEEDS_CAPACITY,
    FULL_REFEREE_COVERAGE_CLAIM_FIXTURE, check_claim, format_decimal as cov_format_decimal,
    format_percent as cov_format_percent, parse_exact_rational, parse_positive_rational,
    shadow_share_cpu, share as referee_share,
};
use frob_conformance::reasons::HarnessReason;
use frob_conformance::thesis::calc::{
    CODE_CLAIM_EXCEEDS_CEILING, CODE_COMPOSE_REMOVED_WORK, Lever, Speedup, check_speed_claim,
    compose, format_decimal_rounded, q_int, q_ratio, residual_ceiling, step_share_ceiling,
};
use frob_core::id::hash_blob;
use frob_core::perf::units::{Decimation, ExactRational};
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, Counterexample, Counterexamples, KNOWN_ANSWERS_PATH,
    PlanCase,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const IDMAP_PATH: &str = "planning/fable/beads/integration/load_state/main/idmap.json";
const PERF_CX_IDS: [&str; 10] = [
    "CX-374", "CX-375", "CX-376", "CX-377", "CX-378", "CX-379", "CX-380", "CX-381", "CX-382",
    "CX-383",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PerfTestSpec {
    name: &'static str,
    fn_stem: &'static str,
    owner: &'static str,
    tier: &'static str,
    due: &'static str,
    owner_landed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PerfCxRow {
    id: &'static str,
    plant_id: &'static str,
    kind: ControlKind,
    gates: &'static [&'static str],
    kill_gates: &'static [&'static str],
    due: &'static str,
    tests: &'static [PerfTestSpec],
}

/// Compiled-in performance counterexample execution table (`N36-CX`).
/// No private `registry/counterexamples/perf.toml` exists; `counterexamples.toml` holds
/// the catalogue schema rows and this table attaches `test`, `owner`, `tier`, and `due`.
const PERF_CX_TABLE: &[PerfCxRow] = &[
    PerfCxRow {
        id: "CX-374",
        plant_id: "N36-03:units-without-decimation",
        kind: ControlKind::Mutation,
        gates: &["GATE-SPARK-19"],
        kill_gates: &[],
        due: "M0",
        tests: &[
            PerfTestSpec {
                name: "perf::units::ordering_known_answer",
                fn_stem: "ordering_known_answer",
                owner: "N36-03",
                tier: "G0",
                due: "M0",
                owner_landed: true,
            },
            PerfTestSpec {
                name: "perf::units::native_world_steps_not_comparable",
                fn_stem: "native_world_steps_not_comparable",
                owner: "N36-03",
                tier: "G0",
                due: "M0",
                owner_landed: true,
            },
        ],
    },
    PerfCxRow {
        id: "CX-375",
        plant_id: "N36-05:phase-ceiling-below-goal",
        kind: ControlKind::PlantedInput,
        gates: &["GATE-TENFOLD-09"],
        kill_gates: &[],
        due: "M0",
        tests: &[
            PerfTestSpec {
                name: "perf::amdahl::no_single_phase_reaches_ten",
                fn_stem: "no_single_phase_reaches_ten",
                owner: "N36-04",
                tier: "G0",
                due: "M0",
                owner_landed: false,
            },
            PerfTestSpec {
                name: "perf::amdahl::nested_shares_do_not_multiply",
                fn_stem: "nested_shares_do_not_multiply",
                owner: "N36-04",
                tier: "G0",
                due: "M0",
                owner_landed: false,
            },
            PerfTestSpec {
                name: "perf::bound::planted_inputs_are_refused",
                fn_stem: "planted_inputs_are_refused",
                owner: "N36-05",
                tier: "G0",
                due: "M0",
                owner_landed: false,
            },
        ],
    },
    PerfCxRow {
        id: "CX-376",
        plant_id: "N36-05:pruning-times-speedup",
        kind: ControlKind::Mutation,
        gates: &["GATE-TENFOLD-09"],
        kill_gates: &[],
        due: "M0",
        tests: &[PerfTestSpec {
            name: "perf::bound::pruning_composition_flagged",
            fn_stem: "pruning_composition_flagged",
            owner: "N36-05",
            tier: "G0",
            due: "M0",
            owner_landed: false,
        }],
    },
    PerfCxRow {
        id: "CX-377",
        plant_id: "N36-05:family-batch-no-switch-cost",
        kind: ControlKind::PlantedInput,
        gates: &["GATE-TENFOLD-09", "GATE-SPARK-21"],
        kill_gates: &[],
        due: "M0",
        tests: &[
            PerfTestSpec {
                name: "perf::bound::family_batch_switch_1s",
                fn_stem: "family_batch_switch_1s",
                owner: "N36-05",
                tier: "G0",
                due: "M0",
                owner_landed: false,
            },
            PerfTestSpec {
                name: "perf::bound::family_batch_switch_0_1s",
                fn_stem: "family_batch_switch_0_1s",
                owner: "N36-05",
                tier: "G0",
                due: "M0",
                owner_landed: false,
            },
            PerfTestSpec {
                name: "perf::bound::planted_inputs_are_refused",
                fn_stem: "planted_inputs_are_refused",
                owner: "N36-05",
                tier: "G0",
                due: "M0",
                owner_landed: false,
            },
        ],
    },
    PerfCxRow {
        id: "CX-378",
        plant_id: "N36-05:ceiling-recorded-after",
        kind: ControlKind::Mutation,
        gates: &["GATE-TENFOLD-09"],
        kill_gates: &[],
        due: "M0",
        tests: &[
            PerfTestSpec {
                name: "perf::bound::recorded_pilot_ceiling",
                fn_stem: "recorded_pilot_ceiling",
                owner: "N36-05",
                tier: "G0",
                due: "M0",
                owner_landed: false,
            },
            PerfTestSpec {
                name: "perf::bound::late_record_rejected",
                fn_stem: "late_record_rejected",
                owner: "N36-05",
                tier: "G0",
                due: "M0",
                owner_landed: false,
            },
        ],
    },
    PerfCxRow {
        id: "CX-379",
        plant_id: "N36-09:late-two-card-prediction",
        kind: ControlKind::PlantedInput,
        gates: &["GATE-SPARK-20"],
        kill_gates: &["KILL-SHARD"],
        due: "M2",
        tests: &[
            PerfTestSpec {
                name: "perf::shard_ceiling::incumbent_fixture",
                fn_stem: "incumbent_fixture",
                owner: "N36-09",
                tier: "G1",
                due: "M2",
                owner_landed: false,
            },
            PerfTestSpec {
                name: "perf::shard_ceiling::local_factor_from_size_curve",
                fn_stem: "local_factor_from_size_curve",
                owner: "N36-09",
                tier: "G1",
                due: "M2",
                owner_landed: false,
            },
            PerfTestSpec {
                name: "perf::shard_ceiling::prediction_must_precede_measurement",
                fn_stem: "prediction_must_precede_measurement",
                owner: "N36-09",
                tier: "G1",
                due: "M2",
                owner_landed: false,
            },
        ],
    },
    PerfCxRow {
        id: "CX-380",
        plant_id: "N36-08:mean-of-shard-means",
        kind: ControlKind::Mutation,
        gates: &["GATE-SPARK-20"],
        kill_gates: &[],
        due: "M2",
        tests: &[
            PerfTestSpec {
                name: "shards::device::gradient_fixture_all_splits",
                fn_stem: "gradient_fixture_all_splits",
                owner: "N36-08",
                tier: "G1",
                due: "M2",
                owner_landed: false,
            },
            PerfTestSpec {
                name: "shards::device::mean_of_shard_means_is_wrong",
                fn_stem: "mean_of_shard_means_is_wrong",
                owner: "N36-08",
                tier: "G1",
                due: "M2",
                owner_landed: false,
            },
        ],
    },
    PerfCxRow {
        id: "CX-381",
        plant_id: "BD-219:per-world-bytes-only",
        kind: ControlKind::Mutation,
        gates: &["GATE-SPARK-22"],
        kill_gates: &[],
        due: "M2",
        tests: &[
            PerfTestSpec {
                name: "estimate::worlds_are_not_the_binding_term",
                fn_stem: "worlds_are_not_the_binding_term",
                owner: "BD-219",
                tier: "G1",
                due: "M2",
                owner_landed: false,
            },
            PerfTestSpec {
                name: "estimate::scene::one_scene_per_world_is_614_gb",
                fn_stem: "one_scene_per_world_is_614_gb",
                owner: "N36-16",
                tier: "G1",
                due: "M2",
                owner_landed: false,
            },
            PerfTestSpec {
                name: "estimate::frames::repairs_never_touch_resolution_or_cadence",
                fn_stem: "repairs_never_touch_resolution_or_cadence",
                owner: "N36-19",
                tier: "G1",
                due: "M2",
                owner_landed: false,
            },
        ],
    },
    PerfCxRow {
        id: "CX-382",
        plant_id: "N36-18:unmeasured-bandwidth-ceiling",
        kind: ControlKind::PlantedInput,
        gates: &["GATE-SPARK-22"],
        kill_gates: &[],
        due: "M2",
        tests: &[
            PerfTestSpec {
                name: "perf::bandwidth::efficiency_contradiction_fixture",
                fn_stem: "efficiency_contradiction_fixture",
                owner: "N36-18",
                tier: "G1",
                due: "M2",
                owner_landed: false,
            },
            PerfTestSpec {
                name: "perf::bandwidth::unmeasured_ceiling_keeps_hypothesis_label",
                fn_stem: "unmeasured_ceiling_keeps_hypothesis_label",
                owner: "N36-18",
                tier: "G1",
                due: "M2",
                owner_landed: false,
            },
        ],
    },
    PerfCxRow {
        id: "CX-383",
        plant_id: "N36p1-02:full-referee-coverage-claim",
        kind: ControlKind::PlantedInput,
        gates: &["GATE-FID-07"],
        kill_gates: &[],
        due: "M1",
        tests: &[
            PerfTestSpec {
                name: "perf::coverage::coverage_humanoid",
                fn_stem: "coverage_humanoid",
                owner: "N36p1-02",
                tier: "G0",
                due: "M1",
                owner_landed: true,
            },
            PerfTestSpec {
                name: "perf::coverage::referee_cannot_cover_everything",
                fn_stem: "referee_cannot_cover_everything",
                owner: "N36p1-02",
                tier: "G0",
                due: "M1",
                owner_landed: true,
            },
        ],
    },
];

fn real_workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("locate workspace root")
}

fn active_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_N36_CX_ROOT")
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
        .join("frob-n36-cx")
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
    for dir_rel in ["docs/pilots", "receipts/pilots"] {
        copy_dir_all(&src.join(dir_rel), &dst.join(dir_rel));
    }
}

fn subset_allocations(root: &Path) -> AllocationLedger {
    let mut ledger = AllocationLedger::load(root).expect("load allocations.toml");
    for block in &mut ledger.blocks {
        if matches!(block.status, BlockStatus::Filled | BlockStatus::Closed) {
            block.status = BlockStatus::Reserved;
        }
    }
    ledger
}

fn perf_rows(cxs: &Counterexamples) -> Vec<Counterexample> {
    PERF_CX_IDS
        .iter()
        .map(|id| {
            cxs.get(id)
                .expect("missing CX-374..CX-383 entry in counterexamples.toml")
                .clone()
        })
        .collect()
}

fn r(num: i64, den: i64) -> frob_conformance::thesis::Q {
    q_ratio(num, den).expect("valid rational")
}

fn q_add(
    a: &frob_conformance::thesis::Q,
    b: &frob_conformance::thesis::Q,
) -> frob_conformance::thesis::Q {
    a.add(b).expect("exact rational add")
}

fn q_mul(
    a: &frob_conformance::thesis::Q,
    b: &frob_conformance::thesis::Q,
) -> frob_conformance::thesis::Q {
    a.mul(b).expect("exact rational mul")
}

fn q_div(
    a: &frob_conformance::thesis::Q,
    b: &frob_conformance::thesis::Q,
) -> frob_conformance::thesis::Q {
    a.div(b).expect("exact rational div")
}

fn milestone_ord(ms: &str) -> u32 {
    ms.strip_prefix('M')
        .and_then(|s| s.parse::<u32>().ok())
        .expect("valid milestone M<n>")
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            collect_rs_files(&p, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

/// Scan workspace Rust sources (`crates/frob-core/src`, `crates/frob-conformance/src`,
/// `crates/frob-conformance/tests`) for declared `fn <name>(` stems.
fn scan_workspace_test_fns(root: &Path) -> BTreeSet<String> {
    let mut files = Vec::new();
    for rel in [
        "crates/frob-core/src",
        "crates/frob-core/tests",
        "crates/frob-conformance/src",
        "crates/frob-conformance/tests",
    ] {
        collect_rs_files(&root.join(rel), &mut files);
    }
    let mut found = BTreeSet::new();
    for f in files {
        let Ok(text) = fs::read_to_string(&f) else {
            continue;
        };
        for line in text.lines() {
            let trimmed = line.trim();
            let after_fn = trimmed
                .strip_prefix("fn ")
                .or_else(|| trimmed.strip_prefix("pub fn "))
                .or_else(|| trimmed.strip_prefix("async fn "))
                .or_else(|| trimmed.strip_prefix("pub async fn "));
            if let Some(rest) = after_fn
                && let Some(ident) = rest
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .next()
                && !ident.is_empty()
            {
                found.insert(ident.to_owned());
            }
        }
    }
    found
}

#[derive(Debug, Default, PartialEq, Eq)]
struct DueAuditReport {
    present: Vec<(&'static str, &'static str)>,
    not_yet: Vec<(&'static str, &'static str, &'static str, &'static str)>,
    missing_due: Vec<String>,
}

/// Audit `PERF_CX_TABLE` against a test listing at `current_milestone`.
/// - Any test whose `owner_landed == true` MUST be present (fails `missing_due` otherwise).
/// - When `enforce_all_due_by_milestone == true`, any test with `due <= current_milestone`
///   MUST be present (fails `missing_due` otherwise).
/// - Otherwise, unlanded tests are honestly reported in `not_yet` with `(cx_id, test, owner, due)`.
fn audit_due_tests(
    present_fns: &BTreeSet<String>,
    current_milestone: &str,
    enforce_all_due_by_milestone: bool,
) -> DueAuditReport {
    let curr = milestone_ord(current_milestone);
    let mut rep = DueAuditReport::default();
    for row in PERF_CX_TABLE {
        for t in row.tests {
            let exists = present_fns.contains(t.fn_stem);
            if exists {
                rep.present.push((row.id, t.name));
            } else if t.owner_landed
                || (enforce_all_due_by_milestone && milestone_ord(t.due) <= curr)
            {
                rep.missing_due.push(format!(
                    "{}: missing due test `{}` (owner {}, due {})",
                    row.id, t.name, t.owner, t.due
                ));
            } else {
                rep.not_yet.push((row.id, t.name, t.owner, t.due));
            }
        }
    }
    rep
}

/// Parse a decimal token like `"575.7"` or `"842.8"` into exact `Rational`.
fn parse_dec_q(raw: &str) -> Result<frob_conformance::thesis::Q, String> {
    let trimmed = raw.trim();
    if let Some((whole, frac)) = trimmed.split_once('.') {
        let scale = 10_i64
            .checked_pow(u32::try_from(frac.len()).map_err(|_| "frac too long")?)
            .ok_or_else(|| format!("scale overflow for `{raw}`"))?;
        let w: i64 = whole.parse().map_err(|_| format!("bad int `{whole}`"))?;
        let f: i64 = frac.parse().map_err(|_| format!("bad frac `{frac}`"))?;
        let num = w
            .checked_mul(scale)
            .and_then(|x| x.checked_add(f))
            .ok_or_else(|| format!("overflow `{raw}`"))?;
        q_ratio(num, scale).map_err(|e| format!("{e:?}"))
    } else {
        let w: i64 = trimmed
            .parse()
            .map_err(|_| format!("bad int `{trimmed}`"))?;
        Ok(q_int(w))
    }
}

/// Cross-check the embedded numerical literals of `CX-374..=CX-383`'s `case` texts against
/// exact arithmetic (catches single-digit corruption such as `CX-378`'s `575.7 -> 557.7`).
fn verify_case_literals(cxs: &Counterexamples) -> Result<(), Vec<String>> {
    let mut errs = Vec::new();

    // CX-374: 400 k * 10 = 4.0 M vs 2.0 M; 1.20 M * 4 = 4.8 M.
    if let Some(r374) = cxs.get("CX-374") {
        for tok in [
            "400 k", "d = 10", "4.0 M", "2.0 M", "1.20 M", "4.8 M", "d = 4",
        ] {
            if !r374.case.contains(tok) {
                errs.push(format!("CX-374 case missing expected literal `{tok}`"));
            }
        }
    }

    // CX-375: 87% -> 7.7; 29% -> 1.4; 1.15.
    if let Some(r375) = cxs.get("CX-375") {
        for tok in ["87%", "7.7", "29%", "1.4", "1.15"] {
            if !r375.case.contains(tok) {
                errs.push(format!("CX-375 case missing expected literal `{tok}`"));
            }
        }
    }

    // CX-376: 1,000/50 = 20 vs 10 × 5 = 50.
    if let Some(r376) = cxs.get("CX-376") {
        for tok in ["100", "90", "1,000/50 = 20", "50"] {
            if !r376.case.contains(tok) {
                errs.push(format!("CX-376 case missing expected literal `{tok}`"));
            }
        }
    }

    // CX-377: 256, 266/13, 35.6/13.
    if let Some(r377) = cxs.get("CX-377") {
        for tok in ["256", "266/13", "35.6/13", "30%"] {
            if !r377.case.contains(tok) {
                errs.push(format!("CX-377 case missing expected literal `{tok}`"));
            }
        }
    }

    // CX-378: independently extract all four arithmetic literals from the `case` string:
    // (1) stated residual (`residual of <r> µs`), (2) stated rounded ceiling (`reached about <c>`),
    // and (3-4) the ratio (`<full> ÷ <divisor>`). Verify both residual occurrences agree with each
    // other and with exact 575.7, full equals 842.8, and exact 842.8 / 575.7 rounds to 1.46.
    // Catches every single-occurrence mutation (e.g. changing only the first `575.7` to `557.7`).
    if let Some(r378) = cxs.get("CX-378") {
        fn take_dec(s: &str) -> Option<&str> {
            let trimmed = s.trim_start();
            let tok = trimmed
                .split(|c: char| !c.is_ascii_digit() && c != '.')
                .next()?;
            (!tok.is_empty() && tok.bytes().any(|b| b.is_ascii_digit())).then_some(tok)
        }
        let stated_resid_opt = r378
            .case
            .find("residual of ")
            .and_then(|pos| take_dec(&r378.case[pos + "residual of ".len()..]));
        let stated_ceil_opt = r378
            .case
            .find("reached about ")
            .and_then(|pos| take_dec(&r378.case[pos + "reached about ".len()..]));
        let eq_opt = r378.case.find('÷').and_then(|pos| {
            let before = r378.case[..pos].trim_end();
            let after = r378.case[pos + '÷'.len_utf8()..].trim_start();
            let num_tok = before
                .rsplit(|c: char| !c.is_ascii_digit() && c != '.')
                .next()?;
            let den_tok = take_dec(after)?;
            (!num_tok.is_empty() && num_tok.bytes().any(|b| b.is_ascii_digit()))
                .then_some((num_tok, den_tok))
        });

        match (stated_resid_opt, stated_ceil_opt, eq_opt) {
            (Some(stated_resid_s), Some(stated_ceil_s), Some((num_s, den_s))) => {
                match (
                    parse_dec_q(stated_resid_s),
                    parse_dec_q(stated_ceil_s),
                    parse_dec_q(num_s),
                    parse_dec_q(den_s),
                ) {
                    (Ok(stated_resid), Ok(_stated_ceil), Ok(full), Ok(eq_resid)) => {
                        match (
                            residual_ceiling(&full, &stated_resid),
                            residual_ceiling(&full, &eq_resid),
                        ) {
                            (Ok(stated_ceil_calc), Ok(eq_ceil_calc)) => {
                                let stated_rounded = format_decimal_rounded(&stated_ceil_calc, 2);
                                let eq_rounded = format_decimal_rounded(&eq_ceil_calc, 2);
                                if stated_resid != eq_resid {
                                    errs.push(format!(
                                        "CX-378 arithmetic mismatch: stated residual {stated_resid_s} disagrees with divisor {den_s} ({num_s} / {stated_resid_s} = {stated_rounded}, {num_s} / {den_s} = {eq_rounded}, expected 842.8 / 575.7 = 1.46)"
                                    ));
                                } else if stated_resid != r(5757, 10)
                                    || eq_resid != r(5757, 10)
                                    || full != r(8428, 10)
                                    || eq_rounded != "1.46"
                                    || stated_ceil_s != "1.46"
                                    || stated_ceil_s != eq_rounded
                                {
                                    errs.push(format!(
                                        "CX-378 arithmetic mismatch: residual={stated_resid_s}, parsed {num_s} / {den_s} = {eq_rounded}, stated ceiling={stated_ceil_s} (expected residual 575.7 and 842.8 / 575.7 = 1.46)"
                                    ));
                                }
                            }
                            (a, b) => errs.push(format!("CX-378 ceiling error: {a:?} / {b:?}")),
                        }
                    }
                    (a, b, c, d) => {
                        errs.push(format!("CX-378 parse error: {a:?} / {b:?} / {c:?} / {d:?}"))
                    }
                }
            }
            _ => errs.push(format!(
                "CX-378 case missing expected residual/ceiling/ratio literals: `{}`",
                r378.case
            )),
        }
    }

    // CX-379..CX-383 exact literal checks.
    for (cid, toks) in [
        ("CX-379", &["325 s", "410 s", "1.26"][..]),
        ("CX-380", &["0.25", "0.5"][..]),
        (
            "CX-381",
            &["35 kB", "97 kB", "8,192", "0.28 GB", "0.79 GB", "37.5 GiB"][..],
        ),
        ("CX-382", &["0.7 to 1.1 M", "2.55 M"][..]),
        (
            "CX-383",
            &["1.7 M", "2 ms", "3,400", "4.8 to 24", "0.14 to 0.7%"][..],
        ),
    ] {
        if let Some(row) = cxs.get(cid) {
            for tok in toks {
                if !row.case.contains(tok) {
                    errs.push(format!("{cid} case missing expected literal `{tok}`"));
                }
            }
        }
    }

    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

/// Extract `[features]` entries from a `Cargo.toml`.
fn parse_cargo_features(toml_text: &str) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    let mut in_features = false;
    for raw in toml_text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            in_features = line == "[features]";
            continue;
        }
        if !in_features {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim().trim_matches('"').to_owned();
            let inner = v
                .trim()
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .unwrap_or("");
            let vals: Vec<String> = inner
                .split(',')
                .map(|s| s.trim().trim_matches('"').to_owned())
                .filter(|s| !s.is_empty())
                .collect();
            out.insert(key, vals);
        }
    }
    out
}

// ============================================================================
// 1. Named Unit Tests from N36-CX Test Plan (10 tests)
// ============================================================================

#[test]
fn rows_374_to_383_present() {
    let ws = real_workspace_root();
    assert!(
        !ws.join("crates/frob-conformance/registry/counterexamples/perf.toml")
            .exists(),
        "private registry/counterexamples/perf.toml must not exist"
    );

    let (cxs, _) = Counterexamples::load(&ws).expect("load live counterexamples.toml");
    let ledger = AllocationLedger::load(&ws).expect("load live allocations.toml");
    let mut opts = CxValidationOptions::for_root(&ws);
    opts.allocations = Some(&ledger);
    let report = validate_cx(&cxs, &opts).expect("live counterexamples.toml validates cleanly");

    let perf_ch = report
        .chapters
        .iter()
        .find(|c| c.chapter == "Performance")
        .expect("Performance chapter present");
    assert!(!perf_ch.pending, "Performance chapter must not be pending");
    assert_eq!(perf_ch.present, 10);
    assert_eq!(perf_ch.bead, "N36-CX");
    assert!(
        !report.pending_beads.iter().any(|b| b == "N36-CX"),
        "N36-CX must no longer be pending"
    );

    let rows = perf_rows(&cxs);
    assert_eq!(rows.len(), 10);
    for (idx, row) in rows.iter().enumerate() {
        assert_eq!(row.id, PERF_CX_IDS[idx]);
        assert!(row.numeric, "{} must have numeric = true", row.id);
        assert_eq!(row.plan_case, PlanCase::Numbers, "{} plan_case", row.id);
        assert!(
            row.case_supplied_by.is_empty(),
            "{} case_supplied_by",
            row.id
        );
        assert!(row.same_as.is_empty(), "{} same_as", row.id);
        assert_eq!(row.label, "DESIGN", "{} must be DESIGN", row.id);
        assert_eq!(row.rerun, None, "{} DESIGN must not set rerun", row.id);
    }

    // Committed docs/registers/COUNTEREXAMPLES.md matches catalogue::print byte-for-byte.
    let raw = fs::read(ws.join(COUNTEREXAMPLES_PATH)).expect("read counterexamples.toml");
    let rendered = catalogue::print(&raw).expect("catalogue::print");
    let committed = fs::read_to_string(ws.join(catalogue::COUNTEREXAMPLES_PRINTOUT_PATH))
        .expect("read docs/registers/COUNTEREXAMPLES.md");
    assert_eq!(
        committed, rendered,
        "docs/registers/COUNTEREXAMPLES.md must match catalogue::print byte-for-byte"
    );

    // Append-only check: reusing or renumbering CX-374..CX-383 fails load/validation.
    let mut dup_rows = rows.clone();
    dup_rows[1].id = "CX-374".to_owned();
    let dup_err = Counterexamples::parse_str(
        &serialize_counterexamples_file(&dup_rows),
        COUNTEREXAMPLES_PATH,
    )
    .expect_err("reused CX-374 must fail parse");
    assert!(dup_err.to_string().contains("duplicate id"));

    let mut renum_rows = rows;
    let mut moved = renum_rows.remove(1);
    moved.id = "CX-384".to_owned();
    renum_rows.push(moved);
    let renum_cxs = Counterexamples::parse_str(
        &serialize_counterexamples_file(&renum_rows),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse sorted renumbered rows");
    let allocs = subset_allocations(&ws);
    let sub_opts = CxValidationOptions {
        allocations: Some(&allocs),
        ..CxValidationOptions::for_root(&ws)
    };
    let renum_errs =
        validate_cx(&renum_cxs, &sub_opts).expect_err("renumbering CX-375 -> CX-384 must fail");
    assert!(
        renum_errs
            .iter()
            .any(|e| e.reason == HarnessReason::CxCountMismatch),
        "expected cx-count-mismatch, got {renum_errs:?}"
    );
}

#[test]
fn every_entry_has_plant_and_gate() {
    let ws = real_workspace_root();
    let (live_cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let gates = GateRegistry::load(&ws).expect("load gates.toml");
    let idmap = fs::read_to_string(ws.join(IDMAP_PATH)).expect("read idmap.json");

    for spec in PERF_CX_TABLE {
        let row = live_cxs.get(spec.id).expect("row present");
        assert_eq!(row.plant.len(), 1, "{} must declare 1 plant", spec.id);
        let p = &row.plant[0];
        assert_eq!(p.id, spec.plant_id, "{} plant id mismatch", spec.id);
        assert_eq!(row.control_kind, spec.kind, "{} control_kind", spec.id);
        let (bead, suffix) = p.id.split_once(':').expect("plant id has :");
        assert!(!suffix.is_empty());
        let key = format!("\"{bead}\":");
        assert!(
            idmap.lines().any(|l| l.trim().starts_with(&key)),
            "{} planting bead `{bead}` missing from {IDMAP_PATH}",
            spec.id
        );
        if spec.kind == ControlKind::PlantedInput {
            assert!(
                p.removed_check
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty()),
                "{} planted-input missing removed_check",
                spec.id
            );
        }
    }

    // Seed isolated scratch copy twice: verify 10 controls (1 per entry), idempotency, join, 0 findings, BD-025.
    let tmp = scratch_dir("every_entry_plant_gate");
    copy_registry_tree(&ws, &tmp);

    let out1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    assert!(out1.validation.is_ok(), "{:?}", out1.validation.errors);
    let ctrl_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls 1");
    let map_1 = fs::read(tmp.join(SEED_MAP_PATH)).expect("read seeded map 1");

    let out2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    assert!(out2.is_noop(), "second seeding pass must be a no-op");
    assert_eq!(
        fs::read(tmp.join(CONTROLS_PATH)).expect("read controls 2"),
        ctrl_1
    );
    assert_eq!(
        fs::read(tmp.join(SEED_MAP_PATH)).expect("read map 2"),
        map_1
    );

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join findings: {:?}", join.findings);

    let (findings, _) = SeedFindings::load(&tmp).expect("load findings");
    for id in PERF_CX_IDS {
        assert!(
            !findings.findings.iter().any(|f| f.entry == id),
            "{id} must not appear in seed_findings.toml"
        );
    }

    let ctrl_raw = String::from_utf8(ctrl_1).expect("utf-8 controls");
    let validated = load_and_validate(&ctrl_raw, CONTROLS_PATH, None, &gates, &ws)
        .unwrap_or_else(|errs| panic!("BD-025 rejected seeded controls: {errs:?}"));

    for spec in PERF_CX_TABLE {
        let matched: Vec<_> = validated
            .all()
            .iter()
            .filter(|c| c.seed == spec.id)
            .collect();
        assert_eq!(matched.len(), 1, "{} must seed exactly 1 control", spec.id);
        let ctrl = matched[0];
        assert_eq!(ctrl.kind, spec.kind, "{} seeded kind", spec.id);
        let mut got_gates = ctrl.gate.clone();
        got_gates.sort();
        let mut exp_gates: Vec<String> = spec.gates.iter().map(|s| (*s).to_owned()).collect();
        exp_gates.sort();
        assert_eq!(got_gates, exp_gates, "{} seeded gates", spec.id);
    }

    // Negative check: removing a row's plant fails `validate_cx` with `PlantMissing`.
    let mut rows = live_cxs.all().to_vec();
    let cx374 = rows.iter_mut().find(|r| r.id == "CX-374").expect("CX-374");
    cx374.plant.clear();
    let dropped =
        Counterexamples::parse_str(&serialize_counterexamples_file(&rows), COUNTEREXAMPLES_PATH)
            .expect("parse dropped");
    let ledger = AllocationLedger::load(&ws).expect("load allocations");
    let mut opts = CxValidationOptions::for_root(&ws);
    opts.allocations = Some(&ledger);
    let errs = validate_cx(&dropped, &opts).expect_err("dropping CX-374 plant must fail");
    assert!(
        errs.iter()
            .any(|e| e.entry == "CX-374" && e.reason == HarnessReason::PlantMissing),
        "expected plant-missing on CX-374, got {errs:?}"
    );
}

#[test]
fn every_row_has_test_owner_and_due() {
    let ws = real_workspace_root();
    let idmap = fs::read_to_string(ws.join(IDMAP_PATH)).expect("read idmap.json");
    assert_eq!(PERF_CX_TABLE.len(), 10);

    for (idx, row) in PERF_CX_TABLE.iter().enumerate() {
        assert_eq!(row.id, PERF_CX_IDS[idx]);
        assert!(!row.due.is_empty(), "{} missing due", row.id);
        assert!(
            !row.tests.is_empty(),
            "{} must name at least one test",
            row.id
        );
        for t in row.tests {
            assert!(!t.name.trim().is_empty(), "{} test name empty", row.id);
            assert!(!t.fn_stem.trim().is_empty(), "{} fn_stem empty", row.id);
            assert!(!t.owner.trim().is_empty(), "{} owner empty", row.id);
            assert!(!t.tier.trim().is_empty(), "{} tier empty", row.id);
            assert!(
                matches!(t.due, "M0" | "M1" | "M2"),
                "{} unexpected due `{}`",
                row.id,
                t.due
            );
            let key = format!("\"{}\":", t.owner);
            assert!(
                idmap.lines().any(|l| l.trim().starts_with(&key)),
                "{} test owner `{}` missing from {IDMAP_PATH}",
                row.id,
                t.owner
            );
        }
    }
}

#[test]
fn named_tests_exist() {
    let ws = real_workspace_root();
    let present = scan_workspace_test_fns(&ws);

    // Every test whose owner bead has closed (`N36-03` for CX-374, `N36p1-02` for CX-383)
    // MUST exist in the real workspace test listing.
    let audit = audit_due_tests(&present, "M0", false);
    assert!(
        audit.missing_due.is_empty(),
        "landed owner tests missing from workspace:\n{}",
        audit.missing_due.join("\n")
    );
    for required in [
        "ordering_known_answer",
        "native_world_steps_not_comparable",
        "coverage_humanoid",
        "referee_cannot_cover_everything",
    ] {
        assert!(
            present.contains(required),
            "expected landed test `{required}` in workspace"
        );
    }

    // Negative check: removing a landed due test from a scratch test listing fails the check.
    let mut stripped = present;
    assert!(stripped.remove("ordering_known_answer"));
    let bad = audit_due_tests(&stripped, "M0", false);
    assert!(
        bad.missing_due
            .iter()
            .any(|m| m.contains("CX-374") && m.contains("ordering_known_answer")),
        "removing ordering_known_answer must fail audit, got {bad:?}"
    );
}

#[test]
fn not_yet_listed_until_due() {
    // 1. Build a scratch test listing containing all M0-due tests (plus landed M1 N36p1-02),
    //    omitting M2-due tests (N36-08, N36-09, N36-16, N36-18, N36-19, BD-219).
    let mut m0_listing = BTreeSet::new();
    for row in PERF_CX_TABLE {
        for t in row.tests {
            if t.due == "M0" || t.owner_landed {
                m0_listing.insert(t.fn_stem.to_owned());
            }
        }
    }

    // At M0: M2 tests are listed `not yet` and the check PASSES.
    let rep_m0 = audit_due_tests(&m0_listing, "M0", true);
    assert!(
        rep_m0.missing_due.is_empty(),
        "M0 check must pass with M2 tests not yet due: {:?}",
        rep_m0.missing_due
    );
    assert!(
        rep_m0
            .not_yet
            .iter()
            .any(|(id, _, _, due)| *id == "CX-380" && *due == "M2"),
        "CX-380 M2 test must be listed not yet at M0: {:?}",
        rep_m0.not_yet
    );
    assert!(
        rep_m0
            .not_yet
            .iter()
            .any(|(id, _, _, due)| *id == "CX-381" && *due == "M2"),
        "CX-381 M2 test must be listed not yet at M0"
    );

    // At M2 with the same listing (M2 tests absent): the check FAILS naming the missing M2 tests.
    let rep_m2 = audit_due_tests(&m0_listing, "M2", true);
    assert!(
        !rep_m2.missing_due.is_empty(),
        "at M2, absent M2 tests must fail the check"
    );
    assert!(
        rep_m2
            .missing_due
            .iter()
            .any(|m| m.contains("CX-380") && m.contains("gradient_fixture_all_splits")),
        "expected missing CX-380 test at M2, got {:?}",
        rep_m2.missing_due
    );
}

#[test]
fn schema_fields_only() {
    let ws = real_workspace_root();
    let (live_cxs, _) = Counterexamples::load(&ws).expect("load live counterexamples.toml");
    let base = serialize_counterexamples_file(&perf_rows(&live_cxs));

    // Clean serialization of CX-374..CX-383 parses with zero unknown fields.
    let parsed =
        Counterexamples::parse_str(&base, COUNTEREXAMPLES_PATH).expect("clean perf rows parse");
    assert_eq!(parsed.all().len(), 10);

    // Injecting a private `owner = "N36-03"` field into a scratch entry is rejected by the loader.
    let with_private = base.replacen(
        "id = \"CX-374\"\n",
        "id = \"CX-374\"\nowner = \"N36-03\"\n",
        1,
    );
    assert_ne!(with_private, base);
    let err = Counterexamples::parse_str(&with_private, COUNTEREXAMPLES_PATH)
        .expect_err("private `owner` field must be rejected by N38b-05 loader");
    assert!(
        err.to_string().contains("owner") || err.to_string().contains("unknown"),
        "expected unknown-field rejection naming `owner`, got: {err}"
    );
}

#[test]
fn gates_resolve() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let gates = GateRegistry::load(&ws).expect("load gates.toml");

    for spec in PERF_CX_TABLE {
        let row = cxs.get(spec.id).expect("row present");
        for &g in spec.gates {
            assert!(
                row.rule_ids.iter().any(|r| r == g),
                "{} rule_ids missing gate `{g}`",
                spec.id
            );
            assert!(
                gates.get(g).is_some(),
                "{} gate `{g}` absent from registries/gates.toml",
                spec.id
            );
        }
        for &k in spec.kill_gates {
            assert!(
                row.rule_ids.iter().any(|r| r == k),
                "{} rule_ids missing kill gate `{k}`",
                spec.id
            );
            assert!(
                gates.is_kill_gate(k),
                "{} kill gate `{k}` absent from registries/gates.toml",
                spec.id
            );
        }
    }
}

#[test]
fn numbers_reproduce() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    verify_case_literals(&cxs).expect("all CX-374..CX-383 case literals match arithmetic");

    // CX-374: 400 k env-steps/s at d = 10 = 4.0 M world-steps/s vs 2.0 M; 1.20 M * 4 = 4.8 M.
    let ws_a = q_mul(&q_int(400_000), &q_int(10));
    let ws_b = q_int(2_000_000);
    let ws_c = q_mul(&q_int(1_200_000), &q_int(4));
    assert_eq!(ws_a, q_int(4_000_000));
    assert!(ws_a > ws_b);
    assert_eq!(ws_c, q_int(4_800_000));
    assert!(ws_c > ws_a);

    // CX-375: 1/(1 - 0.87) = 100/13 ~ 7.7; 1/(1 - 0.29) = 100/71 ~ 1.4; 1/(1 - 0.13) = 100/87 ~ 1.15.
    let c_env = step_share_ceiling(&r(87, 100)).expect("s=0.87");
    let c_phys = step_share_ceiling(&r(29, 100)).expect("s=0.29");
    let c_inf = step_share_ceiling(&r(13, 100)).expect("s=0.13");
    assert_eq!(c_env, r(100, 13));
    assert_eq!(format_decimal_rounded(&c_env, 1), "7.7");
    assert_eq!(c_phys, r(100, 71));
    assert_eq!(format_decimal_rounded(&c_phys, 1), "1.4");
    assert_eq!(c_inf, r(100, 87));
    assert_eq!(format_decimal_rounded(&c_inf, 2), "1.15");
    assert!(c_env < q_int(10) && c_phys < q_int(10) && c_inf < q_int(10));

    // CX-376: 1,000 / 50 = 20 vs naive 10 * 5 = 50.
    let baseline_s = q_mul(&q_int(100), &q_int(10));
    let survivor_s = q_mul(&q_int(10), &q_div(&q_int(10), &q_int(2)));
    assert_eq!(q_div(&baseline_s, &survivor_s), q_int(20));
    assert_eq!(q_mul(&q_int(10), &q_int(5)), q_int(50));
    let valid_comp = compose(&[
        Lever {
            name: "prune".to_owned(),
            fraction_of_remaining: q_int(1),
            speedup: Speedup::Finite(q_int(10)),
            removes_work: true,
            measured_on_removed_work: false,
        },
        Lever {
            name: "survivors".to_owned(),
            fraction_of_remaining: q_int(1),
            speedup: Speedup::Finite(q_int(2)),
            removes_work: false,
            measured_on_removed_work: false,
        },
    ])
    .expect("valid composition");
    assert_eq!(valid_comp, q_int(20));
    let bad_comp = compose(&[
        Lever {
            name: "prune".to_owned(),
            fraction_of_remaining: q_int(1),
            speedup: Speedup::Finite(q_int(10)),
            removes_work: true,
            measured_on_removed_work: false,
        },
        Lever {
            name: "full-set-gpu".to_owned(),
            fraction_of_remaining: q_int(1),
            speedup: Speedup::Finite(q_int(5)),
            removes_work: false,
            measured_on_removed_work: true,
        },
    ])
    .expect_err("multiplying removed-work speedup must be refused");
    assert_eq!(bad_comp.code, CODE_COMPOSE_REMOVED_WORK);

    // CX-377: 256 designs, 10 s sim, 30% padding -> mixed = 13 s.
    // switch = 1 s => base = 266 s, f = 256/266 ~ 0.96, bound = 266/13 = 20.46.
    // switch = 0.1 s => base = 35.6 s, f = 25.6/35.6 ~ 0.72, bound = 35.6/13 = 2.74.
    let sim_s = q_int(10);
    let mixed_s = q_mul(&sim_s, &r(13, 10)); // 13 s
    assert_eq!(mixed_s, q_int(13));
    let base_1s = q_add(&q_mul(&q_int(256), &q_int(1)), &sim_s); // 266 s
    let f_1s = q_div(&q_int(256), &base_1s);
    let b_1s = q_div(&base_1s, &mixed_s);
    assert_eq!(format_decimal_rounded(&f_1s, 2), "0.96");
    assert_eq!(b_1s, r(266, 13));
    assert_eq!(format_decimal_rounded(&b_1s, 2), "20.46");

    let base_01s = q_add(&q_mul(&q_int(256), &r(1, 10)), &sim_s); // 35.6 s = 178/5
    let f_01s = q_div(&r(256, 10), &base_01s);
    let b_01s = q_div(&base_01s, &mixed_s);
    assert_eq!(format_decimal_rounded(&f_01s, 2), "0.72");
    assert_eq!(b_01s, r(178, 65));
    assert_eq!(format_decimal_rounded(&b_01s, 2), "2.74");

    // CX-378: 842.8 / 575.7 = 8428/5757 ~ 1.46.
    let c378 = residual_ceiling(&r(8428, 10), &r(5757, 10)).expect("842.8/575.7");
    assert_eq!(c378, r(8428, 5757));
    assert_eq!(format_decimal_rounded(&c378, 2), "1.46");

    // CX-379: 410 / 325 = 82/65 ~ 1.26 (< 1.6 KILL-SHARD threshold).
    let g2card = q_div(&q_int(410), &q_int(325));
    assert_eq!(g2card, r(82, 65));
    assert_eq!(format_decimal_rounded(&g2card, 2), "1.26");
    assert!(g2card < r(16, 10));

    // CX-380: {1, 0, 0, 0} global mean = 1/4 = 0.25 vs mean of shard means ({1}, {0,0,0}) = 1/2 = 0.5.
    let global_mean = q_div(&q_int(1), &q_int(4));
    let shard0_mean = q_div(&q_int(1), &q_int(1));
    let shard1_mean = q_div(&q_int(0), &q_int(3));
    let mean_of_means = q_div(&q_add(&shard0_mean, &shard1_mean), &q_int(2));
    assert_eq!(global_mean, r(1, 4));
    assert_eq!(mean_of_means, r(1, 2));
    assert_ne!(global_mean, mean_of_means);

    // CX-381: 35 kB and 97 kB * 8,192 = 0.2867 GB (~0.28 GB) and 0.7946 GB (~0.79 GB), 1..3% of 24 GB;
    // two 640x480 cameras (8 B/px RGBA8+depth) * 8,192 worlds = 37.5 GiB exact (> 24 GiB).
    let quad_gb = q_div(&q_mul(&q_int(35_000), &q_int(8_192)), &q_int(1_000_000_000));
    let hum_gb = q_div(&q_mul(&q_int(97_000), &q_int(8_192)), &q_int(1_000_000_000));
    assert_eq!(format_decimal_rounded(&quad_gb, 2), "0.29");
    assert!(quad_gb > r(28, 100) && quad_gb < r(29, 100));
    assert_eq!(format_decimal_rounded(&hum_gb, 2), "0.79");
    let cam_bytes: i64 = 2 * 640 * 480 * 8 * 8_192;
    let gib: i64 = 1_073_741_824;
    let cam_gib = q_ratio(cam_bytes, gib).expect("37.5 GiB");
    assert_eq!(cam_gib, r(75, 2)); // 37.5 GiB exact
    assert!(cam_gib > q_int(24));

    // CX-382: incumbent 2.55 M vs central ceiling 0.7..1.1 M implies efficiency > 1 under central assumption.
    let eff_at_1p1 = q_div(&r(255, 100), &r(11, 10));
    let eff_at_0p7 = q_div(&r(255, 100), &r(7, 10));
    assert!(eff_at_1p1 > q_int(1) && eff_at_0p7 > q_int(1));

    // CX-383: live frob_conformance::perf::coverage exact arithmetic.
    let d10 = Decimation::integer(10).expect("d=10");
    let h_2ms = parse_positive_rational("h", "0.002").expect("2 ms");
    let dev = DeviceRate::from_world_steps_u64(1_700_000, d10, h_2ms).expect("1.7M");
    let ws_per_s = dev.world_seconds_per_second().expect("T*h");
    assert_eq!(ws_per_s, ExactRational::from_u64(3_400));
    let s_lo =
        referee_share(24, parse_exact_rational("rho", "0.2").expect("0.2"), dev).expect("share lo");
    let s_hi = referee_share(24, ExactRational::from_u64(1), dev).expect("share hi");
    assert_eq!(cov_format_percent(s_lo, 2), "0.14%");
    assert_eq!(cov_format_percent(s_hi, 2), "0.71%");
    let cpu = DeviceRate::from_world_steps_u64(275_000, d10, h_2ms).expect("550 ws/s");
    assert_eq!(
        cpu.world_seconds_per_second().expect("cpu ws/s"),
        ExactRational::from_u64(550)
    );
    let s_cpu = shadow_share_cpu(cpu, dev).expect("cpu shadow");
    assert_eq!(cov_format_decimal(s_cpu, 2), "0.16");
}

#[test]
fn cx_378_single_occurrence_digit_mutations_caught() {
    let ws = real_workspace_root();
    let orig = fs::read_to_string(ws.join(COUNTEREXAMPLES_PATH)).expect("read counterexamples");
    let cx378_pos = orig.find("id = \"CX-378\"").expect("locate CX-378");
    let (head, tail) = orig.split_at(cx378_pos);

    let parse_mutated = |mutated_tail: String| -> Counterexamples {
        Counterexamples::parse_str(&format!("{head}{mutated_tail}"), COUNTEREXAMPLES_PATH)
            .expect("mutated counterexamples still parse")
    };

    // 1. Mutate ONLY the first `575.7` (stated residual) -> `557.7` (exact E2E `digit-changed` plant).
    let mut_first_resid = tail.replacen("575.7", "557.7", 1);
    assert_ne!(mut_first_resid, tail);
    let err_first = verify_case_literals(&parse_mutated(mut_first_resid))
        .expect_err("mutating only the stated residual 575.7 -> 557.7 must be caught");
    assert!(
        err_first
            .iter()
            .any(|e| e.contains("CX-378 arithmetic mismatch")
                && e.contains("557.7")
                && e.contains("1.51")),
        "expected CX-378 arithmetic mismatch naming 557.7 and 1.51, got: {err_first:?}"
    );

    // 2. Mutate ONLY the second `575.7` (divisor in `842.8 ÷ 575.7`) -> `557.7`.
    let mut_divisor = tail.replacen("÷ 575.7", "÷ 557.7", 1);
    assert_ne!(mut_divisor, tail);
    let err_divisor = verify_case_literals(&parse_mutated(mut_divisor))
        .expect_err("mutating only the divisor 575.7 -> 557.7 must be caught");
    assert!(
        err_divisor
            .iter()
            .any(|e| e.contains("CX-378 arithmetic mismatch")
                && e.contains("557.7")
                && e.contains("1.51")),
        "expected CX-378 arithmetic mismatch naming 557.7 and 1.51, got: {err_divisor:?}"
    );

    // 3. Mutate BOTH `575.7` occurrences -> `557.7`.
    let mut_both = tail
        .replacen("575.7", "557.7", 1)
        .replacen("÷ 575.7", "÷ 557.7", 1);
    let err_both = verify_case_literals(&parse_mutated(mut_both))
        .expect_err("mutating both 575.7 -> 557.7 must be caught");
    assert!(
        err_both
            .iter()
            .any(|e| e.contains("CX-378 arithmetic mismatch")
                && e.contains("557.7")
                && e.contains("1.51")),
        "expected CX-378 arithmetic mismatch naming 557.7 and 1.51, got: {err_both:?}"
    );

    // 4. Mutate ONLY the dividend `842.8` -> `824.8`.
    let mut_num = tail.replacen("842.8", "824.8", 1);
    assert_ne!(mut_num, tail);
    let err_num = verify_case_literals(&parse_mutated(mut_num))
        .expect_err("mutating only the dividend 842.8 -> 824.8 must be caught");
    assert!(
        err_num
            .iter()
            .any(|e| e.contains("CX-378 arithmetic mismatch") && e.contains("824.8")),
        "expected CX-378 arithmetic mismatch naming 824.8, got: {err_num:?}"
    );

    // 5. Mutate ONLY the stated ceiling `1.46` -> `1.51`.
    let mut_ceil = tail.replacen("1.46", "1.51", 1);
    assert_ne!(mut_ceil, tail);
    let err_ceil = verify_case_literals(&parse_mutated(mut_ceil))
        .expect_err("mutating only the stated ceiling 1.46 -> 1.51 must be caught");
    assert!(
        err_ceil
            .iter()
            .any(|e| e.contains("CX-378 arithmetic mismatch") && e.contains("1.51")),
        "expected CX-378 arithmetic mismatch naming 1.51, got: {err_ceil:?}"
    );
}

#[test]
fn planted_variants_are_rejected() {
    let ws = real_workspace_root();

    // 1. Landed M0 mutation defect `frob-core/units-without-decimation` (CX-374, N36-03, RC2-43):
    //    `frob-core/Cargo.toml` declares `planted` implying `gauntlet-mutations` (absent from
    //    `default`), `src/planted.rs` lists `units-without-decimation`, and release (`-O`)
    //    compilation with `planted` is rejected by `compile_error!`.
    let core_toml = fs::read_to_string(ws.join("crates/frob-core/Cargo.toml"))
        .expect("read frob-core Cargo.toml");
    let feats = parse_cargo_features(&core_toml);
    let planted = feats
        .get("planted")
        .expect("frob-core must declare `planted`");
    assert!(
        planted.iter().any(|f| f == "gauntlet-mutations"),
        "planted must imply gauntlet-mutations: {planted:?}"
    );
    assert!(
        !feats
            .get("default")
            .is_some_and(|d| d.iter().any(|f| f == "planted")),
        "planted must not be in default"
    );
    let catalog = frob_conformance::control_runner::load_crate_planted_catalog(&ws, "frob-core")
        .expect("load frob-core planted catalog");
    assert!(
        catalog.contains("units-without-decimation"),
        "frob-core/src/planted.rs must list units-without-decimation"
    );

    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let out_dir = scratch_dir("rustc_uwd_release_guard");
    let core_lib = ws.join("crates/frob-core/src/lib.rs");
    let rel = Command::new(&rustc)
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--crate-name",
            "frob_core_uwd_rel_probe",
            "-O",
            "--cfg",
            "feature=\"gauntlet-mutations\"",
            "--cfg",
            "feature=\"planted\"",
            "--out-dir",
        ])
        .arg(&out_dir)
        .arg(&core_lib)
        .output()
        .expect("invoke rustc release probe");
    let stderr = String::from_utf8_lossy(&rel.stderr);
    assert!(
        !rel.status.success(),
        "planted under -O must fail to compile"
    );
    assert!(
        stderr.contains("forbidden in release builds"),
        "expected compile_error! guard for planted, stderr:\n{stderr}"
    );
}

#[test]
fn argument_guards() {
    let ws = real_workspace_root();

    // 1. CX-375 & CX-377 ceiling-first refusal (live N00-17 thesis::calc::check_speed_claim):
    //    10x claim against 7.7x phase ceiling or 2.74x 0.1s-switch ceiling is refused FROB-REF-866.
    let c375 = step_share_ceiling(&r(87, 100)).expect("s=0.87");
    let err375 = check_speed_claim(&q_int(10), &c375).expect_err("10x > 7.7x must refuse");
    assert_eq!(err375.code, CODE_CLAIM_EXCEEDS_CEILING);
    let c377_01s = r(178, 65); // 35.6 / 13 = 2.74
    let err377 = check_speed_claim(&q_int(10), &c377_01s).expect_err("10x > 2.74x must refuse");
    assert_eq!(err377.code, CODE_CLAIM_EXCEEDS_CEILING);
    check_speed_claim(&q_int(10), &r(266, 13)).expect("10x <= 20.46x at 1s switch allowed");

    // 2. CX-383 live referee coverage guard on the committed synthetic fixture
    //    `crates/frob-conformance/fixtures/perf/full-referee-coverage-claim.json` (N36p1-02).
    let fx_path = ws.join(FULL_REFEREE_COVERAGE_CLAIM_FIXTURE);
    let fx_bytes = fs::read(&fx_path).expect("read full-referee-coverage-claim.json");
    let planted =
        CoverageRecord::from_json_bytes(&fx_bytes).expect("parse full-referee-coverage-claim.json");
    let finding = check_claim(&planted)
        .expect("valid inputs")
        .expect_err("full 1.0 referee coverage claim at 1.7M must be rejected");
    assert_eq!(finding.rule, FINDING_COVERAGE_CLAIM_EXCEEDS_CAPACITY);
    assert_eq!(
        finding.capacity_share,
        ExactRational::new(3, 425).expect("3/425")
    );

    let honest = CoverageRecord {
        claimed_share: parse_exact_rational("claimed_share", "0.007").expect("0.007"),
        ..planted
    };
    check_claim(&honest)
        .expect("valid inputs")
        .expect("0.007 <= 3/425 must pass");
}

// ============================================================================
// 2. Per-Row Registry Bindings (`std_test_lint`: `cx_374_*` .. `cx_383_*`)
// ============================================================================

#[test]
fn cx_374_units_without_decimation_row() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-374").expect("CX-374");
    assert_eq!(row.plant[0].id, "N36-03:units-without-decimation");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-SPARK-19"));
    assert!(row.rule_ids.iter().any(|r| r == "ADR-PERF-02"));
    assert!(row.rule_ids.iter().any(|r| r == "INV-PERF-01"));
}

#[test]
fn cx_375_phase_ceiling_below_goal_row() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-375").expect("CX-375");
    assert_eq!(row.plant[0].id, "N36-05:phase-ceiling-below-goal");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-TENFOLD-09"));
    assert!(row.rule_ids.iter().any(|r| r == "FROB-REF-866"));
}

#[test]
fn cx_376_pruning_times_speedup_row() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-376").expect("CX-376");
    assert_eq!(row.plant[0].id, "N36-05:pruning-times-speedup");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-TENFOLD-09"));
}

#[test]
fn cx_377_family_batch_no_switch_cost_row() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-377").expect("CX-377");
    assert_eq!(row.plant[0].id, "N36-05:family-batch-no-switch-cost");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-TENFOLD-09"));
    assert!(row.rule_ids.iter().any(|r| r == "GATE-SPARK-21"));
}

#[test]
fn cx_378_ceiling_recorded_after_row() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-378").expect("CX-378");
    assert_eq!(row.plant[0].id, "N36-05:ceiling-recorded-after");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-TENFOLD-09"));
    assert!(row.rule_ids.iter().any(|r| r == "FROB-REF-866"));
}

#[test]
fn cx_379_late_two_card_prediction_row() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-379").expect("CX-379");
    assert_eq!(row.plant[0].id, "N36-09:late-two-card-prediction");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-SPARK-20"));
    assert!(row.rule_ids.iter().any(|r| r == "KILL-SHARD"));
}

#[test]
fn cx_380_mean_of_shard_means_row() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-380").expect("CX-380");
    assert_eq!(row.plant[0].id, "N36-08:mean-of-shard-means");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-SPARK-20"));
}

#[test]
fn cx_381_per_world_bytes_only_row() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-381").expect("CX-381");
    assert_eq!(row.plant[0].id, "BD-219:per-world-bytes-only");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-SPARK-22"));
}

#[test]
fn cx_382_unmeasured_bandwidth_ceiling_row() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-382").expect("CX-382");
    assert_eq!(row.plant[0].id, "N36-18:unmeasured-bandwidth-ceiling");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-SPARK-22"));
}

#[test]
fn cx_383_full_referee_coverage_claim_row() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-383").expect("CX-383");
    assert_eq!(row.plant[0].id, "N36p1-02:full-referee-coverage-claim");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-FID-07"));
}

// ============================================================================
// 3. Ignored E2E Driver Invoked by `scripts/e2e/cx_perf.sh`
// ============================================================================

#[test]
#[ignore = "E2E driver invoked explicitly by scripts/e2e/cx_perf.sh"]
#[allow(clippy::print_stdout)]
fn e2e_n36_cx_verify_and_seed() {
    let ws = active_root();
    let plant = env::var("FROB_N36_CX_PLANT").unwrap_or_default();
    let milestone = env::var("FROB_N36_CX_MILESTONE").unwrap_or_else(|_| "M0".to_owned());

    let tmp = scratch_dir("e2e_n36_cx");
    copy_registry_tree(&ws, &tmp);

    let mut present_fns = scan_workspace_test_fns(&ws);

    match plant.as_str() {
        "drop-plant" => {
            let (cxs, _) = Counterexamples::load(&tmp).expect("load cxs");
            let mut rows = cxs.all().to_vec();
            let cx374 = rows.iter_mut().find(|r| r.id == "CX-374").expect("CX-374");
            cx374.plant.clear();
            fs::write(
                tmp.join(COUNTEREXAMPLES_PATH),
                serialize_counterexamples_file(&rows),
            )
            .expect("write drop-plant");
        }
        "private-field" => {
            let cx_path = tmp.join(COUNTEREXAMPLES_PATH);
            let orig = fs::read_to_string(&cx_path).expect("read cx");
            let bad = orig.replacen(
                "id = \"CX-374\"\n",
                "id = \"CX-374\"\nowner = \"N36-03\"\n",
                1,
            );
            assert_ne!(bad, orig);
            fs::write(&cx_path, bad).expect("write private-field");
        }
        "digit-changed" => {
            let cx_path = tmp.join(COUNTEREXAMPLES_PATH);
            let orig = fs::read_to_string(&cx_path).expect("read cx");
            let cx378_pos = orig.find("id = \"CX-378\"").expect("locate CX-378");
            let (head, tail) = orig.split_at(cx378_pos);
            let bad_tail = tail.replacen("575.7", "557.7", 1);
            assert_ne!(bad_tail, tail);
            fs::write(&cx_path, format!("{head}{bad_tail}")).expect("write digit-changed");
        }
        "missing-due-test" => {
            assert!(
                present_fns.remove("ordering_known_answer"),
                "ordering_known_answer must exist before removing it"
            );
        }
        "" => {}
        other => panic!("unknown FROB_N36_CX_PLANT `{other}`"),
    }

    // 1. Parse & validate counterexamples catalogue (catches `private-field` and `drop-plant`).
    let (cxs, _) = Counterexamples::load(&tmp)
        .unwrap_or_else(|e| panic!("Counterexamples::load failed on {}: {e}", tmp.display()));
    let ledger = AllocationLedger::load(&tmp).expect("load allocations");
    let mut val_opts = CxValidationOptions::for_root(&tmp);
    val_opts.allocations = Some(&ledger);
    let _ = validate_cx(&cxs, &val_opts)
        .unwrap_or_else(|errs| panic!("validate_cx failed on {}: {errs:?}", tmp.display()));

    // 2. Verify embedded numerical literals against exact arithmetic (catches `digit-changed`).
    verify_case_literals(&cxs).unwrap_or_else(|errs| {
        panic!("verify_case_literals failed on {}: {errs:?}", tmp.display())
    });

    // 3. Audit due tests against test listing (catches `missing-due-test`).
    let due_rep = audit_due_tests(&present_fns, &milestone, false);
    assert!(
        due_rep.missing_due.is_empty(),
        "missing due test(s): {:?}",
        due_rep.missing_due
    );

    // 4. Seed twice on scratch copy, verify byte-for-byte idempotency, PO-GAUNT-03 join, and BD-025.
    let out1 = seed_tree(&tmp, None)
        .unwrap_or_else(|e| panic!("seed_tree pass 1 failed on {}: {e}", tmp.display()));
    let ctrl_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls 1");
    let ctrl_hash_1 = hash_blob(&ctrl_1).to_hex();

    let out2 = seed_tree(&tmp, None)
        .unwrap_or_else(|e| panic!("seed_tree pass 2 failed on {}: {e}", tmp.display()));
    assert!(out2.is_noop(), "second seeding pass must be a no-op");
    let ctrl_2 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls 2");
    let ctrl_hash_2 = hash_blob(&ctrl_2).to_hex();
    assert_eq!(ctrl_hash_1, ctrl_hash_2);

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join_tree failed: {:?}", join.findings);

    let (findings, _) = SeedFindings::load(&tmp).expect("load findings");
    for id in PERF_CX_IDS {
        assert!(
            !findings.findings.iter().any(|f| f.entry == id),
            "{id} had unexpected seed finding"
        );
    }

    let gates = GateRegistry::load(&tmp).expect("load gates");
    let ctrl_str = String::from_utf8(ctrl_1).expect("utf-8 controls");
    let validated = load_and_validate(&ctrl_str, CONTROLS_PATH, None, &gates, &ws)
        .unwrap_or_else(|errs| panic!("BD-025 rejected controls: {errs:?}"));

    let cx_hash = hash_blob(&fs::read(tmp.join(COUNTEREXAMPLES_PATH)).expect("read cx")).to_hex();
    let mut landed_rows = 0usize;
    let mut not_yet_rows = 0usize;
    for spec in PERF_CX_TABLE {
        let nc_id = out1
            .seed_map
            .get(spec.id, spec.plant_id)
            .expect("seed_map entry");
        let _ = validated.get(nc_id).expect("validated control");
        let all_landed = spec.tests.iter().all(|t| present_fns.contains(t.fn_stem));
        let test_csv = spec
            .tests
            .iter()
            .map(|t| t.name)
            .collect::<Vec<_>>()
            .join(",");
        if all_landed {
            landed_rows += 1;
            println!(
                "PERF_CX_ROW id={} control={} due={} status=landed tests={test_csv}",
                spec.id, nc_id, spec.due
            );
        } else {
            not_yet_rows += 1;
            println!(
                "PERF_CX_ROW id={} control={} due={} status=not_yet tests={test_csv}",
                spec.id, nc_id, spec.due
            );
        }
    }
    println!(
        "PERF_CX_SUMMARY rows=10 landed={landed_rows} not_yet={not_yet_rows} cx_blake3={cx_hash} ctrl1_blake3={ctrl_hash_1} ctrl2_blake3={ctrl_hash_2}"
    );
}

#![deny(unsafe_code)]

//! Workspace counterexample registry (`N34-CX`, Appendix N.31, §34.3, §34.9, §34.11,
//! §34.14, §38.11, §9 D-9; `GATE-WS-01`, `GATE-WS-02`, `GATE-WS-03`, `GATE-WS-05`,
//! `GATE-AUGUR-06`, `GATE-GAUNT-06`, `GATE-GAUNT-01`; `INV-LEMMA-05`, `INV-WS-02`).
//!
//! Operates strictly on the real workspace registries, real `frob-core` canonical JSON
//! writer/admission reader, live `rustc` compile-error probes, and isolated scratch copies
//! (zero mocks, zero `unsafe`, D0 deterministic, never mutates `Cargo.lock` or tracked files,
//! never deletes files per `AGENTS.md` Rule 6).
//!
//! Named unit tests (`N34-CX` test plan):
//! - `seven_entries_present`
//! - `ids_are_358_to_363`
//! - `every_entry_has_plants_and_gates`
//! - `plants_per_entry`
//! - `every_gate_exists`
//! - `planting_beads_live`
//! - `mutation_plants_use_the_runner_mechanism`
//! - `no_product_binary_carries_a_mutant`
//! - `removing_last_plant_fails_check`
//! - `boundary_is_not_a_control`
//! - `key_order_case`
//! - `block_request_of_one`

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, BlockStatus, RegistryKind, validate as validate_alloc,
    validate_provisional_tags,
};
use frob_conformance::catalogue;
use frob_conformance::control_runner::check_mutation_guard;
use frob_conformance::controls::{
    CONTROLS_PATH, ControlReason, load_and_validate, serialize_controls_file,
};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_FINDINGS_PATH, SEED_MAP_PATH, SeedFindingKind, SeedFindings, join_tree, seed_tree,
    serialize_counterexamples_file, validate as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::reasons::HarnessReason;
use frob_core::canon::write_admitted;
use frob_core::id::hash_blob;
use frob_core::json::{FaultKind, Limits, admit};
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, Counterexample, Counterexamples, KNOWN_ANSWERS_PATH,
    PlanCase,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const IDMAP_PATH: &str = "planning/fable/beads/integration/load_state/main/idmap.json";
const PLAN_TIME_WS_IDS: [&str; 6] = ["CX-358", "CX-359", "CX-360", "CX-361", "CX-362", "CX-363"];
const APPENDED_SLUG: &str = "ws-json-library-map";
const EXPECTED_PLANTS_PER_ENTRY: [usize; 7] = [4, 1, 2, 4, 3, 1, 1];

/// All seven landed `frob-core` mutation features for `CX-358` (`N34-18`) and `CX-361` (`N34-17`).
const LANDED_CORE_MUTANT_FEATURES: [&str; 7] = [
    "writer-no-key-sort",
    "identity-on-raw-bytes",
    "utf16-sort",
    "escape-all-non-ascii",
    "dup-first-wins",
    "dup-last-wins",
    "skip-escape-decode",
];

/// Every mutation feature declared across the 16 controls of `N34-CX` (7 landed + 5 pending).
const ALL_WS_MUTANT_FEATURES: [&str; 12] = [
    "writer-no-key-sort",
    "identity-on-raw-bytes",
    "utf16-sort",
    "escape-all-non-ascii",
    "view-converted-silently",
    "view-has-identity",
    "reader-ignores-unknown",
    "dup-first-wins",
    "dup-last-wins",
    "skip-escape-decode",
    "shared-canonicalizer-drops-field",
    "library-map-insertion-order",
];

/// Product binaries checked by `no_product_binary_carries_a_mutant`: `(package_name, bin_name)`.
const PRODUCT_BINARIES: [(&str, &str); 4] = [
    ("frob-cli", "frob"),
    ("frobd", "frobd"),
    ("frob-mcp", "frob-mcp"),
    ("frob-cert", "frob-verify"),
];

fn real_workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("locate workspace root")
}

fn active_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_N34_CX_ROOT")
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
        .join("frob-n34-cx")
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

fn copy_registry_tree(src: &Path, dst: &Path, include_allocations: bool) {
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
    if include_allocations {
        let s = src.join(ALLOCATIONS_PATH);
        if s.is_file() {
            let d = dst.join(ALLOCATIONS_PATH);
            if let Some(parent) = d.parent() {
                fs::create_dir_all(parent).expect("mkdir parent");
            }
            fs::copy(&s, &d).expect("copy allocations.toml");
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

/// Resolve the issued CX identifier for `N34-CX`'s appended `ws-json-library-map` entry
/// directly from `allocations.toml` (never hardcoding an unissued number).
fn issued_appended_cx_id(ledger: &AllocationLedger) -> String {
    let blocks = ledger.issued_blocks_for_owner(RegistryKind::Cx, "N34-CX");
    assert_eq!(
        blocks.len(),
        1,
        "expected exactly one issued CX block for N34-CX in allocations.toml, got {blocks:?}"
    );
    let blk = blocks[0];
    assert_eq!(blk.count, 1, "N34-CX block count must be 1");
    let first = blk.first.expect("issued N34-CX block must have first");
    assert_eq!(blk.last, Some(first), "N34-CX block of 1 has first == last");
    RegistryKind::Cx.format_id(first)
}

/// Return all seven `N34-CX` rows in canonical order (`CX-358..=CX-363`, then the appended entry).
fn workspace_rows(cxs: &Counterexamples, appended_id: &str) -> Vec<Counterexample> {
    let mut out = Vec::with_capacity(7);
    for id in PLAN_TIME_WS_IDS {
        let row = cxs
            .get(id)
            .expect("missing plan-time Workspace CX entry in counterexamples.toml");
        out.push(row.clone());
    }
    let appended = cxs
        .get(appended_id)
        .expect("missing issued appended Workspace CX entry in counterexamples.toml");
    out.push(appended.clone());
    out
}

/// Verify that every Workspace plant states an observable defect (never a passing boundary
/// such as `"the test passes"`), and that every gate named in `rule_ids` or `plant.gates`
/// exists in `gates.toml`.
fn audit_workspace_rows(rows: &[Counterexample], gates: &GateRegistry) -> Result<(), Vec<String>> {
    let mut errs = Vec::new();
    for row in rows {
        if row.plant.is_empty() {
            errs.push(format!("plant-missing: {} declares zero plants", row.id));
        }
        for rid in &row.rule_ids {
            if rid.starts_with("GATE-") && gates.get(rid).is_none() {
                errs.push(format!(
                    "unknown-gate: {} rule_ids names unknown gate `{rid}`",
                    row.id
                ));
            }
        }
        for p in &row.plant {
            let exp = p.expect.as_deref().unwrap_or("").trim();
            let exp_l = exp.to_ascii_lowercase();
            if exp.is_empty()
                || exp_l == "the test passes"
                || exp_l.starts_with("the test passes")
                || exp_l == "passes"
                || exp_l == "test passes"
            {
                errs.push(format!(
                    "boundary-not-control: {} plant `{}` has boundary-pass expectation `{exp}`",
                    row.id, p.id
                ));
            }
            if let Some(pgates) = &p.gates {
                if pgates.is_empty() {
                    errs.push(format!(
                        "no-gate: {} plant `{}` has empty gates",
                        row.id, p.id
                    ));
                }
                for gid in pgates {
                    if gates.get(gid).is_none() {
                        errs.push(format!(
                            "unknown-gate: {} plant `{}` names unknown gate `{gid}`",
                            row.id, p.id
                        ));
                    }
                }
            } else {
                errs.push(format!(
                    "no-gate: {} plant `{}` missing explicit gates list",
                    row.id, p.id
                ));
            }
        }
    }
    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

/// Extract `[features]` entries (feature name -> implied feature list) from a `Cargo.toml`.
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
            let rhs = v.trim();
            let inner = rhs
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

/// Find the workspace manifest path for a package name (`crates/<pkg>/Cargo.toml`,
/// `apps/<pkg>/Cargo.toml`, or `surface/<pkg>/Cargo.toml`).
fn find_pkg_manifest(root: &Path, pkg: &str) -> Option<PathBuf> {
    for sub in ["crates", "apps", "surface"] {
        let candidate = root.join(sub).join(pkg).join("Cargo.toml");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Expected per-plant metadata table for all 16 `N34-CX` controls:
/// `(cx_id_or_slug, plant_id, kind, expected_sorted_gates, landed_now)`.
fn expected_plant_spec(
    appended_id: &str,
) -> Vec<(&str, &'static str, ControlKind, Vec<&'static str>, bool)> {
    vec![
        (
            "CX-358",
            "N34-18:writer-no-key-sort",
            ControlKind::Mutation,
            vec!["GATE-WS-02", "GATE-WS-05"],
            true,
        ),
        (
            "CX-358",
            "N34-18:identity-on-raw-bytes",
            ControlKind::Mutation,
            vec!["GATE-WS-05"],
            true,
        ),
        (
            "CX-358",
            "N34-18:utf16-sort",
            ControlKind::Mutation,
            vec!["GATE-WS-05"],
            true,
        ),
        (
            "CX-358",
            "N34-18:escape-all-non-ascii",
            ControlKind::Mutation,
            vec!["GATE-WS-05"],
            true,
        ),
        (
            "CX-359",
            "N34-18:debug-render-identity",
            ControlKind::PlantedInput,
            vec!["GATE-WS-02"],
            false,
        ),
        (
            "CX-360",
            "N34-24:view-converted-silently",
            ControlKind::Mutation,
            vec!["GATE-WS-02"],
            false,
        ),
        (
            "CX-360",
            "N34-19:view-has-identity",
            ControlKind::Mutation,
            vec!["GATE-WS-02"],
            false,
        ),
        (
            "CX-361",
            "N34-22:reader-ignores-unknown",
            ControlKind::Mutation,
            vec!["GATE-WS-02"],
            false,
        ),
        (
            "CX-361",
            "N34-17:dup-first-wins",
            ControlKind::Mutation,
            vec!["GATE-WS-05"],
            true,
        ),
        (
            "CX-361",
            "N34-17:dup-last-wins",
            ControlKind::Mutation,
            vec!["GATE-GAUNT-06", "GATE-WS-05"],
            true,
        ),
        (
            "CX-361",
            "N34-17:skip-escape-decode",
            ControlKind::Mutation,
            vec!["GATE-WS-05"],
            true,
        ),
        (
            "CX-362",
            "N34-25:cert-depends-on-core",
            ControlKind::PlantedInput,
            vec!["GATE-WS-03"],
            true,
        ),
        (
            "CX-362",
            "N34-25:cert-pasted-function",
            ControlKind::PlantedInput,
            vec!["GATE-WS-03"],
            true,
        ),
        (
            "CX-362",
            "N25b-05:shared-canonicalizer-drops-field",
            ControlKind::Mutation,
            vec!["GATE-AUGUR-06", "GATE-WS-03"],
            false,
        ),
        (
            "CX-363",
            "N34p4-01:edge-against-rank",
            ControlKind::PlantedInput,
            vec!["GATE-WS-01"],
            true,
        ),
        (
            appended_id,
            "N34-21:library-map-insertion-order",
            ControlKind::Mutation,
            vec!["GATE-WS-05"],
            false,
        ),
    ]
}

// ============================================================================
// 1. Named Unit Tests from N34-CX Test Plan (12 tests)
// ============================================================================

#[test]
fn seven_entries_present() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load live counterexamples.toml");
    let ledger = AllocationLedger::load(&ws).expect("load live allocations.toml");
    let mut opts = CxValidationOptions::for_root(&ws);
    opts.allocations = Some(&ledger);
    let report = validate_cx(&cxs, &opts).expect("live counterexamples.toml validates cleanly");

    let ws_ch = report
        .chapters
        .iter()
        .find(|c| c.chapter == "Workspace")
        .expect("Workspace chapter present");
    assert!(!ws_ch.pending, "Workspace chapter must not be pending");
    assert_eq!(ws_ch.present, 6);
    assert_eq!(ws_ch.bead, "N34-CX");
    assert!(
        !report.pending_beads.iter().any(|b| b == "N34-CX"),
        "N34-CX must no longer be pending"
    );

    let appended_id = issued_appended_cx_id(&ledger);
    let rows = workspace_rows(&cxs, &appended_id);
    assert_eq!(rows.len(), 7);

    // The 7th entry resolves both by issued CX number and by slug `ws-json-library-map`.
    let by_slug = cxs
        .get(APPENDED_SLUG)
        .expect("appended entry resolves by slug");
    assert_eq!(by_slug.id, appended_id);
    assert_eq!(by_slug.slug.as_deref(), Some(APPENDED_SLUG));

    for row in &rows {
        assert!(row.numeric, "{} must have numeric = true", row.id);
        assert_eq!(row.plan_case, PlanCase::Numbers, "{} plan_case", row.id);
        assert!(
            row.case_supplied_by.is_empty(),
            "{} case_supplied_by",
            row.id
        );
        assert!(row.same_as.is_empty(), "{} same_as", row.id);
        assert_eq!(row.label, "DESIGN", "{} label", row.id);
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
}

#[test]
fn ids_are_358_to_363() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load live counterexamples.toml");
    let ws_plan_ids: Vec<&str> = cxs
        .all()
        .iter()
        .filter(|r| {
            r.id.strip_prefix("CX-")
                .and_then(|s| s.parse::<u64>().ok())
                .is_some_and(|n| (358..=363).contains(&n))
        })
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(ws_plan_ids, PLAN_TIME_WS_IDS);

    // Negative append-only checks: reusing or renumbering CX-358..CX-363 fails load/validation.
    let plan_rows: Vec<Counterexample> = PLAN_TIME_WS_IDS
        .iter()
        .map(|id| cxs.get(id).expect("plan-time row").clone())
        .collect();

    let mut dup_rows = plan_rows.clone();
    dup_rows[1].id = "CX-358".to_owned();
    let dup_raw = serialize_counterexamples_file(&dup_rows);
    let dup_err = Counterexamples::parse_str(&dup_raw, COUNTEREXAMPLES_PATH)
        .expect_err("reused CX-358 must fail parse");
    assert!(
        dup_err.to_string().contains("duplicate id"),
        "expected duplicate id error, got {dup_err}"
    );

    let mut ooo_rows = plan_rows.clone();
    ooo_rows[1].id = "CX-370".to_owned();
    let ooo_raw = serialize_counterexamples_file(&ooo_rows);
    let ooo_err = Counterexamples::parse_str(&ooo_raw, COUNTEREXAMPLES_PATH)
        .expect_err("out-of-order renumbered CX-359 -> CX-370 must fail parse");
    assert!(
        ooo_err.to_string().contains("out-of-order"),
        "expected out-of-order error, got {ooo_err}"
    );

    let mut renum_rows = plan_rows;
    let mut moved = renum_rows.remove(1);
    moved.id = "CX-370".to_owned();
    renum_rows.push(moved);
    let renum_raw = serialize_counterexamples_file(&renum_rows);
    let renum_cxs = Counterexamples::parse_str(&renum_raw, COUNTEREXAMPLES_PATH)
        .expect("parse sorted renumbered rows");
    let allocs = subset_allocations(&ws);
    let sub_opts = CxValidationOptions {
        allocations: Some(&allocs),
        ..CxValidationOptions::for_root(&ws)
    };
    let renum_errs =
        validate_cx(&renum_cxs, &sub_opts).expect_err("renumbered CX-359 -> CX-370 must fail");
    assert!(
        renum_errs
            .iter()
            .any(|e| e.reason == HarnessReason::CxCountMismatch),
        "expected cx-count-mismatch on renumbering, got {renum_errs:?}"
    );
}

#[test]
fn every_entry_has_plants_and_gates() {
    let ws = real_workspace_root();
    let (live_cxs, _) = Counterexamples::load(&ws).expect("load live counterexamples.toml");
    let ledger = AllocationLedger::load(&ws).expect("load live allocations.toml");
    let gates = GateRegistry::load(&ws).expect("load live gates.toml");
    let appended_id = issued_appended_cx_id(&ledger);
    let rows = workspace_rows(&live_cxs, &appended_id);

    audit_workspace_rows(&rows, &gates).expect("all 7 Workspace rows pass plant/gate audit");

    // Verify Round-4 Review Notes applied cleanly:
    // Note 1: CX-361 plant 4 uses `{"a":1,"\u0061":2}` (escape duplicate), CX-437 built by N34-21, CX-363 by N34p4-01.
    let cx361 = live_cxs.get("CX-361").expect("CX-361");
    let p4_expect = cx361.plant[3].expect.as_deref().unwrap_or("");
    assert!(
        p4_expect.contains(r#"{"a":1,"\u0061":2}"#),
        "Round-4 Note 1: CX-361 plant 4 must use escaped duplicate example, got `{p4_expect}`"
    );
    let cx363 = live_cxs.get("CX-363").expect("CX-363");
    assert_eq!(cx363.plant[0].id, "N34p4-01:edge-against-rank");
    let cx_app = live_cxs.get(&appended_id).expect("appended entry");
    assert_eq!(cx_app.plant[0].id, "N34-21:library-map-insertion-order");
    // Note 2: CX-361 plant 3 (dup-last-wins) includes GATE-GAUNT-06 alongside GATE-WS-05.
    let p3_gates = cx361.plant[2].gates.as_deref().unwrap_or(&[]);
    assert!(
        p3_gates.iter().any(|g| g == "GATE-WS-05") && p3_gates.iter().any(|g| g == "GATE-GAUNT-06"),
        "Round-4 Note 2: dup-last-wins must list GATE-WS-05 and GATE-GAUNT-06, got {p3_gates:?}"
    );

    // Seed an isolated scratch copy twice and verify strict byte-for-byte idempotency,
    // PO-GAUNT-03 join pass, zero findings, BD-025 pass, and exact 16 controls.
    let tmp = scratch_dir("every_entry_plants_gates");
    copy_registry_tree(&ws, &tmp, true);

    let out1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    assert!(out1.validation.is_ok(), "{:?}", out1.validation.errors);
    let ctrl_bytes_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls");
    let map_bytes_1 = fs::read(tmp.join(SEED_MAP_PATH)).expect("read seeded map");

    let out2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    assert!(out2.is_noop(), "second seeding pass must be a no-op");
    assert_eq!(
        fs::read(tmp.join(CONTROLS_PATH)).expect("re-read controls"),
        ctrl_bytes_1
    );
    assert_eq!(
        fs::read(tmp.join(SEED_MAP_PATH)).expect("re-read seed_map"),
        map_bytes_1
    );

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join findings: {:?}", join.findings);

    let (findings, _) = SeedFindings::load(&tmp).expect("load seed_findings.toml");
    let ws_id_set: BTreeSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    for f in &findings.findings {
        assert!(
            !ws_id_set.contains(f.entry.as_str()),
            "Workspace entry {} must not appear in seed_findings.toml: {f:?}",
            f.entry
        );
    }

    let ctrl_raw = fs::read_to_string(tmp.join(CONTROLS_PATH)).expect("read controls.toml");
    let validated = load_and_validate(&ctrl_raw, CONTROLS_PATH, None, &gates, &ws)
        .unwrap_or_else(|errs| panic!("BD-025 rejected seeded controls: {errs:?}"));

    let specs = expected_plant_spec(&appended_id);
    assert_eq!(specs.len(), 16);
    let mut total_ws_controls = 0usize;
    for (cx_id, plant_id, exp_kind, exp_gates, _landed) in &specs {
        let nc_id = out1
            .seed_map
            .get(cx_id, plant_id)
            .unwrap_or_else(|| panic!("missing seed_map entry for ({cx_id}, {plant_id})"));
        let ctrl = validated
            .get(nc_id)
            .unwrap_or_else(|| panic!("missing seeded control {nc_id} for ({cx_id}, {plant_id})"));
        assert_eq!(ctrl.seed, *cx_id);
        assert_eq!(ctrl.kind, *exp_kind, "{cx_id}/{plant_id} kind");
        let mut got_gates = ctrl.gate.clone();
        got_gates.sort();
        let exp_owned: Vec<String> = exp_gates.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(got_gates, exp_owned, "{cx_id}/{plant_id} gates");
        total_ws_controls += 1;
    }
    assert_eq!(total_ws_controls, 16);
}

#[test]
fn plants_per_entry() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    let appended_id = issued_appended_cx_id(&ledger);
    let rows = workspace_rows(&cxs, &appended_id);

    let observed: Vec<usize> = rows.iter().map(|r| r.plant.len()).collect();
    assert_eq!(observed, EXPECTED_PLANTS_PER_ENTRY);
    assert_eq!(observed.iter().sum::<usize>(), 16);

    // Verify seeding materializes exact per-entry control counts (never collapsing multi-plant rows).
    let tmp = scratch_dir("plants_per_entry");
    copy_registry_tree(&ws, &tmp, true);
    let out = seed_tree(&tmp, None).expect("seed_tree");
    let seeded_counts: Vec<usize> = rows
        .iter()
        .map(|r| out.controls.iter().filter(|c| c.seed == r.id).count())
        .collect();
    assert_eq!(seeded_counts, EXPECTED_PLANTS_PER_ENTRY);
}

#[test]
fn every_gate_exists() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    let gates = GateRegistry::load(&ws).expect("load gates.toml");
    let appended_id = issued_appended_cx_id(&ledger);
    let rows = workspace_rows(&cxs, &appended_id);

    let mut touched = BTreeSet::new();
    for row in &rows {
        for rid in &row.rule_ids {
            if rid.starts_with("GATE-") {
                assert!(
                    gates.get(rid).is_some(),
                    "{} references unknown gate `{rid}`",
                    row.id
                );
                touched.insert(rid.clone());
            }
        }
        for p in &row.plant {
            for gid in p.gates.as_deref().unwrap_or(&[]) {
                assert!(
                    gates.get(gid).is_some(),
                    "{} plant `{}` references unknown gate `{gid}`",
                    row.id,
                    p.id
                );
                touched.insert(gid.clone());
            }
        }
    }
    for req in [
        "GATE-WS-01",
        "GATE-WS-02",
        "GATE-WS-03",
        "GATE-WS-05",
        "GATE-AUGUR-06",
        "GATE-GAUNT-06",
    ] {
        assert!(
            touched.contains(req),
            "expected gate {req} among N34-CX gates"
        );
    }

    // Negative check: planting an unknown gate GATE-WS-999 is rejected by audit, seeder, and BD-025.
    let mut bad_rows = rows;
    bad_rows[5].rule_ids = vec!["GATE-WS-999".to_owned()];
    bad_rows[5].plant[0].gates = Some(vec!["GATE-WS-999".to_owned()]);
    let errs = audit_workspace_rows(&bad_rows, &gates).expect_err("unknown gate must fail audit");
    assert!(
        errs.iter()
            .any(|e| e.contains("unknown-gate") && e.contains("GATE-WS-999")),
        "expected unknown-gate diagnostic, got {errs:?}"
    );

    let tmp = scratch_dir("unknown_gate");
    copy_registry_tree(&ws, &tmp, true);
    let mut all_rows = cxs.all().to_vec();
    let cx363 = all_rows
        .iter_mut()
        .find(|r| r.id == "CX-363")
        .expect("CX-363");
    cx363.rule_ids = vec!["GATE-WS-999".to_owned()];
    cx363.plant[0].gates = Some(vec!["GATE-WS-999".to_owned()]);
    fs::write(
        tmp.join(COUNTEREXAMPLES_PATH),
        serialize_counterexamples_file(&all_rows),
    )
    .expect("write mutated CX-363");
    let out = seed_tree(&tmp, None).expect("seeding records rule-without-gate finding");
    assert!(
        out.findings
            .findings
            .iter()
            .any(|f| f.entry == "CX-363" && f.reason == SeedFindingKind::RuleWithoutGate),
        "unknown gate on CX-363 must produce rule-without-gate finding, got {:?}",
        out.findings.findings
    );
}

#[test]
fn planting_beads_live() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    let idmap = fs::read_to_string(ws.join(IDMAP_PATH)).expect("read idmap.json");
    let appended_id = issued_appended_cx_id(&ledger);
    let rows = workspace_rows(&cxs, &appended_id);

    let mut live_beads = BTreeSet::new();
    for row in &rows {
        for p in &row.plant {
            let (bead, suffix) =
                p.id.split_once(':')
                    .unwrap_or_else(|| panic!("{} plant `{}` missing `:`", row.id, p.id));
            assert!(
                !suffix.is_empty(),
                "{} plant `{}` empty suffix",
                row.id,
                p.id
            );
            let key = format!("\"{bead}\":");
            assert!(
                idmap.lines().any(|line| line.trim().starts_with(&key)),
                "{} planting bead `{bead}` missing from {IDMAP_PATH}",
                row.id
            );
            live_beads.insert(bead.to_owned());
        }
    }

    // Confirm all 9 distinct planting beads (with Round-4 notes N34p4-01 and N34-21 applied).
    for expected in [
        "N34-17", "N34-18", "N34-19", "N34-21", "N34-22", "N34-24", "N34-25", "N34p4-01", "N25b-05",
    ] {
        assert!(
            live_beads.contains(expected),
            "expected planting bead `{expected}` among {live_beads:?}"
        );
    }

    // Confirm landed N34-25 fixture manifests exist in tree and match CX-362 plant ids.
    for (dir_name, expected_id) in [
        ("cert-depends-on-core", "N34-25:cert-depends-on-core"),
        ("cert-pasted-function", "N34-25:cert-pasted-function"),
    ] {
        let p = ws
            .join("crates/xtask/tests/fixtures/cert-plants")
            .join(dir_name)
            .join("plant.toml");
        let text = fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("missing landed N34-25 fixture {}: {e}", p.display()));
        assert!(
            text.contains(&format!("id = \"{expected_id}\"")),
            "fixture {} must carry {expected_id}",
            p.display()
        );
    }
}

#[test]
fn mutation_plants_use_the_runner_mechanism() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    let appended_id = issued_appended_cx_id(&ledger);
    let rows = workspace_rows(&cxs, &appended_id);

    // Every mutation plant specifies `<crate>/<feature>` matching its plant suffix.
    for row in &rows {
        for p in &row.plant {
            let kind = p.kind.unwrap_or(row.control_kind);
            if kind != ControlKind::Mutation {
                continue;
            }
            let (_, suffix) = p.id.split_once(':').expect("plant id has :");
            let feat = p
                .feature
                .as_deref()
                .expect("mutation plant declares feature");
            let (crate_name, feat_name) = feat.split_once('/').unwrap_or_else(|| {
                panic!(
                    "{} plant `{}` feature `{feat}` must use crate/feature form",
                    row.id, p.id
                )
            });
            assert!(!crate_name.is_empty());
            assert_eq!(
                feat_name, suffix,
                "{} plant `{}` feature name mismatch",
                row.id, p.id
            );
        }
    }

    // All 7 landed frob-core mutation defects are registered in frob-core/src/planted.rs,
    // selected under the single `planted` feature (absent from default), and fail to compile
    // via compile_error! both without `gauntlet-mutations` and under release (`-O`).
    let core_toml = fs::read_to_string(ws.join("crates/frob-core/Cargo.toml"))
        .expect("read frob-core Cargo.toml");
    let features = parse_cargo_features(&core_toml);
    let default_feats = features.get("default").cloned().unwrap_or_default();
    let planted_deps = features
        .get("planted")
        .expect("frob-core/Cargo.toml must declare `planted`");
    assert!(
        planted_deps.iter().any(|d| d == "gauntlet-mutations")
            && planted_deps.iter().any(|d| d == "conformance"),
        "frob-core `planted` feature must imply conformance and gauntlet-mutations: {planted_deps:?}"
    );
    assert!(
        !default_feats.iter().any(|d| d == "planted"),
        "`planted` must never appear in default"
    );
    let core_catalog =
        frob_conformance::control_runner::load_crate_planted_catalog(&ws, "frob-core")
            .expect("load frob-core planted catalog");
    for feat in LANDED_CORE_MUTANT_FEATURES {
        assert!(
            core_catalog.contains(feat),
            "frob-core/src/planted.rs must list landed plant defect `{feat}`"
        );
        assert!(
            !default_feats.iter().any(|d| d == feat),
            "landed plant defect `{feat}` must never appear in default"
        );
    }

    let core_lib = ws.join("crates/frob-core/src/lib.rs");
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let out_dir = scratch_dir("rustc_gauntlet_guard");

    // 1. Without `gauntlet-mutations`: compile_error! fires immediately.
    let no_gm = Command::new(&rustc)
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--crate-name",
            "frob_core_no_gm_probe",
            "--cfg",
            "feature=\"planted\"",
            "--out-dir",
        ])
        .arg(&out_dir)
        .arg(&core_lib)
        .output()
        .expect("invoke rustc without gauntlet-mutations");
    let stderr_no_gm = String::from_utf8_lossy(&no_gm.stderr);
    assert!(
        !no_gm.status.success(),
        "frob-core with feature `planted` alone MUST fail to compile"
    );
    assert!(
        stderr_no_gm.contains("require `gauntlet-mutations`"),
        "feature `planted` without gauntlet-mutations must trigger compile_error!, stderr:\n{stderr_no_gm}"
    );

    // 2. Under release (`-O`, no debug_assertions) even WITH `gauntlet-mutations`: compile_error! fires.
    let rel = Command::new(&rustc)
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--crate-name",
            "frob_core_release_probe",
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
        .expect("invoke rustc release guard probe");
    let stderr_rel = String::from_utf8_lossy(&rel.stderr);
    assert!(
        !rel.status.success(),
        "frob-core with feature `planted` under -O MUST fail to compile"
    );
    assert!(
        stderr_rel.contains("forbidden in release builds"),
        "feature `planted` under -O must trigger release compile_error!, stderr:\n{stderr_rel}"
    );
}

#[test]
fn no_product_binary_carries_a_mutant() {
    let ws = real_workspace_root();

    // 1. Workspace-wide static mutation guard (N38b-04) audits all manifests and binaries.
    let guard_rep = check_mutation_guard(&ws, false).expect("check_mutation_guard");
    assert!(
        guard_rep.is_ok(),
        "workspace mutation guard failed:\n{}",
        guard_rep
            .violations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );

    // 2. Inspect every present product binary (`frob`, `frobd`, `frob-mcp`, `frob-verify`)
    //    via `cargo tree -p <pkg> -e features,no-dev --locked --offline` (never mutating Cargo.lock)
    //    and static manifest feature verification.
    let mut checked_present = 0usize;
    for (pkg, bin_name) in PRODUCT_BINARIES {
        let Some(manifest_path) = find_pkg_manifest(&ws, pkg) else {
            continue;
        };
        checked_present += 1;
        let manifest = fs::read_to_string(&manifest_path).expect("read binary Cargo.toml");
        let feats = parse_cargo_features(&manifest);
        let default_feats = feats.get("default").cloned().unwrap_or_default();
        for forbidden in ALL_WS_MUTANT_FEATURES
            .iter()
            .chain(["planted", "gauntlet-mutations", "conformance"].iter())
        {
            assert!(
                !default_feats.iter().any(|d| d.contains(forbidden)),
                "product binary `{bin_name}` ({pkg}) default features must never enable `{forbidden}`"
            );
        }

        let tree_out = Command::new("cargo")
            .current_dir(&ws)
            .args([
                "tree",
                "-p",
                pkg,
                "-e",
                "features,no-dev",
                "--locked",
                "--offline",
            ])
            .output()
            .expect("invoke cargo tree");
        if tree_out.status.success() {
            let stdout = String::from_utf8_lossy(&tree_out.stdout);
            for forbidden in ALL_WS_MUTANT_FEATURES
                .iter()
                .chain(["planted", "gauntlet-mutations", "conformance"].iter())
            {
                let token = format!("feature \"{forbidden}\"");
                assert!(
                    !stdout.contains(&token),
                    "product binary `{bin_name}` ({pkg}) carries forbidden `{token}` in cargo tree:\n{stdout}"
                );
            }
        } else {
            // Only tolerate an unpinned sibling moving ahead of Cargo.lock on a dev host;
            // never strip `--locked` (which would mutate Cargo.lock in the checkout).
            let stderr = String::from_utf8_lossy(&tree_out.stderr);
            assert!(
                stderr.contains("cannot update the lock file"),
                "unexpected `cargo tree` failure for `{bin_name}` ({pkg}):\n{stderr}"
            );
        }
    }
    assert!(
        checked_present >= 2,
        "expected at least frob-cli (frob) and frob-cert (frob-verify) in workspace, checked {checked_present}"
    );
}

#[test]
fn removing_last_plant_fails_check() {
    let ws = real_workspace_root();
    let (live_cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    let gates = GateRegistry::load(&ws).expect("load gates.toml");
    let appended_id = issued_appended_cx_id(&ledger);

    // 1. Remove the sole plant of CX-363 -> fails BOTH catalogue validator (`plant-missing`) and workspace audit.
    let mut rows = live_cxs.all().to_vec();
    let cx363 = rows.iter_mut().find(|r| r.id == "CX-363").expect("CX-363");
    cx363.plant.clear();
    let mutated_raw = serialize_counterexamples_file(&rows);
    let mutated_cxs = Counterexamples::parse_str(&mutated_raw, COUNTEREXAMPLES_PATH)
        .expect("parse plant-dropped catalogue");

    let mut opts = CxValidationOptions::for_root(&ws);
    opts.allocations = Some(&ledger);
    let val_errs =
        validate_cx(&mutated_cxs, &opts).expect_err("dropping CX-363's last plant must fail");
    assert!(
        val_errs
            .iter()
            .any(|e| e.entry == "CX-363" && e.reason == HarnessReason::PlantMissing),
        "expected plant-missing on CX-363, got {val_errs:?}"
    );

    let ws_rows = workspace_rows(&mutated_cxs, &appended_id);
    let audit_errs =
        audit_workspace_rows(&ws_rows, &gates).expect_err("audit must reject zero-plant CX-363");
    assert!(
        audit_errs
            .iter()
            .any(|e| e.contains("plant-missing") && e.contains("CX-363")),
        "expected plant-missing naming CX-363, got {audit_errs:?}"
    );

    // 2. Removing all 4 plants of CX-358 also fails with `plant-missing`.
    let mut rows2 = live_cxs.all().to_vec();
    let cx358 = rows2.iter_mut().find(|r| r.id == "CX-358").expect("CX-358");
    cx358.plant.clear();
    let mutated2 = Counterexamples::parse_str(
        &serialize_counterexamples_file(&rows2),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse CX-358 plant-dropped");
    let val_errs2 =
        validate_cx(&mutated2, &opts).expect_err("dropping all 4 plants of CX-358 must fail");
    assert!(
        val_errs2
            .iter()
            .any(|e| e.entry == "CX-358" && e.reason == HarnessReason::PlantMissing),
        "expected plant-missing on CX-358, got {val_errs2:?}"
    );

    // Dropping CX-362's plants (`GATE-WS-03` auditor-independence row) must fail independently
    // with PlantMissing naming CX-362 (never cross-credited from CX-363).
    let mut rows3 = live_cxs.all().to_vec();
    let cx362 = rows3.iter_mut().find(|r| r.id == "CX-362").expect("CX-362");
    assert!(
        cx362.rule_ids.iter().any(|r| r == "GATE-WS-03"),
        "CX-362 must own GATE-WS-03"
    );
    cx362.plant.clear();
    let mutated3 = Counterexamples::parse_str(
        &serialize_counterexamples_file(&rows3),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse CX-362 plant-dropped");
    let val_errs3 =
        validate_cx(&mutated3, &opts).expect_err("dropping all plants of CX-362 must fail");
    assert!(
        val_errs3
            .iter()
            .any(|e| e.entry == "CX-362" && e.reason == HarnessReason::PlantMissing),
        "expected plant-missing on CX-362, got {val_errs3:?}"
    );
}

#[test]
fn boundary_is_not_a_control() {
    let ws = real_workspace_root();
    let (live_cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    let gates = GateRegistry::load(&ws).expect("load gates.toml");
    let appended_id = issued_appended_cx_id(&ledger);

    // 1. Scratch plant whose expected observation is "the test passes" (a boundary, not a defect)
    //    is rejected both by workspace audit and by BD-025 controls::load_and_validate.
    let mut rows = workspace_rows(&live_cxs, &appended_id);
    rows[1].plant[0].expect = Some("the test passes".to_owned());
    let audit_errs = audit_workspace_rows(&rows, &gates)
        .expect_err("expect = \"the test passes\" must be rejected");
    assert!(
        audit_errs
            .iter()
            .any(|e| e.contains("boundary-not-control") && e.contains("CX-359")),
        "expected boundary-not-control on CX-359, got {audit_errs:?}"
    );

    // Seed the mutated scratch copy and verify BD-025 rejects the seeded control.
    let tmp = scratch_dir("boundary_not_control");
    copy_registry_tree(&ws, &tmp, true);
    let mut all_rows = live_cxs.all().to_vec();
    let cx359 = all_rows
        .iter_mut()
        .find(|r| r.id == "CX-359")
        .expect("CX-359");
    cx359.plant[0].expect = Some("the test passes".to_owned());
    fs::write(
        tmp.join(COUNTEREXAMPLES_PATH),
        serialize_counterexamples_file(&all_rows),
    )
    .expect("write boundary-plant CX-359");
    let seeded = seed_tree(&tmp, None).expect("seed boundary plant");
    let ctrl_raw = serialize_controls_file(&seeded.controls);
    let bd025_errs = load_and_validate(&ctrl_raw, CONTROLS_PATH, None, &gates, &ws)
        .expect_err("BD-025 must reject control with expect = \"the test passes\"");
    assert!(
        bd025_errs
            .iter()
            .any(|f| f.reason == ControlReason::DefectOrExpectEmpty),
        "expected DefectOrExpectEmpty for \"the test passes\", got {bd025_errs:?}"
    );

    // 2. Also verify BD-025 Rule 5 (`boundary-not-control`): a planted-input control restating
    //    a product boundary refusal without `removed_check` is rejected with BoundaryNotControl.
    //    Use CX-359 (`N34-18:debug-render-identity`), a planted-input row with `removed_check`
    //    that no known-answer row shares (unlike CX-363, whose plant is shared with KA-784).
    let mut all_rows2 = live_cxs.all().to_vec();
    let cx359_r5 = all_rows2
        .iter_mut()
        .find(|r| r.id == "CX-359")
        .expect("CX-359");
    assert!(
        cx359_r5.plant[0]
            .removed_check
            .as_deref()
            .is_some_and(|check| !check.trim().is_empty()),
        "CX-359 must name the check before the Rule 5 plant removes it"
    );
    cx359_r5.plant[0].removed_check = None;
    cx359_r5.plant[0].expect = Some("request is refused at the limit".to_owned());
    let tmp2 = scratch_dir("boundary_rule5");
    copy_registry_tree(&ws, &tmp2, true);
    fs::write(
        tmp2.join(COUNTEREXAMPLES_PATH),
        serialize_counterexamples_file(&all_rows2),
    )
    .expect("write rule5 boundary plant");
    let seeded2 = seed_tree(&tmp2, None).expect("seed rule5 plant");
    let ctrl_raw2 = serialize_controls_file(&seeded2.controls);
    let bd025_errs2 = load_and_validate(&ctrl_raw2, CONTROLS_PATH, None, &gates, &ws)
        .expect_err("BD-025 Rule 5 must reject boundary refusal without removed_check");
    assert!(
        bd025_errs2
            .iter()
            .any(|f| f.reason == ControlReason::BoundaryNotControl),
        "expected BoundaryNotControl, got {bd025_errs2:?}"
    );
}

#[test]
fn key_order_case() {
    // Hand-checkable CX-358 case on live `frob-core::json` + `frob-core::canon` + `frob-core::id`.
    let raw_ba = br#"{"b":1,"a":2}"#;
    let raw_ab = br#"{"a":2,"b":1}"#;
    let raw_ws = b"{ \"b\" : 1 , \"a\" : 2 }\n";

    // Hashing raw bytes as written yields distinct digests (the CX-358 shortcut).
    assert_ne!(hash_blob(raw_ba), hash_blob(raw_ab));
    assert_ne!(hash_blob(raw_ba), hash_blob(raw_ws));

    // Canonical writer produces identical bytes `{"a":2,"b":1}` and identical digest.
    let adm_ba = admit(raw_ba, &Limits::default()).expect("admit ba");
    let adm_ab = admit(raw_ab, &Limits::default()).expect("admit ab");
    let adm_ws = admit(raw_ws, &Limits::default()).expect("admit ws");
    let canon_ba = write_admitted(&adm_ba).expect("canon ba");
    let canon_ab = write_admitted(&adm_ab).expect("canon ab");
    let canon_ws = write_admitted(&adm_ws).expect("canon ws");

    assert_eq!(canon_ba.as_bytes(), raw_ab);
    assert_eq!(canon_ab.as_bytes(), raw_ab);
    assert_eq!(canon_ws.as_bytes(), raw_ab);
    assert_eq!(
        hash_blob(canon_ba.as_bytes()),
        hash_blob(canon_ab.as_bytes())
    );
    assert_eq!(
        hash_blob(canon_ba.as_bytes()),
        hash_blob(canon_ws.as_bytes())
    );

    // CX-361 live duplicate-member checks (plain duplicate + Round-4 Note 1 escaped duplicate).
    let plain_dup = admit(
        br#"{"wheel_radius_mm": 60, "wheel_radius_mm": 75}"#,
        &Limits::default(),
    )
    .expect_err("plain duplicate member must be refused");
    assert_eq!(plain_dup.kind, FaultKind::DuplicateMember);

    let esc_dup = admit(br#"{"a":1,"\u0061":2}"#, &Limits::default())
        .expect_err("escape-equivalent duplicate member must be refused");
    assert_eq!(esc_dup.kind, FaultKind::DuplicateMember);
}

#[test]
fn block_request_of_one() {
    let ws = real_workspace_root();
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    let alloc_rep = validate_alloc(&ledger, ALLOCATIONS_PATH).expect("allocations.toml validates");
    assert!(
        alloc_rep
            .cx_blocks
            .iter()
            .any(|b| b.owner == "N34-CX" && b.count == 1 && b.status == BlockStatus::Filled),
        "expected filled N34-CX block of 1 in alloc report: {alloc_rep:?}"
    );

    let blocks = ledger.issued_blocks_for_owner(RegistryKind::Cx, "N34-CX");
    assert_eq!(blocks.len(), 1);
    let blk = blocks[0];
    assert_eq!(blk.count, 1);
    assert_eq!(blk.status, BlockStatus::Filled);
    assert_eq!(blk.milestone.as_deref(), Some("M0"));
    assert_eq!(blk.tags, vec![APPENDED_SLUG.to_owned()]);
    assert_eq!(blk.section, "§34.9");

    // Live workspace has zero past-due provisional tags at M0 (slug on numbered CX row is exempt).
    validate_provisional_tags(&ws, &ledger, "M0", &[]).unwrap_or_else(|v| {
        panic!("live workspace has provisional-tag-past-due violations: {v:?}")
    });

    // Negative check: leaving `ws-json-library-map` as the entry's `id` at M0 fails both
    // Counterexamples::load and validate_provisional_tags with ProvisionalTagPastDue.
    let issued_id = issued_appended_cx_id(&ledger);
    let tmp = scratch_dir("stale_tag_m0");
    copy_registry_tree(&ws, &tmp, true);
    let cx_path = tmp.join(COUNTEREXAMPLES_PATH);
    let orig_cx = fs::read_to_string(&cx_path).expect("read scratch cx");
    let needle = format!("id = \"{issued_id}\"");
    assert!(orig_cx.contains(&needle));
    let stale_cx = orig_cx.replacen(&needle, &format!("id = \"{APPENDED_SLUG}\""), 1);
    fs::write(&cx_path, stale_cx).expect("write stale-tag cx");

    assert!(
        Counterexamples::load(&tmp).is_err(),
        "unnumbered tag as id must fail Counterexamples::load"
    );
    let tag_errs = validate_provisional_tags(&tmp, &ledger, "M0", &[])
        .expect_err("stale provisional tag at M0 must fail validate_provisional_tags");
    assert!(
        tag_errs
            .iter()
            .any(|v| v.tag == APPENDED_SLUG && v.reason == HarnessReason::ProvisionalTagPastDue),
        "expected ProvisionalTagPastDue for {APPENDED_SLUG}, got {tag_errs:?}"
    );
}

// ============================================================================
// 2. Per-Row Registry Bindings (`std_test_lint`: `cx_358_*` .. `cx_363_*`, `cx_437_*`)
//    (Note: no `fn` name uses the provisional tag `ws_json_library_map` per N38a-40 Rule 5.)
// ============================================================================

#[test]
fn cx_358_canonical_writer_plants_and_key_order() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-358").expect("CX-358");
    assert_eq!(row.plant.len(), 4);
    assert_eq!(row.control_kind, ControlKind::Mutation);
    assert!(row.rule_ids.iter().any(|r| r == "GATE-WS-02"));
    assert!(row.rule_ids.iter().any(|r| r == "GATE-WS-05"));
    let ids: Vec<&str> = row.plant.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "N34-18:writer-no-key-sort",
            "N34-18:identity-on-raw-bytes",
            "N34-18:utf16-sort",
            "N34-18:escape-all-non-ascii",
        ]
    );
}

#[test]
fn cx_359_debug_render_identity_planted_input() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-359").expect("CX-359");
    assert_eq!(row.plant.len(), 1);
    assert_eq!(row.control_kind, ControlKind::PlantedInput);
    assert_eq!(row.plant[0].id, "N34-18:debug-render-identity");
    assert!(
        row.plant[0]
            .removed_check
            .as_deref()
            .is_some_and(|s| !s.is_empty())
    );
    assert!(row.rule_ids.iter().any(|r| r == "GATE-WS-02"));
}

#[test]
fn cx_360_view_has_no_identity_plants() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-360").expect("CX-360");
    assert_eq!(row.plant.len(), 2);
    assert_eq!(row.control_kind, ControlKind::Mutation);
    assert_eq!(row.plant[0].id, "N34-24:view-converted-silently");
    assert_eq!(row.plant[1].id, "N34-19:view-has-identity");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-WS-02"));
}

#[test]
fn cx_361_unknown_and_duplicate_member_plants() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-361").expect("CX-361");
    assert_eq!(row.plant.len(), 4);
    assert_eq!(row.control_kind, ControlKind::Mutation);
    let ids: Vec<&str> = row.plant.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "N34-22:reader-ignores-unknown",
            "N34-17:dup-first-wins",
            "N34-17:dup-last-wins",
            "N34-17:skip-escape-decode",
        ]
    );
    assert!(row.rule_ids.iter().any(|r| r == "GATE-GAUNT-06"));
}

#[test]
fn cx_362_checker_independence_plants_and_live_fixtures() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-362").expect("CX-362");
    assert_eq!(row.plant.len(), 3);
    assert_eq!(row.plant[0].id, "N34-25:cert-depends-on-core");
    assert_eq!(row.plant[1].id, "N34-25:cert-pasted-function");
    assert_eq!(row.plant[2].id, "N25b-05:shared-canonicalizer-drops-field");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-WS-03"));
    assert!(row.rule_ids.iter().any(|r| r == "GATE-AUGUR-06"));
    assert!(row.rule_ids.iter().any(|r| r == "INV-LEMMA-05"));
    assert!(row.rule_ids.iter().any(|r| r == "INV-WS-02"));
}

#[test]
fn cx_363_intra_layer_rank_order_plant() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let row = cxs.get("CX-363").expect("CX-363");
    assert_eq!(row.plant.len(), 1);
    assert_eq!(row.control_kind, ControlKind::PlantedInput);
    assert_eq!(row.plant[0].id, "N34p4-01:edge-against-rank");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-WS-01"));
    assert!(row.rule_ids.iter().any(|r| r == "L-1"));
}

#[test]
fn cx_437_json_library_map_appended_entry() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load cxs");
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    let issued_id = issued_appended_cx_id(&ledger);
    assert_eq!(issued_id, "CX-437");
    let row = cxs.get("CX-437").expect("CX-437");
    assert_eq!(row.slug.as_deref(), Some(APPENDED_SLUG));
    assert_eq!(row.plant.len(), 1);
    assert_eq!(row.plant[0].id, "N34-21:library-map-insertion-order");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-WS-05"));
    assert!(row.rule_ids.iter().any(|r| r == "D-9"));
}

// ============================================================================
// 3. Ignored E2E Driver Invoked by `scripts/e2e/registry_n34_cx.sh`
// ============================================================================

#[test]
#[ignore = "E2E driver invoked explicitly by scripts/e2e/registry_n34_cx.sh"]
#[allow(clippy::print_stdout)]
fn e2e_n34_cx_verify_and_seed() {
    let ws = active_root();
    let plant = env::var("FROB_N34_CX_PLANT").unwrap_or_default();

    let tmp = scratch_dir("e2e_n34_cx");
    copy_registry_tree(&ws, &tmp, true);

    let ledger = AllocationLedger::load(&tmp).expect("load scratch allocations.toml");
    let gates = GateRegistry::load(&tmp).expect("load scratch gates.toml");
    let appended_id = issued_appended_cx_id(&ledger);

    match plant.as_str() {
        "drop-plant" => {
            let (cxs, _) = Counterexamples::load(&tmp).expect("load cxs");
            let mut rows = cxs.all().to_vec();
            let cx363 = rows.iter_mut().find(|r| r.id == "CX-363").expect("CX-363");
            cx363.plant.clear();
            fs::write(
                tmp.join(COUNTEREXAMPLES_PATH),
                serialize_counterexamples_file(&rows),
            )
            .expect("write drop-plant");
        }
        "drop-plant-ws03" => {
            let (cxs, _) = Counterexamples::load(&tmp).expect("load cxs");
            let mut rows = cxs.all().to_vec();
            let cx362 = rows.iter_mut().find(|r| r.id == "CX-362").expect("CX-362");
            cx362.plant.clear();
            fs::write(
                tmp.join(COUNTEREXAMPLES_PATH),
                serialize_counterexamples_file(&rows),
            )
            .expect("write drop-plant-ws03");
        }
        "unknown-gate" => {
            let (cxs, _) = Counterexamples::load(&tmp).expect("load cxs");
            let mut rows = cxs.all().to_vec();
            let cx363 = rows.iter_mut().find(|r| r.id == "CX-363").expect("CX-363");
            cx363.rule_ids = vec!["GATE-WS-999".to_owned()];
            cx363.plant[0].gates = Some(vec!["GATE-WS-999".to_owned()]);
            fs::write(
                tmp.join(COUNTEREXAMPLES_PATH),
                serialize_counterexamples_file(&rows),
            )
            .expect("write unknown-gate");
        }
        "boundary-plant" => {
            let (cxs, _) = Counterexamples::load(&tmp).expect("load cxs");
            let mut rows = cxs.all().to_vec();
            let cx359 = rows.iter_mut().find(|r| r.id == "CX-359").expect("CX-359");
            cx359.plant[0].expect = Some("the test passes".to_owned());
            fs::write(
                tmp.join(COUNTEREXAMPLES_PATH),
                serialize_counterexamples_file(&rows),
            )
            .expect("write boundary-plant");
        }
        "stale-tag" => {
            let cx_path = tmp.join(COUNTEREXAMPLES_PATH);
            let orig = fs::read_to_string(&cx_path).expect("read cx");
            let stale = orig.replacen(
                &format!("id = \"{appended_id}\""),
                &format!("id = \"{APPENDED_SLUG}\""),
                1,
            );
            fs::write(&cx_path, stale).expect("write stale-tag");
        }
        "" => {}
        other => panic!("unknown FROB_N34_CX_PLANT `{other}`"),
    }

    // 1. Validate provisional tags at M0 (catches `stale-tag`).
    validate_provisional_tags(&tmp, &ledger, "M0", &[])
        .unwrap_or_else(|v| panic!("provisional-tag-past-due on {}: {v:?}", tmp.display()));

    // 2. Parse & validate counterexamples catalogue (catches `drop-plant` and `stale-tag`).
    let (cxs, _) = Counterexamples::load(&tmp)
        .unwrap_or_else(|e| panic!("Counterexamples::load failed on {}: {e}", tmp.display()));
    let mut val_opts = CxValidationOptions::for_root(&tmp);
    val_opts.allocations = Some(&ledger);
    let _ = validate_cx(&cxs, &val_opts)
        .unwrap_or_else(|errs| panic!("validate_cx failed on {}: {errs:?}", tmp.display()));

    // 3. Audit Workspace plant rows (catches `drop-plant`, `unknown-gate`, `boundary-plant`).
    let ws_rows = workspace_rows(&cxs, &appended_id);
    audit_workspace_rows(&ws_rows, &gates).unwrap_or_else(|errs| {
        panic!("audit_workspace_rows failed on {}: {errs:?}", tmp.display())
    });

    // 4. Run seeding twice on scratch copy and verify D0 byte-for-byte idempotency, join, and BD-025.
    let out1 = seed_tree(&tmp, None)
        .unwrap_or_else(|e| panic!("seed_tree pass 1 failed on {}: {e}", tmp.display()));
    let ctrl_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls 1");
    let ctrl_hash_1 = hash_blob(&ctrl_1).to_hex();

    let out2 = seed_tree(&tmp, None)
        .unwrap_or_else(|e| panic!("seed_tree pass 2 failed on {}: {e}", tmp.display()));
    assert!(out2.is_noop(), "second seeding pass must be a no-op");
    let ctrl_2 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls 2");
    let ctrl_hash_2 = hash_blob(&ctrl_2).to_hex();
    assert_eq!(
        ctrl_hash_1, ctrl_hash_2,
        "second seeding changed controls.toml"
    );

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join_tree failed: {:?}", join.findings);

    let (findings, _) = SeedFindings::load(&tmp).expect("load findings");
    let ws_ids: BTreeSet<&str> = ws_rows.iter().map(|r| r.id.as_str()).collect();
    let ws_findings: Vec<_> = findings
        .findings
        .iter()
        .filter(|f| ws_ids.contains(f.entry.as_str()))
        .collect();
    assert!(
        ws_findings.is_empty(),
        "Workspace entries had unexpected seed findings: {ws_findings:?}"
    );

    let ctrl_str = String::from_utf8(ctrl_1).expect("utf-8 controls");
    let validated = load_and_validate(&ctrl_str, CONTROLS_PATH, None, &gates, &ws)
        .unwrap_or_else(|errs| panic!("BD-025 rejected controls on {}: {errs:?}", tmp.display()));

    // 5. Report status of all 16 Workspace controls (landed vs stale pending planting beads).
    let cx_hash = hash_blob(&fs::read(tmp.join(COUNTEREXAMPLES_PATH)).expect("read cx")).to_hex();
    let specs = expected_plant_spec(&appended_id);
    let mut caught_count = 0usize;
    let mut stale_count = 0usize;
    let missed_count = 0usize;
    for (cx_id, plant_id, _kind, exp_gates, landed) in &specs {
        let nc_id = out1
            .seed_map
            .get(cx_id, plant_id)
            .expect("seed_map has control");
        let _ = validated.get(nc_id).expect("validated control exists");
        let (bead, _) = plant_id.split_once(':').expect("plant id has :");
        let gate_csv = exp_gates.join(",");
        if *landed {
            caught_count += 1;
            println!(
                "WS_CX_CONTROL seed={cx_id} control={nc_id} plant={plant_id} bead={bead} gates={gate_csv} status=landed"
            );
        } else {
            stale_count += 1;
            println!(
                "WS_CX_STALE seed={cx_id} control={nc_id} plant={plant_id} bead={bead} gates={gate_csv} status=stale"
            );
        }
    }
    assert_eq!(caught_count + stale_count + missed_count, 16);
    println!(
        "WS_CX_SUMMARY entries=7 plants=16 landed={caught_count} stale={stale_count} missed={missed_count} cx_blake3={cx_hash} ctrl1_blake3={ctrl_hash_1} ctrl2_blake3={ctrl_hash_2}"
    );
}

#![deny(unsafe_code)]

//! PO-GAUNT-03 completeness join suite (`N38b-05`, §38.14, `GATE-GAUNT-01`).
//!
//! Run: `cargo test -p frob-conformance --test seed_join`
//! Supports `FROB_SEED_ROOT` / `FROB_CONFORMANCE_ROOT` so `scripts/e2e/seed_controls.sh`
//! executes the exact same join on both the live repository and planted scratch copies.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, JoinOptions, RISKS_PATH, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_MAP_PATH, SeedMap, join_tree, seed_tree, workspace_root,
};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, Controls, KNOWN_ANSWERS_PATH, RELATIONS_PATH,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base.join("frob-n38b05").join(format!(
        "seed_join-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn write_rel(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).expect("mkdir");
    }
    fs::write(&p, body.as_bytes()).expect("write file");
}

fn build_seeded_scratch(label: &str) -> PathBuf {
    let ws = scratch_dir(label);
    let gates_toml = r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-01"
claim = "known-answer"
claim_id = "INV-GAUNT-02"
section = "38.15"
threshold = "every pass gate has a caught control"
milestone = "M0"
tier = ["G0:host"]
controls = []

[[gate]]
id = "GATE-MARROW-01"
claim = "known-answer"
claim_id = "PO-MARROW-01"
section = "13.10"
threshold = "marrow laws hold"
milestone = "M0"
tier = ["G0:host"]
controls = []

[[gate]]
id = "GATE-MARROW-04"
claim = "known-answer"
claim_id = "GATE-MARROW-04"
section = "13.10"
threshold = "marrow mutations caught"
milestone = "M0"
tier = ["G0:host"]
controls = []
"#;
    let cx_toml = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "skip safety check"
case = "safety check fails with 1"
numeric = true
plan_case = "numbers"
rule = "GATE-GAUNT-01"
rule_ids = ["GATE-GAUNT-01"]
defined_in = "§37"
label = "DESIGN"
control_kind = "mutation"
plant = [
  { id = "N37-CX:p1", target = "frob-safety::p1", defect = "defect p1", expect = "p1 fails with 1" },
  { id = "N37-CX:p2", target = "frob-safety::p2", defect = "defect p2", expect = "p2 fails with 2" }
]
"#;
    let ka_toml = r#"schema = "frob.gauntlet.known-answers/1"

[[ka]]
id = "KA-244"
section = "§13"
owner = "GATE-MARROW-01"
fixture = "marrow-pair"
same_as = ""
case = "Marrow adjoint pairing"
truth = { kind = "exact", value = 0 }
tolerance = { kind = "exact" }
tier = "G0"
sites = ["host"]
control = { text = "N13-18:M1 (flip sign); N13-18:M2 (transpose) caught by GATE-MARROW-04", nc = [] }
derivation = "docs/derivations/marrow.md"
label = "DESIGN"
due = "M1"
printed = ""
slug = ""
"#;
    write_rel(&ws, GATES_PATH, gates_toml);
    write_rel(&ws, COUNTEREXAMPLES_PATH, cx_toml);
    write_rel(&ws, KNOWN_ANSWERS_PATH, ka_toml);
    seed_tree(&ws, None).expect("seed scratch workspace");
    ws
}

// ============================================================================
// 1. PO-GAUNT-03 clean-tree join (live tree or FROB_SEED_ROOT scratch copy)
// ============================================================================

#[test]
fn join_no_unmatched_row() {
    // 1. When FROB_SEED_ROOT / FROB_CONFORMANCE_ROOT is set (E2E clean & planted runs),
    //    run the join DIRECTLY against that directory with zero auto-seeding so every
    //    planted omission (`unmatched-seed`, `orphan-control`, `rule-without-gate`) fails!
    //    When unset (standalone unit-test run on the live checkout), clone the live repo's
    //    real registries into a scratch tree, seed twice (asserting D0 idempotency), and
    //    verify the PO-GAUNT-03 join passes with zero unmatched rows.
    let explicit_root = env::var_os("FROB_SEED_ROOT")
        .or_else(|| env::var_os("FROB_CONFORMANCE_ROOT"))
        .filter(|v| !v.is_empty());

    let root = if explicit_root.is_some() {
        workspace_root()
    } else {
        let src = workspace_root();
        let ws = scratch_dir("live_seeded_join");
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
            "crates/frob-conformance/registry/pilots.toml",
            "crates/frob-conformance/registry/constructions.toml",
            "crates/frob-conformance/registry/bets.toml",
            "crates/frob-conformance/registry/obligations.toml",
            "registries/decisions.toml",
            "registries/refusals.toml",
            "registries/invariants.toml",
        ] {
            let from = src.join(rel);
            if from.is_file() {
                let to = ws.join(rel);
                if let Some(parent) = to.parent() {
                    fs::create_dir_all(parent).expect("mkdir");
                }
                fs::copy(&from, &to).expect("copy live registry");
            }
        }
        #[cfg(unix)]
        for dir_rel in ["docs", "receipts"] {
            let from = src.join(dir_rel);
            let to = ws.join(dir_rel);
            if from.is_dir() && !to.exists() {
                std::os::unix::fs::symlink(&from, &to).expect("symlink read-only support dir");
            }
        }
        let _ = seed_tree(&ws, None).expect("seed live scratch pass 1");
        let r2 = seed_tree(&ws, None).expect("seed live scratch pass 2");
        assert!(r2.is_noop(), "second seeding pass must be a strict no-op");
        ws
    };

    let report = join_tree(&root, JoinOptions::default()).expect("run join_tree");
    #[allow(clippy::print_stdout)]
    {
        print!("{}", report.format_summary());
    }
    assert!(
        report.is_ok(),
        "PO-GAUNT-03 join failed on {}:\n{}",
        root.display(),
        report.format_summary()
    );

    // 2. Seeded multi-plant synthetic tree under strict mode (no pending chapter exemptions).
    let ws = build_seeded_scratch("clean");
    let syn_report = join_tree(
        &ws,
        JoinOptions {
            allow_pending_chapter_seeds: false,
        },
    )
    .expect("join synthetic tree");
    assert!(
        syn_report.is_ok(),
        "synthetic seeded tree must pass join:\n{}",
        syn_report.format_summary()
    );
    assert_eq!(syn_report.cx_join_rows, 2);
    assert_eq!(syn_report.ka_join_rows, 2);
    assert_eq!(syn_report.controls_checked, 4);
}

// ============================================================================
// 2. Negative controls on the join
// ============================================================================

#[test]
fn join_catches_missing_control() {
    // (a) Drop one seed-map row -> `unmatched-seed`.
    let ws_drop = build_seeded_scratch("drop_seed_row");
    let sm = SeedMap::load(&ws_drop).expect("load seed_map").0;
    let mut reduced = SeedMap::default();
    for entry in sm.all() {
        if !(entry.seed == "CX-384" && entry.plant == "N37-CX:p2") {
            reduced.insert(entry.seed, entry.plant, entry.nc);
        }
    }
    write_rel(&ws_drop, SEED_MAP_PATH, &reduced.to_canonical_toml());
    let rep_drop = join_tree(
        &ws_drop,
        JoinOptions {
            allow_pending_chapter_seeds: false,
        },
    )
    .expect("join after drop");
    assert!(
        rep_drop.has_reason(HarnessReason::UnmatchedSeed),
        "dropping one seed-map row of multi-plant entry must fail unmatched-seed: {rep_drop:?}"
    );

    // (b) Remove one control from controls.toml -> `unmatched-seed`.
    let ws_rm = build_seeded_scratch("remove_control");
    let ctrls = Controls::load(&ws_rm).expect("load controls").0;
    let kept: Vec<_> = ctrls
        .all()
        .iter()
        .filter(|c| c.target != "frob-safety::p2")
        .cloned()
        .collect();
    write_rel(
        &ws_rm,
        CONTROLS_PATH,
        &frob_conformance::controls::serialize_controls_file(&kept),
    );
    let rep_rm = join_tree(
        &ws_rm,
        JoinOptions {
            allow_pending_chapter_seeds: false,
        },
    )
    .expect("join after control removal");
    assert!(
        rep_rm.has_reason(HarnessReason::UnmatchedSeed),
        "removing one plant's control must fail unmatched-seed: {rep_rm:?}"
    );

    // (c) Add an orphan control naming missing CX-999 -> `orphan-control`.
    let ws_orphan = build_seeded_scratch("orphan");
    let mut ctrl_text = fs::read_to_string(ws_orphan.join(CONTROLS_PATH)).expect("read");
    ctrl_text.push_str(
        r#"
[[control]]
id = "NC-9999"
seed = "CX-999"
gate = ["GATE-GAUNT-01"]
kind = "mutation"
target = "frob-core::orphan"
defect = "orphan defect"
expect = "fails 1"
feature = "cx-999"
"#,
    );
    write_rel(&ws_orphan, CONTROLS_PATH, &ctrl_text);
    let rep_orphan = join_tree(
        &ws_orphan,
        JoinOptions {
            allow_pending_chapter_seeds: false,
        },
    )
    .expect("join with orphan");
    assert!(
        rep_orphan.has_reason(HarnessReason::OrphanControl),
        "orphan control must fail orphan-control: {rep_orphan:?}"
    );
}

#[test]
fn join_catches_missing_gate() {
    let ws = build_seeded_scratch("missing_gate");
    // Remove GATE-MARROW-04 from gates.toml -> KA-244 controls referencing it fail `rule-without-gate`.
    let gates_raw = fs::read_to_string(ws.join(GATES_PATH)).expect("read gates");
    let cut = gates_raw
        .find("[[gate]]\nid = \"GATE-MARROW-04\"")
        .expect("find GATE-MARROW-04");
    write_rel(&ws, GATES_PATH, &gates_raw[..cut]);

    let rep = join_tree(
        &ws,
        JoinOptions {
            allow_pending_chapter_seeds: false,
        },
    )
    .expect("join with missing gate");
    assert!(
        rep.has_reason(HarnessReason::RuleWithoutGate),
        "missing gate must fail rule-without-gate: {rep:?}"
    );
}

#[test]
fn join_resolves_other_seed_forms() {
    let ws = build_seeded_scratch("other_seed_forms");

    // Populate auxiliary registries for every non-CX/KA seed form admitted by BD-025.
    write_rel(
        &ws,
        RISKS_PATH,
        r#"schema = "frob.risk/1"

[[risk]]
id = "RISK-07"
title = "synthetic risk 7"
"#,
    );
    write_rel(
        &ws,
        RELATIONS_PATH,
        r#"schema = "frob.gauntlet.relations/1"

[[relation]]
id = "MR-01"
statement = "synthetic relation"
source = ["C-01"]
sites = ["host"]
compare = "exact"
mutation = { name = "m1", text = "flip", control = "NC-0901", feature = "mr-01" }
entry = "mr_01_test"
owner = "N38a-14"
due = "M0"
"#,
    );
    write_rel(
        &ws,
        CERTIFIERS_PATH,
        r#"schema = "frob.gauntlet.certifiers/1"

[[certifier]]
id = "CERT-07"
"#,
    );
    write_rel(
        &ws,
        SAFETY_CATALOGUE_PATH,
        r#"schema = "frob.gauntlet.safety/1"

[[safety]]
id = "SAFE-X01"
"#,
    );
    // Ensure INV-GAUNT-02 and PO-MARROW-01 are in rule_gates.toml (already derived from gates.toml).
    let rg_raw = fs::read_to_string(ws.join(RULE_GATES_PATH)).expect("read rule_gates");
    assert!(rg_raw.contains("INV-GAUNT-02"));
    assert!(rg_raw.contains("PO-MARROW-01"));

    // Append controls of all other seed forms manually (as their owning beads do, NOT the seeder).
    let other_controls = r#"
[[control]]
id = "NC-0900"
seed = "RISK-07"
gate = ["GATE-GAUNT-01"]
kind = "planted-input"
target = "N41-32:risk-07"
defect = "planted risk-07 signal"
expect = "risk-07 detector fires"
fixture = "fixtures/risk07.toml"

[[control]]
id = "NC-0901"
seed = "MR-01"
gate = ["GATE-GAUNT-01"]
kind = "mutation"
target = "frob-core::rel"
defect = "relation mutant"
expect = "MR-01 fails"
feature = "mr-01"

[[control]]
id = "NC-0902"
seed = "CERT-07"
gate = ["GATE-GAUNT-01"]
kind = "planted-input"
target = "frob-cert::check"
defect = "bad certificate"
expect = "CERT-07 fails"
fixture = "fixtures/cert07.toml"

[[control]]
id = "NC-0903"
seed = "INV-GAUNT-02"
gate = ["GATE-GAUNT-01"]
kind = "planted-input"
target = "frob-conformance::controls::check_registry"
defect = "no control pass"
expect = "fails with no-control"
fixture = "fixtures/inv02.toml"

[[control]]
id = "NC-0904"
seed = "PO-MARROW-01"
gate = ["GATE-MARROW-01"]
kind = "planted-input"
target = "frob-lie::po"
defect = "broken obligation"
expect = "PO-MARROW-01 fails"
fixture = "fixtures/po01.toml"

[[control]]
id = "NC-0905"
seed = "SAFE-X01"
gate = ["GATE-GAUNT-01"]
kind = "planted-input"
target = "frob-safety::s1"
defect = "unsafe action"
expect = "SAFE-X01 refuses"
fixture = "fixtures/safe01.toml"

[[control]]
id = "NC-0906"
seed = "GATE-GAUNT-01"
gate = ["GATE-GAUNT-01"]
kind = "planted-input"
target = "frob-conformance::controls::check_registry"
defect = "gate check defect"
expect = "GATE-GAUNT-01 fails"
fixture = "fixtures/gate01.toml"
"#;
    let mut ctrl_text = fs::read_to_string(ws.join(CONTROLS_PATH)).expect("read controls");
    ctrl_text.push_str(other_controls);
    write_rel(&ws, CONTROLS_PATH, &ctrl_text);

    // 1. Re-running the seeding tool must write NO new RISK-/MR-/CERT-/INV-/PO-/SAFE-X/GATE-
    //    records and must rewrite NONE of NC-0900..NC-0906!
    let before = Controls::load(&ws).expect("load before").0;
    let seed_out = seed_tree(&ws, None).expect("re-seed with non-CX/KA controls");
    assert!(
        seed_out.newly_allocated_controls.is_empty(),
        "seeding tool must write no non-CX/KA control"
    );
    let after = Controls::load(&ws).expect("load after").0;
    for id in [
        "NC-0900", "NC-0901", "NC-0902", "NC-0903", "NC-0904", "NC-0905", "NC-0906",
    ] {
        assert_eq!(
            before.get(id),
            after.get(id),
            "seeding tool must never rewrite `{id}`"
        );
    }

    // 2. Join passes with all seven non-CX/KA seed forms resolved!
    let rep_ok = join_tree(
        &ws,
        JoinOptions {
            allow_pending_chapter_seeds: false,
        },
    )
    .expect("join with all seed forms");
    assert!(
        rep_ok.is_ok(),
        "all admitted seed forms must resolve:\n{}",
        rep_ok.format_summary()
    );

    // 3. Remove RISK-07 from registries/risks.toml -> NC-0900 becomes `orphan-control`!
    write_rel(&ws, RISKS_PATH, "schema = \"frob.risk/1\"\n");
    let rep_missing_risk = join_tree(
        &ws,
        JoinOptions {
            allow_pending_chapter_seeds: false,
        },
    )
    .expect("join without RISK-07");
    assert!(
        rep_missing_risk
            .findings
            .iter()
            .any(|f| f.record == "NC-0900" && f.reason == HarnessReason::OrphanControl),
        "missing RISK-07 must fail orphan-control on NC-0900: {rep_missing_risk:?}"
    );
}

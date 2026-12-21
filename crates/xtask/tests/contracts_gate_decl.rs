//! Integration tests for `[[gate]]` declaration blocks in `contract.toml` (`N34x-02`).
//!
//! Synthetic scratch workspaces live under
//! `${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-AzureCarp/` and are never deleted (AGENTS.md Rule 6).
//! Every test exercises `frob_core::contract::read_gate_decls` and `xtask::check_contracts`
//! through real workspace metadata and registry files.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_core::contract::{GateDecl, GateRole, read_gate_decls, render_gate_decl_toml};
use xtask::check_contracts::{
    CheckContractsOptions, REQUIRED_CONTRACT_SECTIONS, RULE_CONTRACT_GATE_DECL_DUPLICATE,
    RULE_CONTRACT_GATE_DECL_NOT_CITED, RULE_CONTRACT_GATE_DECL_NUMBER,
    RULE_CONTRACT_GATE_DECL_SCHEMA, RULE_CONTRACT_GATE_DECL_STRAY_FILE,
    RULE_CONTRACT_GATE_DECL_UNKNOWN, check_contracts, check_contracts_with_options,
};
use xtask::check_unsafe::DOORWAY_SITES;
use xtask::crate_map::CRATE_MAP;
use xtask::metadata::WorkspaceRoot;
use xtask::report::FactValue;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/xtask sits two levels below repo root")
        .to_path_buf()
}

fn make_scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = base
        .join("frob-AzureCarp")
        .join(format!("xtask-gate-decl-{label}-{ts}-{pid}-{n}"));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write synthetic fixture file");
}

fn full_contract_md(name: &str) -> String {
    let mut s = format!("# `{name}` Contract (synthetic)\n\n");
    for &sec in REQUIRED_CONTRACT_SECTIONS {
        s.push_str(&format!("## {sec}\n\nSynthetic text for {sec}.\n\n"));
    }
    s
}

fn seed_registries(root: &Path) {
    write_file(
        &root.join("registries/refusals.toml"),
        "schema = \"frob.refusals/1\"\n\
         \n\
         [[refusal]]\n\
         code = \"FROB-REF-802\"\n\
         meaning = \"Invalid arguments\"\n\
         defined_in = \"§32\"\n\
         exit = 3\n\
         retry = \"after-change\"\n\
         repairs = [\"Fix arguments\"]\n\
         raised_by = [\"BD-005\"]\n",
    );
    write_file(
        &root.join("registries/gates.toml"),
        "schema = \"frob.gates/1\"\n\
         \n\
         [[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         kind = \"convergence\"\n\
         claim = \"known-answer\"\n\
         claim_id = \"GATE-TRAC-01\"\n\
         section = \"18.17\"\n\
         threshold = \"exact\"\n\
         milestone = \"M1\"\n\
         tier = [\"G0:host\"]\n\
         controls = [\"NC-0001\"]\n\
         \n\
         [[gate]]\n\
         id = \"GATE-TRAC-02\"\n\
         kind = \"convergence\"\n\
         claim = \"parity\"\n\
         claim_id = \"GATE-TRAC-02\"\n\
         section = \"18.17\"\n\
         threshold = \"parity\"\n\
         milestone = \"M1\"\n\
         tier = [\"G0:host\"]\n\
         controls = [\"NC-0002\"]\n\
         \n\
         [[gate]]\n\
         id = \"GATE-CHRON-03\"\n\
         kind = \"convergence\"\n\
         claim = \"known-answer\"\n\
         claim_id = \"GATE-CHRON-03\"\n\
         section = \"29.20\"\n\
         threshold = \"exact\"\n\
         milestone = \"M1\"\n\
         tier = [\"G0:host\"]\n\
         controls = [\"NC-0003\"]\n\
         \n\
         [[gate]]\n\
         id = \"KILL-FILM\"\n\
         kind = \"kill\"\n\
         section = \"18.17\"\n\
         trigger = \"film law fails\"\n\
         fallback = \"static cards\"\n\
         decided = \"M3\"\n\
         mode = \"exit\"\n\
         reads = [\"GATE-TRAC-01\"]\n\
         \n\
         [[gate]]\n\
         id = \"KILL-DR\"\n\
         kind = \"kill\"\n\
         section = \"29.20\"\n\
         trigger = \"rho_ep below 0.7\"\n\
         fallback = \"paired label only\"\n\
         decided = \"M3\"\n\
         mode = \"exit\"\n\
         reads = [\"GATE-CHRON-03\"]\n",
    );
}

fn seed_beads_export(root: &Path) {
    write_file(
        &root.join(".beads/issues.jsonl"),
        "{\"id\":\"frob-n25d-07\",\"title\":\"[N25d-07] synthetic carrier bead\",\"external_ref\":\"N25d-07\"}\n\
         {\"id\":\"frob-n18a-01\",\"title\":\"[N18a-01] synthetic traction bead\",\"external_ref\":\"N18a-01\"}\n",
    );
}

/// Seed a synthetic workspace containing `frob-contact` (layer 3, rank 2 in `CRATE_MAP`)
/// with caller-supplied `[crate].gates` and trailing `[[gate]]` blocks.
fn create_contact_workspace(label: &str, cited_gates: &[&str], gate_blocks: &str) -> PathBuf {
    let root = make_scratch_dir(label);
    write_file(
        &root.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n",
    );
    seed_registries(&root);
    seed_beads_export(&root);

    let crate_dir = root.join("crates/frob-contact");
    write_file(
        &crate_dir.join("Cargo.toml"),
        "[package]\n\
         name = \"frob-contact\"\n\
         version = \"0.0.1\"\n\
         edition = \"2024\"\n\
         \n\
         [package.metadata.frob]\n\
         layer = 3\n\
         rank = 2\n",
    );
    write_file(&crate_dir.join("src/lib.rs"), "// synthetic frob-contact\n");
    write_file(
        &crate_dir.join("tests/conformance.rs"),
        "// synthetic conformance test\n",
    );
    write_file(
        &crate_dir.join("CONTRACT.md"),
        &full_contract_md("frob-contact"),
    );

    let cited = cited_gates
        .iter()
        .map(|g| format!("\"{g}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let contract_toml = format!(
        "# synthetic contract.toml\n\
         [crate]\n\
         name = \"frob-contact\"\n\
         layer = 3\n\
         rank = 2\n\
         plane = \"compute\"\n\
         determinism = \"D0\"\n\
         evidence = \"Tested\"\n\
         gates = [{cited}]\n\
         refusals = [\"FROB-REF-802\"]\n\
         \n\
         [budgets]\n\
         wall_ms = 1000\n\
         memory_mib = 128\n\
         \n\
         [safe_mode]\n\
         on_budget = \"reference-path\"\n\
         on_calibration = \"refuse:FROB-REF-802\"\n\
         \n\
         {gate_blocks}\n"
    );
    write_file(&crate_dir.join("contract.toml"), &contract_toml);
    root
}

fn run_core_check(root: &Path) -> xtask::cli::CheckOutcome {
    let roots = vec![WorkspaceRoot::core(root)];
    check_contracts(root, &roots).expect("check_contracts must not fault")
}

/// Normalize line/column spans so two `GateDecl` values from different files can be compared
/// strictly field by field.
fn strip_spans(mut d: GateDecl) -> GateDecl {
    d.line = 0;
    d.column = 0;
    d.chapter.kill_line = None;
    d.chapter.measured_by_lines.clear();
    for c in &mut d.chapter.criteria {
        c.line = 0;
    }
    d
}

#[test]
fn decl_unknown_gate_is_finding() {
    let root = create_contact_workspace(
        "decl-unknown-gate",
        &["GATE-BOGUS-99"],
        "[[gate]]\n\
         id = \"GATE-BOGUS-99\"\n\
         role = \"owner\"\n\
         claim = \"known-answer\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = []\n",
    );
    let out = run_core_check(&root);
    assert!(
        out.findings
            .iter()
            .any(|f| f.rule == RULE_CONTRACT_GATE_DECL_UNKNOWN
                && f.message.contains("GATE-BOGUS-99")),
        "expected `{RULE_CONTRACT_GATE_DECL_UNKNOWN}` for GATE-BOGUS-99, got: {:?}",
        out.findings
    );

    // Also test unknown `measured_by` carrier (neither existing path nor bead in .beads/issues.jsonl).
    let root_carrier = create_contact_workspace(
        "decl-unknown-carrier",
        &["GATE-TRAC-01"],
        "[[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         role = \"owner\"\n\
         claim = \"known-answer\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = []\n\
         measured_by = [\"N99z-99\", \"scripts/e2e/no_such_script.sh\"]\n",
    );
    let out_carrier = run_core_check(&root_carrier);
    let unknown_carrier_findings: Vec<_> = out_carrier
        .findings
        .iter()
        .filter(|f| f.rule == RULE_CONTRACT_GATE_DECL_UNKNOWN)
        .collect();
    assert_eq!(
        unknown_carrier_findings.len(),
        2,
        "both unknown bead key and missing path must raise `{RULE_CONTRACT_GATE_DECL_UNKNOWN}`: {:?}",
        out_carrier.findings
    );
}

#[test]
fn decl_not_cited_is_finding() {
    let root = create_contact_workspace(
        "decl-not-cited",
        &[],
        "[[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         role = \"owner\"\n\
         claim = \"known-answer\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = []\n",
    );
    let out = run_core_check(&root);
    assert_eq!(
        out.findings.len(),
        1,
        "expected exactly one finding, got: {:?}",
        out.findings
    );
    assert_eq!(out.findings[0].rule, RULE_CONTRACT_GATE_DECL_NOT_CITED);
    assert_eq!(out.findings[0].path, "crates/frob-contact/contract.toml");
    assert!(out.findings[0].line.is_some());
}

#[test]
fn cited_owned_gate_without_block_is_finding() {
    let root = create_contact_workspace("cited-without-block", &["GATE-TRAC-01"], "");
    let out = run_core_check(&root);
    assert_eq!(
        out.findings.len(),
        1,
        "expected exactly one finding for cited gate lacking [[gate]] block, got: {:?}",
        out.findings
    );
    assert_eq!(out.findings[0].rule, RULE_CONTRACT_GATE_DECL_NOT_CITED);
    assert!(out.findings[0].message.contains("GATE-TRAC-01"));
}

#[test]
fn decl_duplicate_is_finding() {
    let root = create_contact_workspace(
        "decl-duplicate",
        &["GATE-TRAC-01"],
        "[[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         role = \"owner\"\n\
         claim = \"known-answer\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = []\n\
         \n\
         [[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         role = \"owner\"\n\
         claim = \"known-answer\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = []\n",
    );
    let out = run_core_check(&root);
    assert_eq!(
        out.findings.len(),
        1,
        "expected exactly one duplicate finding, got: {:?}",
        out.findings
    );
    assert_eq!(out.findings[0].rule, RULE_CONTRACT_GATE_DECL_DUPLICATE);
    assert!(out.findings[0].line.is_some());
}

#[test]
fn decl_number_not_exact_is_finding() {
    let root = create_contact_workspace(
        "decl-number-not-exact",
        &["GATE-TRAC-01"],
        "[[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         role = \"owner\"\n\
         claim = \"known-answer\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = [\"1e-3\"]\n",
    );
    let out = run_core_check(&root);
    assert_eq!(
        out.findings.len(),
        1,
        "expected only `{RULE_CONTRACT_GATE_DECL_NUMBER}` (no spurious not-cited), got: {:?}",
        out.findings
    );
    assert_eq!(out.findings[0].rule, RULE_CONTRACT_GATE_DECL_NUMBER);
    assert!(out.findings[0].line.is_some());
}

#[test]
fn stray_file_row_is_finding() {
    let root = create_contact_workspace(
        "stray-file-row",
        &["GATE-TRAC-01"],
        "[[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         role = \"owner\"\n\
         claim = \"known-answer\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = []\n",
    );
    // Comment-only header file reduced after switch-over MUST pass cleanly.
    write_file(
        &root.join("registries/gate_declarations.toml"),
        "# Gate declarations now live in each crate's `contract.toml` (N34x-02).\n",
    );
    let clean = run_core_check(&root);
    assert!(
        clean.findings.is_empty(),
        "header-only gate_declarations.toml must pass, got: {:?}",
        clean.findings
    );

    // Adding an active row afterwards MUST fail `contract.gate-decl-stray-file`.
    write_file(
        &root.join("registries/gate_declarations.toml"),
        "# Gate declarations now live in each crate's `contract.toml` (N34x-02).\n\
         \n\
         [[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         role = \"owner\"\n\
         claim = \"known-answer\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = []\n",
    );
    let out = run_core_check(&root);
    assert_eq!(
        out.findings.len(),
        1,
        "expected one stray-file finding, got: {:?}",
        out.findings
    );
    assert_eq!(out.findings[0].rule, RULE_CONTRACT_GATE_DECL_STRAY_FILE);
    assert_eq!(out.findings[0].path, "registries/gate_declarations.toml");
    assert!(out.findings[0].line.is_some());
}

#[test]
fn criteria_must_match_threshold_numbers() {
    // Mismatching exact strings ("1/2" vs "0.5") MUST fail `contract.gate-decl-number`.
    let bad = create_contact_workspace(
        "criteria-mismatch",
        &["GATE-TRAC-01"],
        "[[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         role = \"owner\"\n\
         claim = \"known-answer\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = [\"0.5\"]\n\
         criteria = [{ quantity = \"residual\", unit = \"N\", op = \"<=\", value = \"1/2\" }]\n",
    );
    let out_bad = run_core_check(&bad);
    assert_eq!(
        out_bad.findings.len(),
        1,
        "expected only `{RULE_CONTRACT_GATE_DECL_NUMBER}`, got: {:?}",
        out_bad.findings
    );
    assert_eq!(out_bad.findings[0].rule, RULE_CONTRACT_GATE_DECL_NUMBER);

    // Matching exact strings ("1/2" == "1/2") MUST pass cleanly.
    let good = create_contact_workspace(
        "criteria-match",
        &["GATE-TRAC-01"],
        "[[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         role = \"owner\"\n\
         claim = \"known-answer\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = [\"1/2\"]\n\
         criteria = [{ quantity = \"residual\", unit = \"N\", op = \"<=\", value = \"1/2\" }]\n",
    );
    let out_good = run_core_check(&good);
    assert!(
        out_good.findings.is_empty(),
        "matching criteria and threshold_numbers must pass, got: {:?}",
        out_good.findings
    );
}

#[test]
fn unknown_kill_reference_is_finding() {
    let root = create_contact_workspace(
        "unknown-kill-ref",
        &["GATE-TRAC-01"],
        "[[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         role = \"owner\"\n\
         claim = \"known-answer\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = []\n\
         kill = \"KILL-DOES-NOT-EXIST\"\n",
    );
    let out = run_core_check(&root);
    assert_eq!(
        out.findings.len(),
        1,
        "expected one unknown kill-gate finding, got: {:?}",
        out.findings
    );
    assert_eq!(out.findings[0].rule, RULE_CONTRACT_GATE_DECL_UNKNOWN);
    assert!(out.findings[0].message.contains("KILL-DOES-NOT-EXIST"));
}

#[test]
fn carrier_beads_is_unknown_key() {
    // `carrier_beads` is forbidden — the one carrier key is `measured_by`.
    let bad = create_contact_workspace(
        "carrier-beads-rejected",
        &["GATE-TRAC-01"],
        "[[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         role = \"owner\"\n\
         claim = \"known-answer\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = []\n\
         carrier_beads = [\"N25d-07\"]\n",
    );
    let out_bad = run_core_check(&bad);
    assert_eq!(
        out_bad.findings.len(),
        1,
        "expected only `{RULE_CONTRACT_GATE_DECL_SCHEMA}` for carrier_beads, got: {:?}",
        out_bad.findings
    );
    assert_eq!(out_bad.findings[0].rule, RULE_CONTRACT_GATE_DECL_SCHEMA);

    // Every chapter-side field of §1b passes cleanly when spelled canonically.
    let good = create_contact_workspace(
        "all-chapter-fields-valid",
        &["GATE-TRAC-01"],
        "[[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         role = \"owner\"\n\
         claim = \"design-comparison\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = [\"1/2\", \"0.001\"]\n\
         criterion = \"Exact contact residual under threshold\"\n\
         criteria = [\n\
           { quantity = \"gap\", unit = \"m\", op = \"<=\", value = \"1/2\", site = \"batch-cpu\" },\n\
           { quantity = \"slip\", unit = \"m/s\", op = \"<\", value = \"0.001\" },\n\
         ]\n\
         measured_by = [\"N25d-07\", \"scripts/e2e/trac.sh\"]\n\
         fixture = \"tests/fixtures/contact\"\n\
         script = \"scripts/e2e/trac.sh\"\n\
         kill = \"KILL-FILM\"\n\
         notes = \"Recorded resolution note\"\n\
         form_hash = \"b3:deadbeef\"\n\
         strata_fixture = \"fixtures/strata/trac_v1\"\n\
         bet = \"BET-12\"\n",
    );
    write_file(&good.join("scripts/e2e/trac.sh"), "#!/usr/bin/env bash\n");
    let out_good = run_core_check(&good);
    assert!(
        out_good.findings.is_empty(),
        "block carrying all ten §1b chapter fields must pass, got: {:?}",
        out_good.findings
    );
}

#[test]
fn migration_preserves_declarations() {
    let root = make_scratch_dir("migration-preserves-decls");
    write_file(
        &root.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n",
    );
    seed_registries(&root);
    seed_beads_export(&root);

    // Legacy interim file carrying 6 rows: 3 convergence gates, 2 kill gates, 1 consumer.
    let legacy_path = root.join("registries/gate_declarations.toml");
    let legacy_toml = "\
# Legacy interim gate declarations file prior to N34x-02 switch-over.

[[gate]]
id = \"GATE-TRAC-01\"
role = \"owner\"
claim = \"known-answer\"
milestone_parts = [\"M1: whole\"]
threshold_numbers = [\"1/2\"]
criteria = [{ quantity = \"err\", unit = \"1\", op = \"<=\", value = \"1/2\" }]
measured_by = [\"N18a-01\"]
kill = \"KILL-FILM\"

[[gate]]
id = \"GATE-TRAC-02\"
role = \"owner\"
claim = \"parity\"
milestone_parts = [\"M1: whole\"]
threshold_numbers = [\"0.0001\"]

[[gate]]
id = \"KILL-FILM\"
role = \"owner\"
trigger = \"film law fails\"
fallback = \"static cards\"
decided = \"M3\"
mode = \"exit\"
reads = [\"GATE-TRAC-01\"]

[[gate]]
id = \"GATE-CHRON-03\"
role = \"owner\"
claim = \"known-answer\"
milestone_parts = [\"M1: whole\"]
threshold_numbers = []

[[gate]]
id = \"KILL-DR\"
role = \"owner\"
trigger = \"rho_ep below 0.7\"
fallback = \"paired label only\"
decided = \"M3\"
mode = \"exit\"
reads = [\"GATE-CHRON-03\"]

[[gate]]
id = \"KILL-DR\"
role = \"consumer\"
";
    write_file(&legacy_path, legacy_toml);

    let legacy_rows = read_gate_decls(&legacy_path).expect("legacy file must read cleanly");
    assert_eq!(legacy_rows.len(), 6);
    assert_eq!(
        legacy_rows
            .iter()
            .filter(|d| d.role == GateRole::Owner && !d.is_kill)
            .count(),
        3
    );
    assert_eq!(
        legacy_rows
            .iter()
            .filter(|d| d.role == GateRole::Owner && d.is_kill)
            .count(),
        2
    );
    assert_eq!(
        legacy_rows
            .iter()
            .filter(|d| d.role == GateRole::Consumer)
            .count(),
        1
    );

    // Partition the 6 rows across 3 scratch crates matching CRATE_MAP (layer, rank):
    // - frob-contact (L3/R2): GATE-TRAC-01, GATE-TRAC-02, KILL-FILM
    // - frob-chronicle (L6/R2): GATE-CHRON-03, KILL-DR (owner)
    // - frob-dyn (L3/R3): KILL-DR (consumer)
    let crate_specs: [(&str, u8, u8, &str, Vec<&GateDecl>); 3] = [
        (
            "frob-contact",
            3,
            2,
            "compute",
            legacy_rows
                .iter()
                .filter(|d| matches!(d.id.as_str(), "GATE-TRAC-01" | "GATE-TRAC-02" | "KILL-FILM"))
                .collect(),
        ),
        (
            "frob-chronicle",
            6,
            2,
            "decision",
            legacy_rows
                .iter()
                .filter(|d| {
                    d.id == "GATE-CHRON-03" || (d.id == "KILL-DR" && d.role == GateRole::Owner)
                })
                .collect(),
        ),
        (
            "frob-dyn",
            3,
            3,
            "compute",
            legacy_rows
                .iter()
                .filter(|d| d.id == "KILL-DR" && d.role == GateRole::Consumer)
                .collect(),
        ),
    ];

    let mut migrated_paths = Vec::new();
    for (name, layer, rank, plane, rows) in &crate_specs {
        let dir = root.join("crates").join(name);
        write_file(
            &dir.join("Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\
                 [package.metadata.frob]\nlayer = {layer}\nrank = {rank}\n"
            ),
        );
        write_file(&dir.join("src/lib.rs"), "// synthetic migrated crate\n");
        write_file(
            &dir.join("tests/conformance.rs"),
            "// synthetic conformance test\n",
        );
        write_file(&dir.join("CONTRACT.md"), &full_contract_md(name));

        let cited = rows
            .iter()
            .map(|d| format!("\"{}\"", d.id))
            .collect::<Vec<_>>()
            .join(", ");
        let mut toml_text = format!(
            "[crate]\n\
             name = \"{name}\"\n\
             layer = {layer}\n\
             rank = {rank}\n\
             plane = \"{plane}\"\n\
             determinism = \"D0\"\n\
             evidence = \"Tested\"\n\
             gates = [{cited}]\n\
             refusals = []\n\
             \n\
             [budgets]\n\
             wall_ms = 1000\n\
             memory_mib = 128\n\
             \n\
             [safe_mode]\n\
             on_budget = \"reference-path\"\n\
             on_calibration = \"reference-path\"\n"
        );
        for d in rows {
            toml_text.push('\n');
            toml_text.push_str(&render_gate_decl_toml(d));
        }
        let cpath = dir.join("contract.toml");
        write_file(&cpath, &toml_text);
        migrated_paths.push(cpath);
    }

    // Reduce legacy file to header comment only.
    write_file(
        &legacy_path,
        "# Declarations have moved to each crate's `contract.toml` (N34x-02).\n",
    );

    // Re-read declarations from all 3 migrated crates and assert field-by-field equality.
    let mut reread_rows: Vec<GateDecl> = Vec::new();
    for path in &migrated_paths {
        reread_rows.extend(read_gate_decls(path).expect("migrated contract.toml must read"));
    }
    let key = |d: &GateDecl| (d.id.clone(), d.role);
    let expected: BTreeMap<_, _> = legacy_rows
        .into_iter()
        .map(strip_spans)
        .map(|d| (key(&d), d))
        .collect();
    let actual: BTreeMap<_, _> = reread_rows
        .into_iter()
        .map(strip_spans)
        .map(|d| (key(&d), d))
        .collect();
    assert_eq!(
        actual, expected,
        "migrated declarations read from crates must equal legacy file rows field by field"
    );

    // `check-contracts` must pass cleanly and report all 6 declarations in `facts`.
    let out = run_core_check(&root);
    assert!(
        out.findings.is_empty(),
        "migrated workspace must pass check-contracts, got: {:?}",
        out.findings
    );
    assert_eq!(
        out.facts.get("gate_declarations_total"),
        Some(&FactValue::Int(6))
    );
}

#[test]
fn rule_3_disabled_negative_control() {
    let root = create_contact_workspace("nc-rule3-disabled", &["GATE-TRAC-01"], "");
    let roots = vec![WorkspaceRoot::core(&root)];

    // Active rule 3 catches the cited gate with no `[[gate]]` block.
    let active = check_contracts(&root, &roots).expect("check_contracts active");
    assert!(
        active
            .findings
            .iter()
            .any(|f| f.rule == RULE_CONTRACT_GATE_DECL_NOT_CITED),
        "active rule 3 must catch cited gate without block"
    );

    // Negative control: disabling rule 3 lets the cited-but-undeclared gate slip through.
    let disabled = check_contracts_with_options(
        &root,
        &roots,
        CRATE_MAP,
        DOORWAY_SITES,
        CheckContractsOptions {
            disable_gate_decl_not_cited: true,
        },
    )
    .expect("check_contracts disabled");
    assert!(
        disabled
            .findings
            .iter()
            .all(|f| f.rule != RULE_CONTRACT_GATE_DECL_NOT_CITED),
        "disabling rule 3 must let cited-but-undeclared gate pass (negative control), got: {:?}",
        disabled.findings
    );
}

/// Source-scan helper enforcing AC4: no second parser of `contract.toml` `[[gate]]`-specific
/// keys in `xtask/src` or `frob-conformance/src` (outside `frob-core`).
fn scan_forbidden_gate_decl_parser_keys(dir: &Path) -> Vec<(PathBuf, usize, &'static str)> {
    const FORBIDDEN_KEY_LITERALS: &[&str] = &[
        "\"milestone_parts\"",
        "\"threshold_numbers\"",
        "\"measured_by\"",
        "\"strata_fixture\"",
        "\"form_hash\"",
        "\"carrier_beads\"",
    ];
    let mut hits = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        children.sort();
        for p in children {
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|s| s.to_str()) == Some("rs")
                && let Ok(text) = fs::read_to_string(&p)
            {
                for (idx, line) in text.lines().enumerate() {
                    let trimmed = line.trim();
                    if trimmed.starts_with("//") {
                        continue;
                    }
                    for &needle in FORBIDDEN_KEY_LITERALS {
                        // `field: "<key>"` names the field in a finding (e.g. the N40-05
                        // agreement report); it reads nothing from a `[[gate]]` block.
                        if trimmed.starts_with(&format!("field: {needle}")) {
                            continue;
                        }
                        // `.array("<key>", |a| ...)` writes the key into a canonical report.
                        if trimmed.contains(&format!(".array({needle}, |")) {
                            continue;
                        }
                        if line.contains(needle) {
                            hits.push((p.clone(), idx + 1, needle));
                        }
                    }
                }
            }
        }
    }
    hits
}

#[test]
fn no_second_parser_outside_frob_core() {
    let root = repo_root();
    let mut real_hits = Vec::new();
    real_hits.extend(scan_forbidden_gate_decl_parser_keys(
        &root.join("crates/xtask/src"),
    ));
    real_hits.extend(scan_forbidden_gate_decl_parser_keys(
        &root.join("crates/frob-conformance/src"),
    ));
    assert!(
        real_hits.is_empty(),
        "xtask and frob-conformance must not parse [[gate]] block keys outside frob_core::contract: {real_hits:?}"
    );

    // Negative control: a planted second parser in a scratch copy of `frob-conformance/src`
    // MUST be caught by the scanner.
    let plant_dir = make_scratch_dir("nc-second-parser").join("frob-conformance/src");
    write_file(
        &plant_dir.join("rogue_parser.rs"),
        "pub fn rogue(tbl: &frob_core::registry::toml::Table) {\n\
             let _ = tbl.get(\"milestone_parts\");\n\
             let _ = tbl.get(\"threshold_numbers\");\n\
         }\n",
    );
    let planted_hits = scan_forbidden_gate_decl_parser_keys(&plant_dir);
    assert!(
        planted_hits.len() >= 2,
        "planted second parser in frob-conformance/src must be caught by source scan, got: {planted_hits:?}"
    );
}

#[test]
fn reordering_blocks_and_keys_is_metamorphic() {
    // Order A: GATE-TRAC-01 then KILL-FILM, canonical key order.
    let a = create_contact_workspace(
        "metamorphic-order-a",
        &["GATE-TRAC-01", "KILL-FILM"],
        "[[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         role = \"owner\"\n\
         claim = \"known-answer\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = [\"1/2\"]\n\
         kill = \"KILL-FILM\"\n\
         \n\
         [[gate]]\n\
         id = \"KILL-FILM\"\n\
         role = \"owner\"\n\
         trigger = \"film law fails\"\n\
         fallback = \"static cards\"\n\
         decided = \"M3\"\n\
         mode = \"exit\"\n\
         reads = [\"GATE-TRAC-01\"]\n",
    );
    // Order B: KILL-FILM then GATE-TRAC-01, permuted key order inside each block.
    let b = create_contact_workspace(
        "metamorphic-order-b",
        &["KILL-FILM", "GATE-TRAC-01"],
        "[[gate]]\n\
         reads = [\"GATE-TRAC-01\"]\n\
         mode = \"exit\"\n\
         decided = \"M3\"\n\
         fallback = \"static cards\"\n\
         trigger = \"film law fails\"\n\
         role = \"owner\"\n\
         id = \"KILL-FILM\"\n\
         \n\
         [[gate]]\n\
         kill = \"KILL-FILM\"\n\
         threshold_numbers = [\"1/2\"]\n\
         milestone_parts = [\"M1: whole\"]\n\
         claim = \"known-answer\"\n\
         role = \"owner\"\n\
         id = \"GATE-TRAC-01\"\n",
    );
    let out_a = run_core_check(&a);
    let out_b = run_core_check(&b);
    assert!(out_a.findings.is_empty());
    assert_eq!(out_a.findings, out_b.findings);
    assert_eq!(
        out_a.facts.get("gate_declarations"),
        out_b.facts.get("gate_declarations")
    );
    assert_eq!(
        out_a.facts.get("gate_declarations_total"),
        Some(&FactValue::Int(2))
    );

    // Metamorphic check under violations too: same rule set regardless of block/key order.
    let bad_a = create_contact_workspace(
        "metamorphic-bad-a",
        &["GATE-TRAC-01"],
        "[[gate]]\n\
         id = \"GATE-TRAC-01\"\n\
         role = \"owner\"\n\
         claim = \"known-answer\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = [\"1e-3\"]\n\
         \n\
         [[gate]]\n\
         id = \"GATE-TRAC-02\"\n\
         role = \"owner\"\n\
         claim = \"parity\"\n\
         milestone_parts = [\"M1: whole\"]\n\
         threshold_numbers = []\n",
    );
    let bad_b = create_contact_workspace(
        "metamorphic-bad-b",
        &["GATE-TRAC-01"],
        "[[gate]]\n\
         threshold_numbers = []\n\
         milestone_parts = [\"M1: whole\"]\n\
         claim = \"parity\"\n\
         role = \"owner\"\n\
         id = \"GATE-TRAC-02\"\n\
         \n\
         [[gate]]\n\
         threshold_numbers = [\"1e-3\"]\n\
         milestone_parts = [\"M1: whole\"]\n\
         claim = \"known-answer\"\n\
         role = \"owner\"\n\
         id = \"GATE-TRAC-01\"\n",
    );
    let rules_a: Vec<&str> = run_core_check(&bad_a)
        .findings
        .iter()
        .map(|f| f.rule)
        .collect();
    let rules_b: Vec<&str> = run_core_check(&bad_b)
        .findings
        .iter()
        .map(|f| f.rule)
        .collect();
    assert_eq!(rules_a, rules_b);
    assert!(rules_a.contains(&RULE_CONTRACT_GATE_DECL_NUMBER));
    assert!(rules_a.contains(&RULE_CONTRACT_GATE_DECL_NOT_CITED));
}

#[test]
fn live_workspace_gate_declarations_are_clean_and_counted() {
    let root = repo_root();
    let roots = vec![WorkspaceRoot::core(&root)];
    let first = check_contracts(&root, &roots).expect("first live check_contracts");
    let second = check_contracts(&root, &roots).expect("second live check_contracts");

    // D0 repeatability on the real workspace tree.
    assert_eq!(first.findings, second.findings);
    assert_eq!(
        first.facts.get("gate_declarations"),
        second.facts.get("gate_declarations")
    );

    let gate_decl_findings: Vec<_> = first
        .findings
        .iter()
        .filter(|f| f.rule.starts_with("contract.gate-decl-"))
        .collect();
    assert!(
        gate_decl_findings.is_empty(),
        "live tree must have zero `contract.gate-decl-*` findings: {gate_decl_findings:?}"
    );

    // Count `[[gate]]` headers across `crates/*/contract.toml` and assert facts equality.
    let mut header_count: i64 = 0;
    let crates_dir = root.join("crates");
    for entry in fs::read_dir(&crates_dir).expect("read crates/") {
        let p = entry.expect("dir entry").path().join("contract.toml");
        if p.is_file() {
            let text = fs::read_to_string(&p).expect("read contract.toml");
            header_count += text
                .lines()
                .filter(|line| line.trim() == "[[gate]]")
                .count() as i64;
        }
    }
    assert!(
        header_count >= 5,
        "expected at least 5 live [[gate]] declarations (frob-conformance + frob-verbs), found {header_count}"
    );
    assert_eq!(
        first.facts.get("gate_declarations_total"),
        Some(&FactValue::Int(header_count))
    );
}

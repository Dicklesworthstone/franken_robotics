//! Integration and property tests for the gate-register vs chapter-declaration agreement
//! lint (`N40-09`, `N40-KA` R-21, `N40-CX` RC-28..RC-32, `GATE-GAUNT-10`).
//!
//! Covers every named test in the N40-09 test plan plus metamorphic and live-tree checks:
//! - `one_owner_per_gate`
//! - `chapter_side_fields_not_compared`
//! - `owner_matches_register`
//! - `consumer_restates_only`
//! - `recorded_discrepancy_tolerated`
//! - `skeleton_governs`
//! - `kill_film_is_tractions`
//! - `epic_subset_of_register`
//! - `live_tree_passes_and_metamorphic_invariants`

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use frob_conformance::identifiers::SubsystemsRegistry;
use frob_conformance::reasons::workspace_root;
use frob_conformance::register::milestones::MilestoneId;
use frob_conformance::register::validate::{Register, parse_register_bytes};
use frob_conformance::register_agreement::{
    AgreementOptions, CollectedDecls, CrateGateDecl, EXPECTED_GROUP_COUNTS,
    EXPECTED_RESOLVED_TOTAL, REASON_CONSUMER_DIAGNOSTIC_AS_TRIGGER, REASON_CONSUMER_DIVERGES,
    REASON_DUPLICATE_OWNER, REASON_EPIC_NOT_IN_REGISTER, REASON_OWNER_CLAIM_METHOD,
    REASON_OWNER_MILESTONE_DIFFERS, REASON_OWNER_TRIGGER_DIFFERS, REASON_ROW_WITHOUT_OWNER,
    RESOLVED_DISCREPANCIES_PATH, ResolvedGroup, ResolvedRegistry, check_agreement,
    collect_crate_gate_decls, count_raw_gate_blocks, parse_exit_listings,
};
use frob_core::contract::{GateDecl, read_gate_decls_str};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn load_live_register() -> Register {
    let path = workspace_root().join("registries/gates.toml");
    let bytes = fs::read(&path).expect("read registries/gates.toml");
    parse_register_bytes(&bytes, &path.display().to_string()).expect("parse registries/gates.toml")
}

fn load_live_subsystems() -> SubsystemsRegistry {
    SubsystemsRegistry::load(&workspace_root()).expect("load registries/subsystems.toml")
}

fn load_live_resolved() -> ResolvedRegistry {
    ResolvedRegistry::load(&workspace_root().join(RESOLVED_DISCREPANCIES_PATH))
        .expect("load resolved_discrepancies.toml")
}

fn load_live_epics() -> BTreeMap<MilestoneId, BTreeSet<String>> {
    let text = fs::read_to_string(
        workspace_root().join("crates/frob-conformance/tests/fixtures/register/exit_listings.txt"),
    )
    .expect("read exit_listings.txt");
    parse_exit_listings(&text).expect("parse exit_listings.txt")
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
        .join("frob-IndigoFalcon")
        .join(format!("register-agreement-{label}-{ts}-{pid}-{n}"));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write scratch fixture");
}

fn parse_single_decl(crate_name: &str, toml_body: &str) -> CrateGateDecl {
    let full = format!(
        "[crate]\nname = \"{crate_name}\"\nlayer = 4\nrank = 1\nplane = \"compute\"\n\
         determinism = \"D0\"\nevidence = \"Tested\"\ngates = []\nrefusals = []\n\n\
         [budgets]\nwall_ms = 50\nmemory_mib = 64\n\n\
         [safe_mode]\non_budget = \"reference-path\"\non_calibration = \"reference-path\"\n\n\
         {toml_body}\n"
    );
    let decls: Vec<GateDecl> =
        read_gate_decls_str(&full, crate_name).expect("parse synthetic [[gate]]");
    assert_eq!(decls.len(), 1, "expected 1 [[gate]] block");
    CrateGateDecl {
        crate_name: crate_name.to_owned(),
        contract_path: format!("crates/{crate_name}/contract.toml"),
        decl: decls.into_iter().next().unwrap(),
    }
}

fn mini_register(toml: &str) -> Register {
    let full = format!("schema = \"frob.gates/1\"\n\n{toml}\n");
    parse_register_bytes(full.as_bytes(), "synthetic-gates.toml").expect("parse mini register")
}

// ---------------------------------------------------------------------------
// 1. one_owner_per_gate (RC-31 + duplicate owner + pending: <crate>)
// ---------------------------------------------------------------------------

#[test]
fn one_owner_per_gate() {
    let subs = load_live_subsystems();
    let resolved = load_live_resolved();
    let reg = mini_register(
        r#"
[[gate]]
id = "GATE-TETHER-02"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-TETHER-02"
section = "32.21"
threshold = "CLI and MCP surfaces are generated from the registry."
milestone = "M1"
tier = ["unassigned"]
controls = []

[[gate.part]]
milestone = "M1"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }

[[gate]]
id = "GATE-FOUNDRY-01"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-FOUNDRY-01"
section = "31.19"
threshold = "Stress field agrees with beam closed form."
milestone = "M5"
tier = ["unassigned"]
controls = []

[[gate.part]]
milestone = "M5"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#,
    );

    // (a) Zero owners for a row due at the reviewed exit (M1) -> row-without-owner (RC-31);
    //     zero owners for a later row (M5) whose crate doesn't exist -> pending: frob-foundry, no failure.
    let empty_collected = CollectedDecls {
        decls: Vec::new(),
        existing_crates: ["frob-verbs".to_owned()].into_iter().collect(),
        parse_findings: Vec::new(),
        contract_files_scanned: 1,
    };
    let opts = AgreementOptions {
        reviewed_exit: Some(MilestoneId::M1),
        epic_listings: None,
    };
    let rep_missing = check_agreement(&reg, &subs, &resolved, &empty_collected, &opts);
    assert!(!rep_missing.ok());
    assert_eq!(rep_missing.findings.len(), 1);
    assert_eq!(rep_missing.findings[0].reason, REASON_ROW_WITHOUT_OWNER);
    assert_eq!(rep_missing.findings[0].gate_id, "GATE-TETHER-02");
    assert_eq!(rep_missing.findings[0].crate_name, "frob-verbs");
    assert_eq!(rep_missing.pending.len(), 1);
    assert_eq!(rep_missing.pending[0].gate_id, "GATE-FOUNDRY-01");
    assert_eq!(rep_missing.pending[0].expected_crate, "frob-foundry");
    assert!(
        rep_missing
            .render_human()
            .contains("pending: frob-foundry (GATE-FOUNDRY-01")
    );

    // (b) One owner for the due M1 row -> clean pass, M5 row remains pending.
    let owner_block = parse_single_decl(
        "frob-verbs",
        r#"
[[gate]]
id = "GATE-TETHER-02"
role = "owner"
claim = "known-answer"
milestone_parts = ["M1: whole"]
threshold_numbers = []
"#,
    );
    let one_owner = CollectedDecls {
        decls: vec![owner_block.clone()],
        existing_crates: ["frob-verbs".to_owned()].into_iter().collect(),
        parse_findings: Vec::new(),
        contract_files_scanned: 1,
    };
    let rep_ok = check_agreement(&reg, &subs, &resolved, &one_owner, &opts);
    assert!(rep_ok.ok(), "unexpected findings: {:?}", rep_ok.findings);
    assert_eq!(rep_ok.pending.len(), 1);
    assert_eq!(rep_ok.pending[0].expected_crate, "frob-foundry");

    // (c) Two owners for ANY row (even a future M5 row, even with reviewed_exit = None) -> fails!
    let dup1 = parse_single_decl(
        "frob-foundry",
        r#"
[[gate]]
id = "GATE-FOUNDRY-01"
role = "owner"
claim = "known-answer"
milestone_parts = ["M5: whole"]
threshold_numbers = []
"#,
    );
    let dup2 = parse_single_decl(
        "frob-lifecycle",
        r#"
[[gate]]
id = "GATE-FOUNDRY-01"
role = "owner"
claim = "known-answer"
milestone_parts = ["M5: whole"]
threshold_numbers = []
"#,
    );
    let two_owners = CollectedDecls {
        decls: vec![owner_block, dup1, dup2],
        existing_crates: ["frob-verbs", "frob-foundry", "frob-lifecycle"]
            .into_iter()
            .map(ToOwned::to_owned)
            .collect(),
        parse_findings: Vec::new(),
        contract_files_scanned: 3,
    };
    let rep_dup = check_agreement(
        &reg,
        &subs,
        &resolved,
        &two_owners,
        &AgreementOptions::default(),
    );
    assert!(!rep_dup.ok());
    assert_eq!(rep_dup.findings.len(), 1);
    assert_eq!(rep_dup.findings[0].reason, REASON_DUPLICATE_OWNER);
    assert_eq!(rep_dup.findings[0].gate_id, "GATE-FOUNDRY-01");
    assert!(rep_dup.findings[0].declared.contains("frob-foundry"));
    assert!(rep_dup.findings[0].declared.contains("frob-lifecycle"));
}

// ---------------------------------------------------------------------------
// 2. chapter_side_fields_not_compared
// ---------------------------------------------------------------------------

#[test]
fn chapter_side_fields_not_compared() {
    let reg = load_live_register();
    let subs = load_live_subsystems();
    let resolved = load_live_resolved();

    // Chapter-side fields (`criterion`, `fixture`, `script`, `notes`, `measured_by`, `bet`)
    // completely differ from anything in `registries/gates.toml`, while register fields agree -> PASS.
    let ok_decl = parse_single_decl(
        "frob-kernels",
        r#"
[[gate]]
id = "GATE-SPARK-04"
role = "owner"
claim = "performance"
milestone_parts = ["M2: whole"]
threshold_numbers = ["0.25"]
criterion = "Completely chapter-specific prose wording with custom fixture notes not in gates.toml."
measured_by = ["BD-217"]
fixture = "fixtures/spark/custom_metal_bench.toml"
script = "scripts/e2e/custom_metal.sh"
notes = "Arbitrary chapter implementation note."
bet = "BET-09"
"#,
    );
    let collected_ok = CollectedDecls {
        decls: vec![ok_decl],
        existing_crates: ["frob-kernels".to_owned()].into_iter().collect(),
        parse_findings: Vec::new(),
        contract_files_scanned: 1,
    };
    let rep_ok = check_agreement(
        &reg,
        &subs,
        &resolved,
        &collected_ok,
        &AgreementOptions::default(),
    );
    assert!(
        rep_ok.ok(),
        "chapter-side fields must not fail: {:?}",
        rep_ok.findings
    );

    // Same declaration with a changed `claim` -> FAILS and prints `criterion` beside the diff!
    let bad_decl = parse_single_decl(
        "frob-kernels",
        r#"
[[gate]]
id = "GATE-SPARK-04"
role = "owner"
claim = "fidelity"
milestone_parts = ["M2: whole"]
threshold_numbers = ["0.25"]
criterion = "Custom criterion printed beside claim finding."
"#,
    );
    let collected_bad = CollectedDecls {
        decls: vec![bad_decl],
        existing_crates: ["frob-kernels".to_owned()].into_iter().collect(),
        parse_findings: Vec::new(),
        contract_files_scanned: 1,
    };
    let rep_bad = check_agreement(
        &reg,
        &subs,
        &resolved,
        &collected_bad,
        &AgreementOptions::default(),
    );
    assert!(!rep_bad.ok());
    assert_eq!(rep_bad.findings.len(), 1);
    assert_eq!(rep_bad.findings[0].reason, REASON_OWNER_CLAIM_METHOD);
    assert_eq!(
        rep_bad.findings[0].criterion.as_deref(),
        Some("Custom criterion printed beside claim finding.")
    );
    assert!(
        rep_bad
            .render_human()
            .contains("Custom criterion printed beside claim finding.")
    );
}

// ---------------------------------------------------------------------------
// 3. owner_matches_register (RC-28 claim, RC-29 milestone incl. GATE-HAB-11, RC-30 trigger/number)
// ---------------------------------------------------------------------------

#[test]
fn owner_matches_register() {
    let reg = load_live_register();
    let subs = load_live_subsystems();
    let resolved = load_live_resolved();

    // (a) RC-28 via invalid claim = "method" parsed from contract.toml on disk.
    let scratch = make_scratch_dir("rc28-claim-method");
    write_file(
        &scratch.join("crates/frob-verbs/Cargo.toml"),
        "[package]\nname=\"frob-verbs\"\nversion=\"0.0.1\"\n",
    );
    write_file(
        &scratch.join("crates/frob-verbs/contract.toml"),
        r#"
[crate]
name = "frob-verbs"
layer = 6
rank = 3
plane = "decision"
determinism = "D0"
evidence = "Tested"
gates = ["GATE-TETHER-02"]
refusals = []

[budgets]
wall_ms = 50
memory_mib = 64

[safe_mode]
on_budget = "reference-path"
on_calibration = "reference-path"

[[gate]]
id = "GATE-TETHER-02"
role = "owner"
claim = "method"
milestone_parts = ["M1: whole"]
threshold_numbers = []
"#,
    );
    let collected_method = collect_crate_gate_decls(&scratch).expect("collect scratch");
    let rep_method = check_agreement(
        &reg,
        &subs,
        &resolved,
        &collected_method,
        &AgreementOptions::default(),
    );
    assert!(!rep_method.ok());
    assert!(
        rep_method
            .findings
            .iter()
            .any(|f| f.reason == REASON_OWNER_CLAIM_METHOD && f.gate_id == "GATE-TETHER-02"),
        "expected RC-28 owner-claim-method for claim=\"method\", got {:?}",
        rep_method.findings
    );

    // (b) RC-29: GATE-HAB-11 at M3 fails; at M4 passes (acceptance criterion #3).
    let hab_row = reg.get("GATE-HAB-11").expect("GATE-HAB-11 in register");
    let hab_claim = hab_row.claim.expect("GATE-HAB-11 claim").as_str();
    let hab_m3_exact = parse_single_decl(
        "frob-scene",
        &format!(
            "[[gate]]\nid = \"GATE-HAB-11\"\nrole = \"owner\"\nclaim = \"{hab_claim}\"\n\
             milestone_parts = [\"M3: whole\"]\nthreshold_numbers = [\"0\", \"1\", \"2\", \"3\", \"4\", \"5\", \"10\", \"15\", \"20\", \"50\", \"100\", \"1000\", \"0.01\", \"0.02\", \"0.05\", \"0.1\", \"0.2\", \"0.5\", \"0.9\", \"0.95\"]\n"
        ),
    );
    let hab_m4_exact = parse_single_decl(
        "frob-scene",
        &format!(
            "[[gate]]\nid = \"GATE-HAB-11\"\nrole = \"owner\"\nclaim = \"{hab_claim}\"\n\
             milestone_parts = [\"M4: whole\"]\nthreshold_numbers = [\"0\", \"1\", \"2\", \"3\", \"4\", \"5\", \"10\", \"15\", \"20\", \"50\", \"100\", \"1000\", \"0.01\", \"0.02\", \"0.05\", \"0.1\", \"0.2\", \"0.5\", \"0.9\", \"0.95\"]\n"
        ),
    );
    let rep_hab_m3 = check_agreement(
        &reg,
        &subs,
        &resolved,
        &CollectedDecls {
            decls: vec![hab_m3_exact],
            existing_crates: ["frob-scene".to_owned()].into_iter().collect(),
            parse_findings: Vec::new(),
            contract_files_scanned: 1,
        },
        &AgreementOptions::default(),
    );
    assert!(
        rep_hab_m3
            .findings
            .iter()
            .any(|f| f.reason == REASON_OWNER_MILESTONE_DIFFERS && f.gate_id == "GATE-HAB-11"),
        "GATE-HAB-11 at M3 must fail owner-milestone-differs, got {:?}",
        rep_hab_m3.findings
    );

    let rep_hab_m4 = check_agreement(
        &reg,
        &subs,
        &resolved,
        &CollectedDecls {
            decls: vec![hab_m4_exact],
            existing_crates: ["frob-scene".to_owned()].into_iter().collect(),
            parse_findings: Vec::new(),
            contract_files_scanned: 1,
        },
        &AgreementOptions::default(),
    );
    assert!(
        !rep_hab_m4
            .findings
            .iter()
            .any(|f| f.reason == REASON_OWNER_MILESTONE_DIFFERS),
        "GATE-HAB-11 at M4 must not fail milestone check, got {:?}",
        rep_hab_m4.findings
    );

    // (c) Three simultaneous failures: wrong claim (RC-28), wrong milestone (RC-29), wrong trigger number (RC-30).
    let triple_bad = vec![
        parse_single_decl(
            "frob-kernels",
            r#"
[[gate]]
id = "GATE-SPARK-04"
role = "owner"
claim = "parity"
milestone_parts = ["M1: whole"]
threshold_numbers = ["0.30"]
"#,
        ),
        parse_single_decl(
            "frob-kernels",
            r#"
[[gate]]
id = "KILL-SPECIALIZE"
role = "owner"
trigger = "The specialized kernel below 1.5 on the whole step in the pilot, or a compile above 90 s"
fallback = "Generic kernels only"
decided = "M4"
mode = "pilot-before-funding"
reads = ["GATE-SPARK-14"]
"#,
        ),
    ];
    let rep_triple = check_agreement(
        &reg,
        &subs,
        &resolved,
        &CollectedDecls {
            decls: triple_bad,
            existing_crates: ["frob-kernels".to_owned()].into_iter().collect(),
            parse_findings: Vec::new(),
            contract_files_scanned: 1,
        },
        &AgreementOptions::default(),
    );
    let reasons: BTreeSet<&str> = rep_triple
        .findings
        .iter()
        .map(|f| f.reason.as_str())
        .collect();
    assert!(reasons.contains(REASON_OWNER_CLAIM_METHOD));
    assert!(reasons.contains(REASON_OWNER_MILESTONE_DIFFERS));
    assert!(reasons.contains(REASON_OWNER_TRIGGER_DIFFERS));
}

// ---------------------------------------------------------------------------
// 4. consumer_restates_only (including RC-32 KILL-DR diagnostic-as-trigger)
// ---------------------------------------------------------------------------

#[test]
fn consumer_restates_only() {
    let reg = load_live_register();
    let subs = load_live_subsystems();
    let resolved = load_live_resolved();

    let kill_dr = reg.get("KILL-DR").expect("KILL-DR in register");
    let dr_trigger = kill_dr.kill.trigger.as_deref().expect("KILL-DR trigger");
    let dr_fallback = kill_dr.kill.fallback.as_deref().expect("KILL-DR fallback");
    let dr_decided = kill_dr.kill.decided.as_deref().expect("KILL-DR decided");

    let owner_dr = parse_single_decl(
        "frob-chronicle",
        &format!(
            "[[gate]]\nid = \"KILL-DR\"\nrole = \"owner\"\ntrigger = {:?}\nfallback = {:?}\ndecided = {:?}\nmode = \"exit\"\nreads = [\"GATE-CHRON-09\"]\n",
            dr_trigger, dr_fallback, dr_decided
        ),
    );

    // (a) Consumer restating owner's trigger + mentioning effective-sample-size ONLY as recorded
    //     diagnostic in `notes` -> PASSES!
    let good_consumer = parse_single_decl(
        "frob-dyn",
        &format!(
            "[[gate]]\nid = \"KILL-DR\"\nrole = \"consumer\"\ntrigger = {:?}\nnotes = \"Recorded diagnostic: effective sample size below 30% of the audited count (not a trigger).\"\n",
            dr_trigger
        ),
    );
    let rep_good = check_agreement(
        &reg,
        &subs,
        &resolved,
        &CollectedDecls {
            decls: vec![owner_dr.clone(), good_consumer],
            existing_crates: ["frob-chronicle".to_owned(), "frob-dyn".to_owned()]
                .into_iter()
                .collect(),
            parse_findings: Vec::new(),
            contract_files_scanned: 2,
        },
        &AgreementOptions::default(),
    );
    assert!(
        rep_good.ok(),
        "restating consumer + diagnostic note must pass: {:?}",
        rep_good.findings
    );

    // (b) RC-32: consumer putting effective-sample-size clause in `trigger` -> FAILS consumer-diagnostic-as-trigger!
    let bad_diag_trigger = parse_single_decl(
        "frob-dyn",
        r#"
[[gate]]
id = "KILL-DR"
role = "consumer"
trigger = "rho below 0.7 on 200 battery addresses, or effective sample size below 30% of the audited count in more than a tenth of promotions"
"#,
    );
    let rep_rc32 = check_agreement(
        &reg,
        &subs,
        &resolved,
        &CollectedDecls {
            decls: vec![owner_dr.clone(), bad_diag_trigger],
            existing_crates: ["frob-chronicle".to_owned(), "frob-dyn".to_owned()]
                .into_iter()
                .collect(),
            parse_findings: Vec::new(),
            contract_files_scanned: 2,
        },
        &AgreementOptions::default(),
    );
    assert!(!rep_rc32.ok());
    assert_eq!(rep_rc32.findings.len(), 1);
    assert_eq!(
        rep_rc32.findings[0].reason,
        REASON_CONSUMER_DIAGNOSTIC_AS_TRIGGER
    );
    assert_eq!(rep_rc32.findings[0].gate_id, "KILL-DR");

    // (c) Unlisted consumer divergence -> FAILS consumer-diverges!
    let bad_unlisted = parse_single_decl(
        "frob-dyn",
        r#"
[[gate]]
id = "KILL-DR"
role = "consumer"
trigger = "rho_ep below 0.95 on 500 unrecorded worlds"
"#,
    );
    let rep_div = check_agreement(
        &reg,
        &subs,
        &resolved,
        &CollectedDecls {
            decls: vec![owner_dr, bad_unlisted],
            existing_crates: ["frob-chronicle".to_owned(), "frob-dyn".to_owned()]
                .into_iter()
                .collect(),
            parse_findings: Vec::new(),
            contract_files_scanned: 2,
        },
        &AgreementOptions::default(),
    );
    assert!(!rep_div.ok());
    assert_eq!(rep_div.findings.len(), 1);
    assert_eq!(rep_div.findings[0].reason, REASON_CONSUMER_DIVERGES);
}

// ---------------------------------------------------------------------------
// 5. recorded_discrepancy_tolerated (25 [[resolved]] rows: 6, 4, 1, 11, 3 + neighbour negative control)
// ---------------------------------------------------------------------------

#[test]
fn recorded_discrepancy_tolerated() {
    let reg = load_live_register();
    let subs = load_live_subsystems();
    let resolved = load_live_resolved();

    // Verify N40-KA R-21 exact counts: 25 = 6 + 4 + 1 + 11 + 3.
    assert_eq!(resolved.records.len(), EXPECTED_RESOLVED_TOTAL);
    for &(group, expected) in EXPECTED_GROUP_COUNTS {
        assert_eq!(
            resolved.group_count(group),
            expected,
            "group {group} count mismatch"
        );
    }

    // Every gate named in any of the 25 [[resolved]] records exists in registries/gates.toml.
    for rec in &resolved.records {
        for gid in &rec.gates {
            assert!(
                reg.get(gid).is_some(),
                "resolved record `{}` names unknown gate `{gid}`",
                rec.id
            );
        }
    }

    // Each non-split consumer-wording resolution in group 1 (`KILL-RANK`, `KILL-SLOT`,
    // `KILL-SPECIALIZE`) suppresses ONLY its own recorded consumer wording on its own gate,
    // and FAILS `consumer-diverges` when planted on a neighbouring kill gate!
    let kill_cases = [
        (
            "KILL-RANK",
            "frob-dyn",
            "top-weighted tau below 0.5 in more than half the strata for the reference classes",
            "KILL-FDGRAD",
        ),
        (
            "KILL-SLOT",
            "frob-kernels",
            "any slot-invariance failure at GATE-SPARK-15, or 99th-percentile step time more than 10% above the same job run alone",
            "KILL-D1",
        ),
        (
            "KILL-SPECIALIZE",
            "frob-phylum",
            "measured whole-step gain below 1.2, or compile above 60 s per design",
            "KILL-MEGA",
        ),
    ];

    for (own_gate, consumer_crate, consumer_trigger, neighbour_gate) in kill_cases {
        // On its own gate -> tolerated (pass).
        let own_decl = parse_single_decl(
            consumer_crate,
            &format!(
                "[[gate]]\nid = \"{own_gate}\"\nrole = \"consumer\"\ntrigger = {:?}\n",
                consumer_trigger
            ),
        );
        let rep_own = check_agreement(
            &reg,
            &subs,
            &resolved,
            &CollectedDecls {
                decls: vec![own_decl],
                existing_crates: [consumer_crate.to_owned()].into_iter().collect(),
                parse_findings: Vec::new(),
                contract_files_scanned: 1,
            },
            &AgreementOptions::default(),
        );
        assert!(
            rep_own.ok(),
            "recorded discrepancy on {own_gate} must be tolerated, got {:?}",
            rep_own.findings
        );

        // Planted on neighbouring gate -> MUST FAIL `consumer-diverges`!
        let neighbour_decl = parse_single_decl(
            consumer_crate,
            &format!(
                "[[gate]]\nid = \"{neighbour_gate}\"\nrole = \"consumer\"\ntrigger = {:?}\n",
                consumer_trigger
            ),
        );
        let rep_neighbour = check_agreement(
            &reg,
            &subs,
            &resolved,
            &CollectedDecls {
                decls: vec![neighbour_decl],
                existing_crates: [consumer_crate.to_owned()].into_iter().collect(),
                parse_findings: Vec::new(),
                contract_files_scanned: 1,
            },
            &AgreementOptions::default(),
        );
        assert!(
            rep_neighbour
                .findings
                .iter()
                .any(|f| f.reason == REASON_CONSUMER_DIVERGES && f.gate_id == neighbour_gate),
            "planting {own_gate}'s consumer text on neighbour {neighbour_gate} must fail consumer-diverges, got {:?}",
            rep_neighbour.findings
        );
    }

    // Verify all 11 skeleton rows and 3 milestone-list rows are loaded in their groups.
    assert_eq!(resolved.group_count(ResolvedGroup::MilestoneSkeleton), 11);
    assert_eq!(resolved.group_count(ResolvedGroup::MilestoneLists), 3);
}

// ---------------------------------------------------------------------------
// 6. skeleton_governs (all 11 milestone-skeleton rows match registries/gates.toml)
// ---------------------------------------------------------------------------

#[test]
fn skeleton_governs() {
    let reg = load_live_register();

    let expected_measured: &[(&str, &[&str])] = &[
        ("GATE-SPARK-21", &["M0", "M1"]),
        ("GATE-TRAC-09", &["M5", "M6"]),
        ("GATE-HAB-11", &["M4"]),
        ("GATE-SHIELD-01", &["M4"]),
        ("GATE-FOUNDRY-01", &["M5"]),
        ("GATE-FOUNDRY-02", &["M5"]),
        ("GATE-FOUNDRY-03", &["M5"]),
        ("GATE-GROUND-03", &["M5"]),
        ("GATE-FOUNDRY-12", &["M6"]),
        ("GATE-KIN-04", &["M1", "M2"]),
        ("GATE-TRAC-06", &["M1", "M2"]),
        ("GATE-REFLEX-01", &["M1", "M2", "M3", "M4"]),
        ("GATE-SENS-04", &["M1", "M2"]),
        ("GATE-SENS-05", &["M1", "M2"]),
        ("GATE-SENS-12", &["M1", "M2"]),
        ("GATE-SENS-08", &["M1", "M3"]),
        ("GATE-SENS-09", &["M1", "M3"]),
        ("GATE-AUGUR-09", &["M3", "M4"]),
        ("GATE-SKEL-03", &["M1", "M3"]),
        ("GATE-SKEL-07", &["M1", "M3"]),
    ];
    for &(id, expected_parts) in expected_measured {
        let row = reg.get(id).unwrap_or_else(|| panic!("missing {id}"));
        let actual: Vec<&str> = row.parts.iter().map(|p| p.milestone.as_str()).collect();
        assert_eq!(
            actual.as_slice(),
            expected_parts,
            "{id}: register parts must match milestone skeleton"
        );
    }

    let expected_kills: &[(&str, &str)] = &[
        ("KILL-HARDCONTACT", "M5"),
        ("KILL-ENERGY", "M4"),
        ("KILL-LOADS", "M5"),
        ("KILL-LIFECYCLE", "M6"),
        ("KILL-SINEW-AGE", "M6"),
        ("KILL-FAMILYLANE", "M4"),
        ("KILL-SPECIALIZE", "M4"),
        ("KILL-TREEOP", "M5"),
        ("KILL-SKEL-PORT", "M5"),
        ("KILL-MEGA", "M8"),
    ];
    for &(id, expected_decided) in expected_kills {
        let row = reg.get(id).unwrap_or_else(|| panic!("missing {id}"));
        assert!(row.is_kill(), "{id} must be a kill row");
        assert_eq!(
            row.kill.decided.as_deref(),
            Some(expected_decided),
            "{id}: decided milestone must match milestone skeleton"
        );
    }
}

// ---------------------------------------------------------------------------
// 7. kill_film_is_tractions
// ---------------------------------------------------------------------------

#[test]
fn kill_film_is_tractions() {
    let reg = load_live_register();
    let subs = load_live_subsystems();
    let resolved = load_live_resolved();

    let kill_film = reg.get("KILL-FILM").expect("KILL-FILM in register");
    let kill_advect = reg.get("KILL-ADVECT").expect("KILL-ADVECT in register");
    assert!(
        kill_film.section.starts_with("18."),
        "KILL-FILM must belong to Traction (§18), got {}",
        kill_film.section
    );
    assert!(
        kill_advect.section.starts_with("19."),
        "KILL-ADVECT must belong to Habitat (§19), got {}",
        kill_advect.section
    );
    assert_ne!(kill_film.kill.trigger, kill_advect.kill.trigger);

    // Planting Habitat's advected-film trigger under KILL-FILM MUST fail (both as owner and consumer)!
    let advect_trig = kill_advect
        .kill
        .trigger
        .as_deref()
        .expect("KILL-ADVECT trigger");
    let bad_owner = parse_single_decl(
        "frob-scene",
        &format!(
            "[[gate]]\nid = \"KILL-FILM\"\nrole = \"owner\"\ntrigger = {:?}\nfallback = \"Static film-friction patches\"\ndecided = \"M3\"\nmode = \"exit\"\nreads = [\"GATE-HAB-07\"]\n",
            advect_trig
        ),
    );
    let rep_owner = check_agreement(
        &reg,
        &subs,
        &resolved,
        &CollectedDecls {
            decls: vec![bad_owner],
            existing_crates: ["frob-scene".to_owned()].into_iter().collect(),
            parse_findings: Vec::new(),
            contract_files_scanned: 1,
        },
        &AgreementOptions::default(),
    );
    assert!(
        rep_owner
            .findings
            .iter()
            .any(|f| f.reason == REASON_OWNER_TRIGGER_DIFFERS && f.gate_id == "KILL-FILM"),
        "Habitat's trigger under KILL-FILM must fail owner-trigger-differs, got {:?}",
        rep_owner.findings
    );

    let bad_consumer = parse_single_decl(
        "frob-scene",
        &format!(
            "[[gate]]\nid = \"KILL-FILM\"\nrole = \"consumer\"\ntrigger = {:?}\n",
            advect_trig
        ),
    );
    let rep_cons = check_agreement(
        &reg,
        &subs,
        &resolved,
        &CollectedDecls {
            decls: vec![bad_consumer],
            existing_crates: ["frob-scene".to_owned()].into_iter().collect(),
            parse_findings: Vec::new(),
            contract_files_scanned: 1,
        },
        &AgreementOptions::default(),
    );
    assert!(
        rep_cons
            .findings
            .iter()
            .any(|f| f.reason == REASON_CONSUMER_DIVERGES && f.gate_id == "KILL-FILM"),
        "Habitat's trigger as consumer of KILL-FILM must not be suppressed, got {:?}",
        rep_cons.findings
    );
}

// ---------------------------------------------------------------------------
// 8. epic_subset_of_register
// ---------------------------------------------------------------------------

#[test]
fn epic_subset_of_register() {
    let reg = load_live_register();
    let subs = load_live_subsystems();
    let resolved = load_live_resolved();
    let epics = load_live_epics();

    let empty = CollectedDecls::default();
    let rep = check_agreement(
        &reg,
        &subs,
        &resolved,
        &empty,
        &AgreementOptions {
            reviewed_exit: None,
            epic_listings: Some(epics.clone()),
        },
    );
    assert!(
        rep.ok(),
        "live EPIC-M0..M8 acceptance lists must be subsets of register due sets, got {:?}",
        rep.findings
    );

    // Register-only rows (e.g. GATE-TENFOLD-09 at M1, omitted from EPIC-M1's printed list)
    // appear in epic_additions with note "register governs".
    assert!(
        rep.epic_additions.iter().any(|a| a.exit == MilestoneId::M1
            && a.gate_id == "GATE-TENFOLD-09"
            && a.note == "register governs"),
        "GATE-TENFOLD-09 at M1 must be emitted as register-governs addition"
    );

    // Omitting a register-due M2 row (e.g. INT-FJAX-01) from EPIC-M2's listing also adds it
    // under "register governs" without failing the check.
    let mut trimmed_epics = epics.clone();
    if let Some(m2) = trimmed_epics.get_mut(&MilestoneId::M2) {
        m2.remove("INT-FJAX-01");
    }
    let rep_trimmed = check_agreement(
        &reg,
        &subs,
        &resolved,
        &empty,
        &AgreementOptions {
            reviewed_exit: None,
            epic_listings: Some(trimmed_epics),
        },
    );
    assert!(rep_trimmed.ok(), "trimmed EPIC-M2 must still pass");
    assert!(
        rep_trimmed
            .epic_additions
            .iter()
            .any(|a| a.exit == MilestoneId::M2
                && a.gate_id == "INT-FJAX-01"
                && a.note == "register governs"),
        "INT-FJAX-01 at M2 must be emitted as register-governs addition when omitted from EPIC-M2"
    );

    // Negative control: planting an unlisted gate into EPIC-M1 fails with epic-id-not-in-register.
    let mut bad_epics = epics;
    bad_epics
        .entry(MilestoneId::M1)
        .or_default()
        .insert("GATE-BOGUS-99".to_owned());
    let rep_bad = check_agreement(
        &reg,
        &subs,
        &resolved,
        &empty,
        &AgreementOptions {
            reviewed_exit: None,
            epic_listings: Some(bad_epics),
        },
    );
    assert!(
        rep_bad
            .findings
            .iter()
            .any(|f| f.reason == REASON_EPIC_NOT_IN_REGISTER && f.gate_id == "GATE-BOGUS-99"),
        "unlisted gate in EPIC-M1 must fail epic-id-not-in-register, got {:?}",
        rep_bad.findings
    );
}

// ---------------------------------------------------------------------------
// 9. live_tree_passes_and_metamorphic_invariants (runtime < 5 s, raw count, path/order invariance)
// ---------------------------------------------------------------------------

#[test]
fn live_tree_passes_and_metamorphic_invariants() {
    let root = workspace_root();
    let t0 = Instant::now();
    let reg = load_live_register();
    let subs = load_live_subsystems();
    let resolved = load_live_resolved();
    let epics = load_live_epics();
    let collected = collect_crate_gate_decls(&root).expect("collect live crate decls");
    let raw_count = count_raw_gate_blocks(&root).expect("count raw [[gate]] blocks");
    let report = check_agreement(
        &reg,
        &subs,
        &resolved,
        &collected,
        &AgreementOptions {
            reviewed_exit: None,
            epic_listings: Some(epics),
        },
    );
    let elapsed = t0.elapsed();

    assert!(
        report.ok(),
        "clean live repo must pass register_agreement, got {:?}",
        report.findings
    );
    assert_eq!(report.declarations_read, raw_count);
    assert_eq!(report.resolved.len(), EXPECTED_RESOLVED_TOTAL);
    assert!(
        elapsed.as_secs_f64() < 5.0,
        "register_agreement must run in under 5 s, took {:.3} s",
        elapsed.as_secs_f64()
    );
    let json = report.to_canonical_json().expect("canonical json");
    assert!(json.as_str().contains("\"resolved_count\":25"));

    // Metamorphic 1: reordering [[gate]] declarations changes nothing in findings/counts.
    let mut reversed = collected.clone();
    reversed.decls.reverse();
    let rep_rev = check_agreement(
        &reg,
        &subs,
        &resolved,
        &reversed,
        &AgreementOptions::default(),
    );
    assert_eq!(rep_rev.findings, report.findings);
    assert_eq!(rep_rev.declarations_read, report.declarations_read);
    assert_eq!(rep_rev.owners_read, report.owners_read);
    assert_eq!(rep_rev.consumers_read, report.consumers_read);

    // Metamorphic 2: renaming a crate's contract file path changes nothing in findings.
    let mut renamed = collected;
    for d in &mut renamed.decls {
        d.contract_path = format!("alt-dir/{}/contract.toml", d.crate_name);
    }
    let rep_renamed = check_agreement(
        &reg,
        &subs,
        &resolved,
        &renamed,
        &AgreementOptions::default(),
    );
    assert_eq!(rep_renamed.findings, report.findings);
    assert!(rep_renamed.ok());
}

// ---------------------------------------------------------------------------
// 10. consumer_hardening_regressions (no RC-32 masking, no empty-norm bypass,
//     consumer mode & threshold_numbers restatement parity)
// ---------------------------------------------------------------------------

#[test]
fn consumer_hardening_regressions() {
    let reg = load_live_register();
    let subs = load_live_subsystems();
    let resolved = load_live_resolved();

    let kill_dr = reg.get("KILL-DR").expect("KILL-DR in register");
    let dr_trigger = kill_dr.kill.trigger.as_deref().expect("KILL-DR trigger");
    let dr_fallback = kill_dr.kill.fallback.as_deref().expect("KILL-DR fallback");
    let dr_decided = kill_dr.kill.decided.as_deref().expect("KILL-DR decided");

    let owner_dr = parse_single_decl(
        "frob-chronicle",
        &format!(
            "[[gate]]\nid = \"KILL-DR\"\nrole = \"owner\"\ntrigger = {:?}\nfallback = {:?}\ndecided = {:?}\nmode = \"exit\"\nreads = [\"GATE-CHRON-09\"]\n",
            dr_trigger, dr_fallback, dr_decided
        ),
    );

    // (a) RC-32 diagnostic-as-trigger must NOT mask a simultaneously divergent fallback or mode.
    let multi_bad_consumer = parse_single_decl(
        "frob-dyn",
        r#"
[[gate]]
id = "KILL-DR"
role = "consumer"
trigger = "effective sample size below 30% of the audited count"
fallback = "silently ignore domain randomization"
mode = "standing"
"#,
    );
    let rep_multi = check_agreement(
        &reg,
        &subs,
        &resolved,
        &CollectedDecls {
            decls: vec![owner_dr.clone(), multi_bad_consumer],
            existing_crates: ["frob-chronicle".to_owned(), "frob-dyn".to_owned()]
                .into_iter()
                .collect(),
            parse_findings: Vec::new(),
            contract_files_scanned: 2,
        },
        &AgreementOptions::default(),
    );
    assert!(
        rep_multi
            .findings
            .iter()
            .any(|f| f.reason == REASON_CONSUMER_DIAGNOSTIC_AS_TRIGGER && f.field == "trigger"),
        "expected RC-32 trigger finding, got {:?}",
        rep_multi.findings
    );
    assert!(
        rep_multi
            .findings
            .iter()
            .any(|f| f.reason == REASON_CONSUMER_DIVERGES && f.field == "fallback"),
        "expected unmasked fallback divergence finding, got {:?}",
        rep_multi.findings
    );
    assert!(
        rep_multi
            .findings
            .iter()
            .any(|f| f.reason == REASON_CONSUMER_DIVERGES && f.field == "mode"),
        "expected unmasked mode divergence finding, got {:?}",
        rep_multi.findings
    );

    // (b) Punctuation-only trigger "." (normalizes to "") must NEVER be tolerated via
    //     `other_norm.contains("")` on a gate with a KillTwoChapters resolution.
    let dot_consumer = parse_single_decl(
        "frob-dyn",
        r#"
[[gate]]
id = "KILL-DR"
role = "consumer"
trigger = "."
"#,
    );
    let rep_dot = check_agreement(
        &reg,
        &subs,
        &resolved,
        &CollectedDecls {
            decls: vec![owner_dr, dot_consumer],
            existing_crates: ["frob-chronicle".to_owned(), "frob-dyn".to_owned()]
                .into_iter()
                .collect(),
            parse_findings: Vec::new(),
            contract_files_scanned: 2,
        },
        &AgreementOptions::default(),
    );
    assert!(
        rep_dot
            .findings
            .iter()
            .any(|f| f.reason == REASON_CONSUMER_DIVERGES && f.field == "trigger"),
        "punctuation-only consumer trigger must fail consumer-diverges, got {:?}",
        rep_dot.findings
    );

    // (c) Consumer restating divergent `threshold_numbers` on a measured gate must fail.
    let mini_reg = mini_register(
        r#"
[[gate]]
id = "GATE-TEST-01"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-TEST-01"
section = "32.21"
threshold = "Error below 0.01 over 200 seeds."
milestone = "M1"
tier = ["G1:host"]
controls = []

[[gate.part]]
milestone = "M1"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#,
    );
    let bad_num_consumer = parse_single_decl(
        "frob-dyn",
        r#"
[[gate]]
id = "GATE-TEST-01"
role = "consumer"
threshold_numbers = ["0.5", "200"]
"#,
    );
    let rep_num = check_agreement(
        &mini_reg,
        &subs,
        &resolved,
        &CollectedDecls {
            decls: vec![bad_num_consumer],
            existing_crates: ["frob-dyn".to_owned()].into_iter().collect(),
            parse_findings: Vec::new(),
            contract_files_scanned: 1,
        },
        &AgreementOptions::default(),
    );
    assert!(
        rep_num
            .findings
            .iter()
            .any(|f| f.reason == REASON_CONSUMER_DIVERGES && f.field == "threshold_numbers"),
        "divergent consumer threshold_numbers must fail consumer-diverges, got {:?}",
        rep_num.findings
    );
}

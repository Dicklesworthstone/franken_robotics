#![deny(unsafe_code)]

//! Unit and conformance tests for the Habitat invariant and proof-obligation
//! ledger (`registries/invariants.toml`, section `habitat`, bead `N19c-27`).
//!
//! Run as `cargo test -p frob-conformance --test habitat_invariants`.
//! Supports `FROB_INVARIANTS_FILE=<path>` for planted negative controls in
//! `scripts/e2e/habitat_invariants_audit.sh`.
//! Never deletes files or directories (COMMON.md 9b).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::invariants::{
    ENV_INVARIANTS_FILE, EvidenceClass, INVARIANTS_PATH, INVARIANTS_SCHEMA, InvariantsRegistry,
    RowStatus, VerificationKind, audit_habitat, discover_workspace_test_symbols,
    verify_habitat_table_completeness,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/frob-conformance sits two levels below repo root")
        .to_path_buf()
}

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base.join(format!(
        "frob-n19c-27-invariants-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch directory");
    dir
}

fn write_synthetic_invariants(label: &str, body: &str) -> (PathBuf, PathBuf) {
    let dir = scratch_dir(label);
    let path = dir.join("invariants.toml");
    let content = format!("# synthetic\n{body}");
    fs::write(&path, content.as_bytes()).expect("write synthetic invariants.toml");
    (dir, path)
}

fn committed_toml_string() -> String {
    fs::read_to_string(repo_root().join(INVARIANTS_PATH)).expect("read registries/invariants.toml")
}

#[test]
fn ledger_rows_complete() {
    let root = repo_root();
    let reg = InvariantsRegistry::load(&root).expect("load registries/invariants.toml");
    assert_eq!(reg.schema, INVARIANTS_SCHEMA);
    assert_eq!(
        reg.habitat.len(),
        17,
        "expected exactly 17 Habitat rows (10 invariants + 7 proof obligations)"
    );
    verify_habitat_table_completeness(&reg)
        .expect("Habitat rows and statements must match N19c-27 tables byte-for-byte");

    // Every proof obligation carries an artifact path; every row carries a negative control.
    for row in &reg.habitat {
        assert!(
            !row.negative_control.is_empty(),
            "row `{}` must name at least one negative control",
            row.id
        );
        if row.is_proof_obligation() {
            assert!(
                row.artifact.is_some(),
                "proof obligation `{}` must declare its artifact path",
                row.id
            );
        }
    }
}

#[test]
fn habitat_invariants_bound() {
    let root = repo_root();
    let reg_path = match env::var_os(ENV_INVARIANTS_FILE) {
        Some(ov) => PathBuf::from(ov),
        None => root.join(INVARIANTS_PATH),
    };
    let raw = fs::read(&reg_path).unwrap_or_else(|e| {
        panic!("failed to read `{}`: {e}", reg_path.display());
    });
    let reg = InvariantsRegistry::from_bytes(&raw).unwrap_or_else(|e| {
        panic!("failed to parse `{}`: {e}", reg_path.display());
    });
    let ws_tests = discover_workspace_test_symbols(&root);
    let path_str = reg_path.to_string_lossy().into_owned();
    let report = audit_habitat(&reg, &path_str, "test", &ws_tests, &root, None);

    if !report.ok {
        let details: Vec<String> = report
            .rows
            .iter()
            .filter(|r| !r.passed)
            .map(|r| {
                format!(
                    "{} ({}): missing={:?}; reason={}",
                    r.id,
                    path_str,
                    r.tests_missing,
                    r.failure_reason.as_deref().unwrap_or("unknown")
                )
            })
            .collect();
        panic!(
            "habitat_invariants_bound failed on `{path_str}`:\n{}",
            details.join("\n")
        );
    }
}

#[test]
fn audit_rules_synthetic() {
    let work = scratch_dir("audit_rules");
    let proof_rel = "crates/frob-scene/docs/PO-HAB-01.md";
    let proof_abs = work.join(proof_rel);
    fs::create_dir_all(proof_abs.parent().expect("parent")).expect("mkdir proof dir");
    fs::write(&proof_abs, "# synthetic\n# PO-HAB-01 derivation\n").expect("write proof");

    let mut ws_tests = BTreeSet::new();
    ws_tests.insert("pack_has_no_mutators".to_owned());
    ws_tests.insert("brick_bound_interval_evaluation".to_owned());

    // 1. Bound row naming an existing test passes.
    let good_toml = r#"schema = "frob.invariants/1"

[[habitat]]
id = "INV-HAB-01"
statement = "A `ScenePack` is immutable; any change produces a new `SceneId`"
verification = ["structural"]
class = "Tested"
test = ["pack_has_no_mutators"]
negative_control = ["N19cp1-01:pack-mutator-setter"]
owner_bead = ["N19cp1-01"]
first_milestone = "M2"
status = "bound"

[[habitat]]
id = "PO-HAB-01"
statement = "The recorded brick bound holds: the device field differs from the source chart by at most the bound everywhere in the brick"
verification = ["written-proof", "interval-evaluation"]
class = "Certified"
test = ["brick_bound_interval_evaluation"]
negative_control = ["N19b-01:cx-188"]
owner_bead = ["N19a-14"]
first_milestone = "M2"
status = "bound"
artifact = "crates/frob-scene/docs/PO-HAB-01.md"
"#;
    let (_d1, p1) = write_synthetic_invariants("good_bound", good_toml);
    let reg1 = InvariantsRegistry::from_path(&p1).expect("parse good synthetic");
    let rep1 = audit_habitat(&reg1, "synthetic:good", "00", &ws_tests, &work, Some(2));
    assert!(
        rep1.ok,
        "existing bound tests + artifact must pass: {rep1:?}"
    );
    assert_eq!(rep1.bound_count, 2);

    // 2. Bound row naming `no_such_test` fails, naming the row and symbol.
    let bad_test_toml = good_toml.replace("pack_has_no_mutators", "no_such_test");
    let (_d2, p2) = write_synthetic_invariants("missing_test", &bad_test_toml);
    let reg2 = InvariantsRegistry::from_path(&p2).expect("parse missing test synthetic");
    let rep2 = audit_habitat(&reg2, "synthetic:bad-test", "00", &ws_tests, &work, None);
    assert!(!rep2.ok, "missing test symbol must fail audit");
    let inv1 = rep2
        .rows
        .iter()
        .find(|r| r.id == "INV-HAB-01")
        .expect("INV-HAB-01");
    assert!(!inv1.passed);
    assert_eq!(inv1.tests_missing, vec!["no_such_test".to_owned()]);

    // 3. Bound proof-obligation row whose `artifact` file does not exist fails.
    let missing_art_toml = good_toml.replace(
        "crates/frob-scene/docs/PO-HAB-01.md",
        "crates/frob-scene/docs/DOES_NOT_EXIST.md",
    );
    let (_d3, p3) = write_synthetic_invariants("missing_artifact", &missing_art_toml);
    let reg3 = InvariantsRegistry::from_path(&p3).expect("parse missing artifact synthetic");
    let rep3 = audit_habitat(&reg3, "synthetic:bad-art", "00", &ws_tests, &work, None);
    assert!(
        !rep3.ok,
        "missing proof-obligation artifact must fail audit"
    );
    let po1 = rep3
        .rows
        .iter()
        .find(|r| r.id == "PO-HAB-01")
        .expect("PO-HAB-01");
    assert!(!po1.passed);
    assert!(!po1.artifact_ok);

    // 4. `pending` row passes before its milestone (M1 < M2) and fails at/after (M2 exit).
    let pending_toml = good_toml.replacen("status = \"bound\"", "status = \"pending\"", 1);
    let (_d4, p4) = write_synthetic_invariants("pending_ms", &pending_toml);
    let reg4 = InvariantsRegistry::from_path(&p4).expect("parse pending synthetic");
    let before = audit_habitat(
        &reg4,
        "synthetic:before-m2",
        "00",
        &ws_tests,
        &work,
        Some(1),
    );
    assert!(
        before.ok,
        "pending M2 row must pass before M2 exit: {before:?}"
    );
    let at_exit = audit_habitat(&reg4, "synthetic:at-m2", "00", &ws_tests, &work, Some(2));
    assert!(!at_exit.ok, "pending M2 row must fail at M2 exit");
    let inv1_exit = at_exit
        .rows
        .iter()
        .find(|r| r.id == "INV-HAB-01")
        .expect("INV-HAB-01");
    assert!(inv1_exit.pending_past_milestone);
    assert!(!inv1_exit.passed);
}

#[test]
fn all_pending_loads() {
    let root = repo_root();
    let reg = InvariantsRegistry::load(&root).expect("load registries/invariants.toml");
    // Simulate a workspace with no `frob-scene` crate and zero Habitat tests.
    let empty_tests = BTreeSet::new();
    let empty_root = scratch_dir("no_frob_scene");
    let report = audit_habitat(
        &reg,
        INVARIANTS_PATH,
        "00",
        &empty_tests,
        &empty_root,
        Some(1),
    );
    assert!(
        report.ok,
        "all-pending ledger must pass before M2 exit without frob-scene: {report:?}"
    );
    assert_eq!(report.rows.len(), 17);
    assert_eq!(report.pending_count, 17);
    assert_eq!(report.bound_count, 0);
    assert_eq!(report.failed_count, 0);
    assert_eq!(report.downgraded_count, 0);
    assert_eq!(
        report.card_pending_count, 1,
        "PO-HAB-07 reports card-pending"
    );

    // At M2 exit, M2-due pending rows must fail (INV-HAB-01, INV-HAB-10, PO-HAB-01, PO-HAB-06).
    let at_m2 = audit_habitat(
        &reg,
        INVARIANTS_PATH,
        "00",
        &empty_tests,
        &empty_root,
        Some(2),
    );
    assert!(!at_m2.ok, "M2 pending rows must fail at M2 exit");
    let failed_ids: Vec<&str> = at_m2
        .rows
        .iter()
        .filter(|r| !r.passed)
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(
        failed_ids,
        ["INV-HAB-01", "INV-HAB-10", "PO-HAB-01", "PO-HAB-06"]
    );
}

#[test]
fn row_without_control_fails() {
    let raw = committed_toml_string();
    let mutated = raw.replacen(
        "negative_control = [\"N19a-09:pool-without-world-address\"]",
        "negative_control = []",
        1,
    );
    assert_ne!(
        mutated, raw,
        "mutation must clear INV-HAB-03 negative_control"
    );

    let (_dir, syn_path) = write_synthetic_invariants("no_control", &mutated);
    let reg = InvariantsRegistry::from_path(&syn_path).expect("parse synthetic");
    let report = audit_habitat(
        &reg,
        "synthetic:no-control",
        "00",
        &BTreeSet::new(),
        &repo_root(),
        None,
    );
    assert!(!report.ok, "row without negative_control must fail audit");
    let row3 = report
        .rows
        .iter()
        .find(|r| r.id == "INV-HAB-03")
        .expect("INV-HAB-03");
    assert!(!row3.passed);
    assert!(
        row3.failure_reason
            .as_deref()
            .unwrap_or("")
            .contains("negative_control")
    );
}

#[test]
fn downgrade_is_reported() {
    let raw = committed_toml_string();
    // Simulate PO-HAB-01 on a generated scene bound only to the 10^6-sample property-test
    // (`Tested`) where `interval-evaluation` (`Certified`) is required.
    let target = "artifact = \"crates/frob-scene/docs/PO-HAB-01.md\"";
    let replacement = "artifact = \"crates/frob-scene/docs/PO-HAB-01.md\"\n\
observed_class = \"Tested\"\n\
observed_verification = [\"property-test\"]";
    let mutated = raw.replacen(target, replacement, 1);
    assert_ne!(mutated, raw, "mutation must annotate PO-HAB-01 downgrade");

    let (_dir, syn_path) = write_synthetic_invariants("downgrade", &mutated);
    let reg = InvariantsRegistry::from_path(&syn_path).expect("parse synthetic downgrade");
    let po1_row = reg.habitat_row("PO-HAB-01").expect("PO-HAB-01");
    assert_eq!(po1_row.observed_class, Some(EvidenceClass::Tested));
    assert_eq!(
        po1_row.observed_verification.as_deref(),
        Some([VerificationKind::PropertyTest].as_slice())
    );
    assert_eq!(po1_row.status, RowStatus::Pending);

    let report = audit_habitat(
        &reg,
        "synthetic:downgrade",
        "00",
        &BTreeSet::new(),
        &repo_root(),
        None,
    );
    assert_eq!(report.downgraded_count, 1);
    let po1 = report
        .rows
        .iter()
        .find(|r| r.id == "PO-HAB-01")
        .expect("PO-HAB-01");
    let dg = po1
        .downgrade
        .as_deref()
        .expect("PO-HAB-01 must report downgrade");
    assert!(dg.contains("Tested") && dg.contains("Certified"));
    assert!(dg.contains("interval-evaluation"));

    // PO-HAB-02 filed as not-decidable (ND-13) with class Tested is NOT a downgrade.
    let po2 = report
        .rows
        .iter()
        .find(|r| r.id == "PO-HAB-02")
        .expect("PO-HAB-02");
    assert!(
        po2.downgrade.is_none(),
        "not-decidable ND-13 row must not be flagged as a downgrade"
    );
}

#[test]
fn temp_and_dot_dirs_excluded_from_test_discovery() {
    let fake_repo = scratch_dir("discover_excludes");
    let dot_dir = fake_repo.join("crates/.rch-tmp/nested");
    let target_dir = fake_repo.join("crates/target/debug");
    let custom_tmp = fake_repo.join("crates/worker-tmp/nested");
    let real_tests = fake_repo.join("crates/frob-scene/tests");
    for d in [&dot_dir, &target_dir, &custom_tmp, &real_tests] {
        fs::create_dir_all(d).expect("mkdir synthetic crates subdir");
    }
    fs::write(
        dot_dir.join("spoof.rs"),
        "#[test]\nfn spoofed_from_dot_dir() {}\n",
    )
    .expect("write dot-dir spoof");
    fs::write(
        target_dir.join("spoof.rs"),
        "#[test]\nfn spoofed_from_target() {}\n",
    )
    .expect("write target spoof");
    fs::write(
        custom_tmp.join("spoof.rs"),
        "#[test]\nfn spoofed_from_custom_tmp() {}\n",
    )
    .expect("write custom-tmp spoof");
    fs::write(
        real_tests.join("scene.rs"),
        "#[test]\nfn pack_has_no_mutators() {}\n",
    )
    .expect("write real test");

    let syms = frob_conformance::invariants::discover_workspace_test_symbols_excluding(
        &fake_repo,
        Some(&fake_repo.join("crates/worker-tmp")),
    );
    assert!(syms.contains("pack_has_no_mutators"));
    assert!(!syms.contains("spoofed_from_dot_dir"));
    assert!(!syms.contains("spoofed_from_target"));
    assert!(!syms.contains("spoofed_from_custom_tmp"));
}

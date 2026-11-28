#![deny(unsafe_code)]

//! Unit and conformance tests for the shared proof-obligation registry
//! (`crates/frob-conformance/registry/obligations.toml`, bead `N28cp2-01`).
//!
//! Run as `cargo test -p frob-conformance --test obligations_registry`.
//! All scratch planted copies live outside the checkout, carry a `# synthetic`
//! header on line 1 (STD-TEST rule 5), and never delete files or directories.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::obligations::{
    DuePart, DueSpec, OBLIGATIONS_PATH, OBLIGATIONS_SCHEMA, ObligationError, ObligationRegistry,
    ObligationStatus, ObligationsReport, bounds, find_duplicate_obligation_files,
    find_duplicate_obligation_files_excluding,
};
use frob_core::json::{self, Limits as JsonLimits};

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
        "frob-n28cp2-01-obligations-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch directory");
    dir
}

fn write_synthetic_toml(label: &str, body: &str) -> (PathBuf, PathBuf) {
    let dir = scratch_dir(label);
    let path = dir.join("obligations.toml");
    let content = format!("# synthetic\n{body}");
    fs::write(&path, content.as_bytes()).expect("write synthetic obligations.toml");
    (dir, path)
}

fn committed_toml_string() -> String {
    let root = repo_root();
    fs::read_to_string(root.join(OBLIGATIONS_PATH))
        .expect("read crates/frob-conformance/registry/obligations.toml")
}

#[test]
fn ten_atelier_rows() {
    let root = repo_root();
    let reg = ObligationRegistry::load(&root).expect("load committed obligations.toml");
    assert_eq!(reg.schema, OBLIGATIONS_SCHEMA);

    let atelier = reg.rows_for_chapter(Some("28"));
    assert_eq!(
        atelier.len(),
        10,
        "expected exactly 10 PO-ATEL rows for chapter 28"
    );

    let expected_ids: Vec<String> = (1..=10).map(|i| format!("PO-ATEL-{i:02}")).collect();
    let actual_ids: Vec<String> = atelier.iter().map(|r| r.id.clone()).collect();
    assert_eq!(actual_ids, expected_ids);

    for row in &atelier {
        assert_eq!(
            row.status,
            ObligationStatus::Open,
            "initial row `{}` must be open",
            row.id
        );
        assert_eq!(row.record, "none");
        assert!(row.claim_ids.is_empty());
        assert!(row.recorded_by.is_empty());
        assert!(!row.mechanism.is_empty());
        assert!(!row.statement.is_empty());
        assert!(!row.discharge.is_empty());
    }

    let deriv_paths: Vec<&str> = atelier
        .iter()
        .filter(|r| r.has_derivation_path())
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(
        deriv_paths,
        [
            "PO-ATEL-01",
            "PO-ATEL-02",
            "PO-ATEL-04",
            "PO-ATEL-05",
            "PO-ATEL-06",
            "PO-ATEL-08",
        ]
    );

    // Negative control (planted defect 1): deleting one Atelier row in a synthetic
    // copy must fail the inventory verification naming the missing row.
    let raw = committed_toml_string();
    let marker = "[[obligation]]\nid = \"PO-ATEL-05\"";
    let start = raw.find(marker).expect("find PO-ATEL-05 block");
    let next_marker = "[[obligation]]\nid = \"PO-ATEL-06\"";
    let end = raw.find(next_marker).expect("find PO-ATEL-06 block");
    let mut deleted = String::with_capacity(raw.len());
    deleted.push_str(&raw[..start]);
    deleted.push_str(&raw[end..]);

    let (_dir, syn_path) = write_synthetic_toml("row_deleted", &deleted);
    let syn_reg = ObligationRegistry::from_path(&syn_path, None)
        .expect("synthetic copy without PO-ATEL-05 still parses structurally");
    assert_eq!(syn_reg.rows_for_chapter(Some("28")).len(), 9);
    let errs = bounds::verify_atelier_inventory_and_bounds(&syn_reg)
        .expect_err("deleting PO-ATEL-05 must fail Atelier inventory check");
    assert!(
        errs.iter().any(|e| e.contains("PO-ATEL-05")),
        "missing row error must name PO-ATEL-05, got {errs:?}"
    );
}

#[test]
fn fields_complete() {
    let raw = committed_toml_string();
    // Plant a synthetic copy where PO-ATEL-01 omits `due`.
    let mutated = raw.replacen("due = \"M3\"\n", "", 1);
    assert_ne!(mutated, raw, "mutation must remove PO-ATEL-01 due field");

    let (_dir, syn_path) = write_synthetic_toml("missing_due", &mutated);
    let err = ObligationRegistry::from_path(&syn_path, None)
        .expect_err("row without `due` must fail to load");
    let msg = err.to_string();
    assert!(
        msg.contains("due") && msg.contains("PO-ATEL-01"),
        "error must name missing field `due` and row `PO-ATEL-01`, got: {msg}"
    );
    assert!(matches!(
        err,
        ObligationError::Validation {
            ref row_id,
            ref field,
            ..
        } if row_id.as_deref() == Some("PO-ATEL-01") && field.as_deref() == Some("due")
    ));
}

#[test]
fn ids_unique() {
    let raw = committed_toml_string();
    // Plant a synthetic copy duplicating PO-ATEL-03.
    let dup = format!(
        "{raw}\n\
[[obligation]]\n\
id = \"PO-ATEL-03\"\n\
statement = \"Duplicate synthetic row\"\n\
mechanism = [\"N28b-14\"]\n\
derivation = \"none\"\n\
discharge = \"duplicate\"\n\
due = \"M4\"\n\
status = \"open\"\n\
record = \"none\"\n\
claim_ids = []\n\
gate = \"GATE-ATEL-13\"\n\
recorded_by = \"\"\n"
    );
    let (_dir, syn_path) = write_synthetic_toml("dup_id", &dup);
    let err = ObligationRegistry::from_path(&syn_path, None)
        .expect_err("duplicated PO-ATEL-03 must fail to load");
    let msg = err.to_string();
    assert!(
        msg.contains("PO-ATEL-03"),
        "duplicate id error must name PO-ATEL-03, got: {msg}"
    );
}

#[test]
fn status_closed_set() {
    let raw = committed_toml_string();
    let mutated = raw.replacen("status = \"open\"", "status = \"done\"", 1);
    assert_ne!(mutated, raw, "mutation must replace status on first row");

    let (_dir, syn_path) = write_synthetic_toml("bad_status", &mutated);
    let err = ObligationRegistry::from_path(&syn_path, None)
        .expect_err("status = \"done\" must fail to load");
    let msg = err.to_string();
    assert!(
        msg.contains("done") && msg.contains("status") && msg.contains("PO-ATEL-01"),
        "invalid status error must name row, field, and bad status, got: {msg}"
    );
}

#[test]
fn discharged_needs_claim() {
    let raw = committed_toml_string();
    let mutated = raw.replacen("status = \"open\"", "status = \"discharged\"", 1);
    assert_ne!(mutated, raw, "mutation must mark PO-ATEL-01 discharged");

    let (_dir, syn_path) = write_synthetic_toml("discharged_no_claim", &mutated);
    let err = ObligationRegistry::from_path(&syn_path, None)
        .expect_err("discharged row with claim_ids = [] must fail to load");
    let msg = err.to_string();
    assert!(
        msg.contains("PO-ATEL-01") && msg.contains("claim_ids"),
        "error must name PO-ATEL-01 and claim_ids, got: {msg}"
    );
}

#[test]
fn derivation_on_file_needs_file() {
    let raw = committed_toml_string();
    let mutated = raw.replacen("status = \"open\"", "status = \"derivation-on-file\"", 1);
    assert_ne!(
        mutated, raw,
        "mutation must mark PO-ATEL-01 derivation-on-file"
    );

    let (work, syn_path) = write_synthetic_toml("deriv_missing", &mutated);
    let err = ObligationRegistry::from_path(&syn_path, Some(&work))
        .expect_err("derivation-on-file without file on disk must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("PO-ATEL-01") && msg.contains("docs/proofs/atelier/PO-ATEL-01.md"),
        "missing derivation error must name row and path, got: {msg}"
    );

    // Once the derivation file exists under the scratch root, validation passes.
    let deriv_abs = work.join("docs/proofs/atelier/PO-ATEL-01.md");
    fs::create_dir_all(deriv_abs.parent().expect("parent")).expect("mkdir proofs dir");
    fs::write(&deriv_abs, "# synthetic\n# PO-ATEL-01 derivation\n").expect("write derivation");
    let ok = ObligationRegistry::from_path(&syn_path, Some(&work))
        .expect("derivation-on-file with existing file must pass");
    assert_eq!(
        ok.get("PO-ATEL-01").expect("PO-ATEL-01").status,
        ObligationStatus::DerivationOnFile
    );
}

#[test]
fn due_in_parts() {
    let reg = ObligationRegistry::load(&repo_root()).expect("load obligations.toml");

    let r6 = reg.get("PO-ATEL-06").expect("PO-ATEL-06");
    assert_eq!(
        r6.due,
        DueSpec::Parts(vec![
            DuePart {
                milestone: "M3".to_owned(),
                part: "grades 1 and 2".to_owned(),
            },
            DuePart {
                milestone: "M4".to_owned(),
                part: "grades 3 and 4".to_owned(),
            },
        ])
    );

    let r7 = reg.get("PO-ATEL-07").expect("PO-ATEL-07");
    assert_eq!(
        r7.due,
        DueSpec::Parts(vec![
            DuePart {
                milestone: "M1".to_owned(),
                part: "analyses".to_owned(),
            },
            DuePart {
                milestone: "M2".to_owned(),
                part: "episodes".to_owned(),
            },
        ])
    );

    // Single-milestone rows parse as DueSpec::Single.
    assert_eq!(
        reg.get("PO-ATEL-01").expect("PO-ATEL-01").due,
        DueSpec::Single("M3".to_owned())
    );
    assert_eq!(
        reg.get("PO-ATEL-02").expect("PO-ATEL-02").due,
        DueSpec::Single("M1".to_owned())
    );
    assert_eq!(
        reg.get("PO-ATEL-03").expect("PO-ATEL-03").due,
        DueSpec::Single("M4".to_owned())
    );

    let parts_count = reg
        .rows_for_chapter(Some("28"))
        .iter()
        .filter(|r| r.due.is_parts())
        .count();
    assert_eq!(parts_count, 2);
}

#[test]
fn id_lookup() {
    let reg = ObligationRegistry::load(&repo_root()).expect("load obligations.toml");
    assert!(reg.contains("PO-ATEL-01"));
    assert!(!reg.contains("PO-ATEL-11"));

    // Scratch decision-core obligation lookup (the contract N28c-01 relies on).
    assert!(reg.check_core_obligations(&["PO-ATEL-01"]).is_ok());
    assert!(
        reg.check_core_obligations(&["PO-ATEL-01", "PO-ATEL-05"])
            .is_ok()
    );
    let missing = reg
        .check_core_obligations(&["PO-ATEL-01", "PO-ATEL-11"])
        .expect_err("PO-ATEL-11 must not resolve");
    assert_eq!(missing, vec!["PO-ATEL-11".to_owned()]);
}

#[test]
fn bounds_recompute() {
    // Exact binomial acceptance counts: smallest c with P(X > c) <= 0.001.
    assert_eq!(bounds::binomial_upper_crit(10_000, 1, 100, 1, 1_000), 132);
    assert_eq!(bounds::binomial_upper_crit(10_000, 5, 100, 1, 1_000), 569);
    assert_eq!(bounds::binomial_upper_crit(512, 5, 100, 1, 1_000), 42);

    // Exact reachability count-pair totals: C(66, 2) = 2,145 and C(88, 2) = 3,828.
    assert_eq!(bounds::choose_2(66), 2_145);
    assert_eq!(bounds::choose_2(88), 3_828);

    // Exact 5th percentile of Beta(38, 2): root of 39x^38 - 38x^39 = 0.05 is 0.8840.
    let q05 = bounds::beta_38_2_fifth_percentile();
    let residual = (39.0 * q05.powi(38) - 38.0 * q05.powi(39) - 0.05).abs();
    assert!(
        residual < 1e-12,
        "Beta(38, 2) root residual too large: {residual}"
    );
    assert_eq!(format!("{q05:.4}"), "0.8840");

    // Committed file matches every recomputed bound.
    let reg = ObligationRegistry::load(&repo_root()).expect("load obligations.toml");
    bounds::verify_atelier_inventory_and_bounds(&reg)
        .expect("committed obligations.toml bounds must match recomputation");

    // Negative control (planted defect 4): changing PO-ATEL-01's 132 to 123 in a
    // synthetic copy must fail bounds verification naming PO-ATEL-01.
    let raw = committed_toml_string();
    let mutated = raw.replacen("at most 132 of 10^4", "at most 123 of 10^4", 1);
    assert_ne!(
        mutated, raw,
        "mutation must alter PO-ATEL-01 bound 132 -> 123"
    );

    let (_dir, syn_path) = write_synthetic_toml("bound_123", &mutated);
    let syn_reg = ObligationRegistry::from_path(&syn_path, None).expect("parse mutated file");
    let errs = bounds::verify_atelier_inventory_and_bounds(&syn_reg)
        .expect_err("mutated bound 123 must fail bounds recomputation");
    assert!(
        errs.iter()
            .any(|e| e.contains("PO-ATEL-01") && e.contains("132")),
        "error must name PO-ATEL-01 and expected bound 132, got {errs:?}"
    );
}

#[test]
fn single_obligations_file_in_repo() {
    let root = repo_root();
    let dups = find_duplicate_obligation_files(&root);
    assert!(
        dups.is_empty(),
        "no second obligations file may exist outside {OBLIGATIONS_PATH}, found: {dups:?}"
    );

    // Negative control: a second obligations file at registries/obligations.toml fails scan.
    let work = scratch_dir("dup_obligations_file");
    fs::create_dir_all(work.join("registries")).expect("mkdir registries");
    fs::write(
        work.join("registries/obligations.toml"),
        "# synthetic\nschema = \"frob.gauntlet.obligations/1\"\n",
    )
    .expect("write synthetic duplicate obligations.toml");
    let scratch_dups = find_duplicate_obligation_files(&work);
    assert_eq!(scratch_dups, vec!["registries/obligations.toml".to_owned()]);
}

#[test]
fn temp_dir_scratch_not_counted() {
    // 1. Live scratch copy created under std::env::temp_dir() must never trip the repo scan,
    //    even on RCH workers where TMPDIR lives inside the repository (.rch-tmp/).
    let (_scratch_root, scratch_toml) = write_synthetic_toml(
        "temp_dir_ignored",
        "# synthetic\nschema = \"frob.gauntlet.obligations/1\"\n",
    );
    assert!(scratch_toml.is_file());
    let repo_dups = find_duplicate_obligation_files(&repo_root());
    assert!(
        repo_dups.is_empty(),
        "scratch copy in std::env::temp_dir() must not be counted as duplicate, found: {repo_dups:?}"
    );

    // 2. Inside a synthetic repo tree, `.rch-tmp/`, `target/`, and a non-dot custom temp dir
    //    inside the repo are ignored, while `registries/obligations.toml` is still caught.
    let fake_repo = scratch_dir("temp_dir_nested_repo");
    let dot_tmp = fake_repo.join(".rch-tmp/nested");
    let custom_tmp = fake_repo.join("worker-tmp/nested");
    let target_dir = fake_repo.join("target/debug");
    let registries_dir = fake_repo.join("registries");
    for d in [&dot_tmp, &custom_tmp, &target_dir, &registries_dir] {
        fs::create_dir_all(d).expect("mkdir synthetic subdir");
    }
    let body = "# synthetic\nschema = \"frob.gauntlet.obligations/1\"\n";
    fs::write(dot_tmp.join("obligations.toml"), body).expect("write .rch-tmp copy");
    fs::write(custom_tmp.join("obligations.toml"), body).expect("write custom-tmp copy");
    fs::write(target_dir.join("obligations.toml"), body).expect("write target copy");

    let clean_dups =
        find_duplicate_obligation_files_excluding(&fake_repo, Some(&fake_repo.join("worker-tmp")));
    assert!(
        clean_dups.is_empty(),
        "temp/build copies must be ignored, got: {clean_dups:?}"
    );

    fs::write(registries_dir.join("obligations.toml"), body).expect("write registries copy");
    let caught_dups =
        find_duplicate_obligation_files_excluding(&fake_repo, Some(&fake_repo.join("worker-tmp")));
    assert_eq!(
        caught_dups,
        vec!["registries/obligations.toml".to_owned()],
        "registries/obligations.toml negative control must still be caught"
    );
}

#[test]
fn report_determinism_d0() {
    let reg = ObligationRegistry::load(&repo_root()).expect("load obligations.toml");
    let rep = ObligationsReport::from_registry(&reg, Some("28"));
    let first = rep.to_canonical_json().expect("first canonical render");
    let second = rep.to_canonical_json().expect("second canonical render");
    assert_eq!(
        first, second,
        "D0 canonical JSON output must be byte-identical"
    );
    json::admit(first.as_bytes(), &JsonLimits::default())
        .expect("canonical report must be strictly valid JSON");
}

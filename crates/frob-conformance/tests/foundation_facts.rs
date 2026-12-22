#![deny(unsafe_code)]

//! Foundation fact sheet tests (`N00-16`, §1.7, §0.1 rule 2, §0.6).
//!
//! Covers every named test-plan item of `N00-16`:
//! - `foundation_rows_cover_the_sheet`
//! - `foundation_constant_change_names_its_beads`
//! - `foundation_line_count_within_ten_percent`
//! - `eleven_behaviour_rows_link_admission_records`
//! - `shared_facts_are_one_row`
//!
//! Also covers negative controls (empty consequence refused; off-pin checkout reads pinned commit
//! via git) and CLI `--sheet foundation` + `--admissions-dir` end-to-end report filtering.
//! Never deletes files or directories (COMMON.md 9b).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::admission::{
    ADMISSION_SCHEMA, AdmissionCovers, AdmissionRecord, AdmissionStatus, HostInfo, RecordedBy,
};
use frob_conformance::sibling_facts::git::ReadSource;
use frob_conformance::sibling_facts::{
    AdmissionLinkStatus, DEFAULT_ADMISSIONS_DIR_REL, FactKind, FactRegistry, FactStatus, LoadError,
    ProbeOptions, ProbeReceipt, RepoPin, SIBLING_FACTS_REPORT_SCHEMA, extract_consequence_refs,
    load_admissions_from_dir, probe_all_with_options, run_cli,
};
use frob_core::json::{self, Limits};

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
    let dir = base
        .join("frob-foundation-facts-tests")
        .join(format!("{label}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

struct MiniGitRepo {
    dir: PathBuf,
}

impl MiniGitRepo {
    fn init(label: &str) -> Self {
        let dir = scratch_dir(label);
        run_git(&dir, &["init", "-q"]);
        Self { dir }
    }

    fn write(&self, rel: &str, content: &str) {
        let p = self.dir.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(&p, content).expect("write fixture file");
    }

    fn commit(&self, msg: &str) -> String {
        run_git(&self.dir, &["add", "-A"]);
        run_git(
            &self.dir,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                msg,
            ],
        );
        run_git_stdout(&self.dir, &["rev-parse", "HEAD"])
    }
}

fn run_git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "maintenance.auto")
        .env("GIT_CONFIG_VALUE_0", "false")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("launch git");
    assert!(
        out.status.success(),
        "git {args:?} failed in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn run_git_stdout(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "maintenance.auto")
        .env("GIT_CONFIG_VALUE_0", "false")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("launch git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn live_registry() -> FactRegistry {
    let reg_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("registry/sibling_facts.toml");
    FactRegistry::load_file(&reg_path).expect("load committed sibling_facts.toml")
}

fn make_admission_record(
    gate: &str,
    foundation: &str,
    status: AdmissionStatus,
    date: &str,
) -> AdmissionRecord {
    AdmissionRecord {
        schema: ADMISSION_SCHEMA.to_owned(),
        gate: gate.to_owned(),
        foundation: foundation.to_owned(),
        covers: AdmissionCovers::default(),
        repo_rev: "a".repeat(40),
        workspace: "core".to_owned(),
        stack_receipt: format!("sr:{}", "b".repeat(64)),
        sibling_rev: Some("c".repeat(40)),
        toolchain: "nightly-2026-08-31".to_owned(),
        harness_receipt: None,
        command: vec!["true".to_owned()],
        exit: if status == AdmissionStatus::Pass {
            0
        } else {
            1
        },
        output_hash: "d".repeat(64),
        output_excerpt: String::new(),
        measured: Vec::new(),
        controls: Vec::new(),
        facts_reread: Vec::new(),
        status,
        host: HostInfo {
            class: "m5-ultra".to_owned(),
            fingerprint: None,
        },
        recorded: RecordedBy {
            date: date.to_owned(),
            session: "reviewer-session".to_owned(),
            implemented_by: "impl-session".to_owned(),
        },
    }
}

#[test]
fn foundation_rows_cover_the_sheet() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root");
    // No separate foundation_facts.toml or second runner exists (N00-16 AC1).
    assert!(
        !repo_root
            .join("crates/frob-conformance/registry/foundation_facts.toml")
            .exists(),
        "must not define a separate foundation_facts.toml"
    );
    assert!(
        !repo_root.join("registries/foundation_facts.toml").exists(),
        "must not define registries/foundation_facts.toml"
    );

    let reg = live_registry();
    let sheet = reg.facts_for_sheet(Some("foundation"));
    assert!(
        sheet.len() >= 40,
        "foundation sheet must cover all ~40 checkable statements from §1.7 (found {})",
        sheet.len()
    );

    // Every statement in N00-16 Background naming a path or constant has a foundation row.
    let required_paths: &[(&str, &str)] = &[
        ("frankensim", "crates/fs-ga/src/lie.rs"),
        ("frankensim", "crates/fs-mbd/src/articulated.rs"),
        ("frankensim", "crates/fs-mbd/src/robot_models.rs"),
        ("frankensim", "crates/fs-contact/src/sustained/solve.rs"),
        ("frankensim", "crates/fs-contact/CONTRACT.md"),
        ("frankensim", "crates/fs-time/Cargo.toml"),
        ("frankensim", "crates/fs-dfo/Cargo.toml"),
        ("frankensim", "crates/fs-bo/Cargo.toml"),
        ("frankensim", "crates/fs-archive/Cargo.toml"),
        ("frankensim", "crates/fs-tropical/Cargo.toml"),
        ("frankensim", "crates/fs-race/Cargo.toml"),
        ("frankensim", "crates/fs-eproc/Cargo.toml"),
        ("frankensim", "crates/fs-uq/Cargo.toml"),
        ("frankensim", "crates/fs-voi/Cargo.toml"),
        ("frankensim", "crates/fs-sos/Cargo.toml"),
        ("frankensim", "crates/fs-regime/Cargo.toml"),
        ("frankensim", "crates/fs-checker/Cargo.toml"),
        ("frankensim", "crates/fs-spectral/src/floquet.rs"),
        ("frankensim", "crates/fs-topopt/Cargo.toml"),
        ("frankensim", "crates/fs-toleralloc/Cargo.toml"),
        ("frankensim", "crates/fs-solid/Cargo.toml"),
        ("frankensim", "crates/fs-material/Cargo.toml"),
        ("frankensim", "crates/fs-phs/Cargo.toml"),
        ("frankensim", "crates/fs-tribo/Cargo.toml"),
        ("frankensim", "crates/fs-lbm/Cargo.toml"),
        ("frankensim", "docs/ACCELERATOR_DOCTRINE.md"),
        (
            "frankensim",
            "apps/instrument-lab/render-gpu-piano/src/kernel.h",
        ),
        (
            "frankensim",
            "apps/instrument-lab/render-gpu-piano/src/cuda.rs",
        ),
        (
            "frankensim",
            "apps/instrument-lab/render-gpu-piano/src/metal.rs",
        ),
        (
            "frankensim",
            "apps/instrument-lab/render-gpu-piano/src/emulate.rs",
        ),
        ("frankensim", "crates/fs-qty/src/lib.rs"),
        ("frankensim", "crates/fs-mbd/src/lib.rs"),
        ("frankentorch", "crates/ft-core/src/lib.rs"),
        ("frankentorch", "crates/ft-kernel-metal/src/compute.rs"),
        ("fastmcp_rust", "crates/fastmcp/src/lib.rs"),
        ("fastmcp_rust", "README.md"),
        ("franken_lean", "crates/fln-anvil"),
        ("frankensympy", "crates/fsym-core/src/real_roots.rs"),
        ("frankensympy", "crates/fsym-polys/src/checked_groebner.rs"),
    ];

    let present: BTreeSet<(&str, &str)> = sheet
        .iter()
        .map(|r| (r.repo.as_str(), r.path.as_str()))
        .collect();
    for &(repo, path) in required_paths {
        assert!(
            present.contains(&(repo, path)),
            "foundation sheet missing required fact for {repo}:{path}"
        );
    }

    // Every foundation row has a non-empty consequence.
    for row in &sheet {
        assert!(
            !row.consequence.trim().is_empty(),
            "foundation row `{}` has empty consequence",
            row.id
        );
    }
}

#[test]
fn foundation_constant_change_names_its_beads() {
    let reg = live_registry();
    let cap_row = reg
        .get("SF-FSIM-007")
        .expect("SF-FSIM-007 capacity row must exist");
    assert!(
        cap_row.belongs_to_sheet("foundation"),
        "SF-FSIM-007 must belong to foundation sheet"
    );

    // Build a synthetic FrankenSim repo whose pinned commit has MAX_CONTACTS = 64.
    let repo = MiniGitRepo::init("max-contacts-64");
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 64;\n",
    );
    let rev = repo.commit("plant MAX_CONTACTS=64");

    let single = FactRegistry {
        schema: reg.schema.clone(),
        facts: vec![cap_row.clone()],
    };
    let receipt = ProbeReceipt::from_pins(vec![RepoPin {
        fd: "FD-FSIM".into(),
        repo: "frankensim".into(),
        dir: repo.dir.clone(),
        pin_rev: rev,
    }]);
    let opts = ProbeOptions {
        sheet: Some("foundation".into()),
        admissions: BTreeMap::new(),
    };
    let report = probe_all_with_options(&single, &receipt, &opts).expect("probe planted 64");
    assert_eq!(report.schema, SIBLING_FACTS_REPORT_SCHEMA);
    assert_eq!(report.facts.len(), 1);
    assert_eq!(report.facts[0].status, FactStatus::Changed);
    assert_eq!(report.facts[0].observed, "64");

    let refs = extract_consequence_refs(&report.facts[0].consequence);
    assert!(
        refs.iter().any(|r| r == "N33a-14"),
        "capacity consequence must name N33a-14; got {refs:?}"
    );
    assert!(
        refs.iter().any(|r| r == "BET-34"),
        "capacity consequence must name BET-34; got {refs:?}"
    );
}

#[test]
fn foundation_line_count_within_ten_percent() {
    let reg = live_registry();
    let fln_row = reg
        .get("SF-FLN-001")
        .expect("SF-FLN-001 fln-anvil line-count row must exist");
    assert_eq!(fln_row.kind, FactKind::LineCount);
    let tol = fln_row
        .tolerance
        .expect("SF-FLN-001 must declare 10% tolerance");
    assert_eq!(tol.canonical_string(), "1/10");

    let recorded: usize = fln_row
        .read
        .value
        .parse()
        .expect("SF-FLN-001 read.value must be integer lines");

    let repo = MiniGitRepo::init("fln-anvil-tol");
    // Within +8% -> Unchanged
    let within_lines = recorded + (recorded * 8 / 100);
    repo.write(
        "crates/fln-anvil/src/lib.rs",
        &"// line\n".repeat(within_lines),
    );
    let rev_ok = repo.commit("within 10%");

    // Beyond +15% -> Changed
    let beyond_lines = recorded + (recorded * 15 / 100);
    repo.write(
        "crates/fln-anvil/src/lib.rs",
        &"// line\n".repeat(beyond_lines),
    );
    let rev_changed = repo.commit("beyond 10%");

    let single = FactRegistry {
        schema: reg.schema.clone(),
        facts: vec![fln_row.clone()],
    };
    let opts = ProbeOptions {
        sheet: Some("foundation".into()),
        admissions: BTreeMap::new(),
    };

    let rep_ok = probe_all_with_options(
        &single,
        &ProbeReceipt::from_pins(vec![RepoPin {
            fd: "FD-FLN".into(),
            repo: "franken_lean".into(),
            dir: repo.dir.clone(),
            pin_rev: rev_ok,
        }]),
        &opts,
    )
    .expect("probe within 10%");
    assert_eq!(rep_ok.facts[0].status, FactStatus::Unchanged);

    let rep_changed = probe_all_with_options(
        &single,
        &ProbeReceipt::from_pins(vec![RepoPin {
            fd: "FD-FLN".into(),
            repo: "franken_lean".into(),
            dir: repo.dir.clone(),
            pin_rev: rev_changed,
        }]),
        &opts,
    )
    .expect("probe beyond 10%");
    assert_eq!(rep_changed.facts[0].status, FactStatus::Changed);
}

#[test]
fn eleven_behaviour_rows_link_admission_records() {
    let reg = live_registry();
    let beh: Vec<_> = reg
        .facts_for_sheet(Some("foundation"))
        .into_iter()
        .filter(|r| r.kind == FactKind::Behaviour)
        .collect();
    assert_eq!(
        beh.len(),
        11,
        "foundation sheet must have exactly 11 behaviour rows (5 reported defects + 6 later facts)"
    );

    let mut admissions = BTreeMap::new();
    for (idx, row) in beh.iter().enumerate() {
        let gate = row
            .admission
            .as_deref()
            .expect("every behaviour row must name its INT-* admission gate");
        assert!(
            gate.starts_with("INT-"),
            "behaviour row `{}` admission `{gate}` must be an INT-* gate",
            row.id
        );
        // Exercise all three link statuses across the eleven rows.
        let status = match idx % 3 {
            0 => AdmissionLinkStatus::DefectPresent,
            1 => AdmissionLinkStatus::DefectFixed,
            _ => AdmissionLinkStatus::NotRun,
        };
        admissions.entry(gate.to_owned()).or_insert(status);
    }

    let beh_reg = FactRegistry {
        schema: reg.schema.clone(),
        facts: beh.into_iter().cloned().collect(),
    };
    let report = probe_all_with_options(
        &beh_reg,
        &ProbeReceipt::from_pins(Vec::new()),
        &ProbeOptions {
            sheet: Some("foundation".into()),
            admissions: admissions.clone(),
        },
    )
    .expect("probe behaviour rows with admission statuses");
    assert_eq!(report.facts.len(), 11);
    for fact in &report.facts {
        let gate = fact.admission.as_deref().expect("admission on report row");
        match admissions[gate] {
            AdmissionLinkStatus::DefectPresent => {
                assert_eq!(fact.status, FactStatus::BehaviourDefectPresent);
                assert_eq!(fact.observed, "defect-present");
            }
            AdmissionLinkStatus::DefectFixed => {
                assert_eq!(fact.status, FactStatus::BehaviourDefectFixed);
                assert_eq!(fact.observed, "defect-fixed");
            }
            AdmissionLinkStatus::NotRun => {
                assert_eq!(fact.status, FactStatus::BehaviourNotRun);
                assert_eq!(fact.observed, "not-run");
            }
        }
    }
}

#[test]
fn shared_facts_are_one_row() {
    let reg = live_registry();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &reg.facts {
        *counts.entry(row.id.as_str()).or_insert(0) += 1;
    }

    // Contact capacity (`SF-FSIM-007`) and nightly generic_const_exprs (`SF-FSIM-005`)
    // appear exactly once in the registry and belong to both `suite` and `foundation`.
    for shared_id in ["SF-FSIM-005", "SF-FSIM-007", "SF-FSIM-016", "SF-FT-001"] {
        assert_eq!(
            counts.get(shared_id).copied().unwrap_or(0),
            1,
            "shared fact `{shared_id}` must appear exactly once"
        );
        let row = reg.get(shared_id).expect("shared row present");
        assert!(row.belongs_to_sheet("suite"), "{shared_id} in suite");
        assert!(
            row.belongs_to_sheet("foundation"),
            "{shared_id} in foundation"
        );
    }

    // No duplicate (repo, kind, path, pattern) on the capacity or nightly-feature facts.
    let cap_rows: Vec<_> = reg
        .facts
        .iter()
        .filter(|r| {
            r.repo == "frankensim"
                && r.kind == FactKind::Constant
                && r.path == "crates/fs-contact/src/sustained/solve.rs"
        })
        .collect();
    assert_eq!(cap_rows.len(), 1, "MAX_CONTACTS must be one single row");

    let qty_rows: Vec<_> = reg
        .facts
        .iter()
        .filter(|r| {
            r.repo == "frankensim"
                && r.kind == FactKind::Attribute
                && r.path == "crates/fs-qty/src/lib.rs"
        })
        .collect();
    assert_eq!(
        qty_rows.len(),
        1,
        "fs-qty generic_const_exprs must be one single row"
    );
}

#[test]
fn cli_report_sheet_foundation_links_admissions_dir() {
    let work = scratch_dir("cli-foundation-admissions");
    let repo = MiniGitRepo::init("cli-foundation-repo");
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 256;\n",
    );
    let pin = repo.commit("seed 256");

    let lock_path = work.join("franken-stack.lock");
    fs::write(
        &lock_path,
        format!(
            "toolchain = \"nightly-2026-08-31\"\n\n\
             [[foundation]]\nid = \"FD-FSIM\"\nname = \"frankensim\"\n\
             path = \"{}\"\ngit_rev = \"{pin}\"\n",
            repo.dir.display()
        ),
    )
    .expect("write lock");

    let reg_path = work.join("sibling_facts.toml");
    fs::write(
        &reg_path,
        format!(
            r#"schema = "frob.sibling-facts/1"

[[fact]]
id = "SF-FSIM-001"
repo = "frankensim"
kind = "file-exists"
path = "crates/fs-contact/src/sustained/solve.rs"
read = {{ value = "exists", date = "2026-12-22", rev = "{}" }}
cited_by = ["INT-FSIM-01"]
sheet = "suite"
label = "FACT"
consequence = "Suite-only row must be excluded by --sheet foundation."

[[fact]]
id = "SF-FSIM-007"
repo = "frankensim"
kind = "constant"
path = "crates/fs-contact/src/sustained/solve.rs"
pattern = "pub const MAX_CONTACTS: usize = (\\d+)"
read = {{ value = "256", date = "2026-12-22", rev = "{}" }}
cited_by = ["INT-FSIM-04"]
sheet = "suite"
extra_sheets = ["foundation"]
label = "FACT"
consequence = "Shared row must appear in --sheet foundation (N33a-14, BET-34)."

[[fact]]
id = "SF-FSIM-064"
repo = "frankensim"
kind = "behaviour"
path = "crates/fs-mbd/src/planar_drive.rs"
read = {{ value = "not-run", date = "2026-12-22", rev = "{}" }}
cited_by = ["INT-FSIM-05"]
admission = "INT-FSIM-05"
sheet = "foundation"
label = "FACT-to-recheck"
consequence = "Linked to INT-FSIM-05 admission record."

[[fact]]
id = "SF-FNP-002"
repo = "franken_numpy"
kind = "behaviour"
path = "crates/fnp-ndarray/src/lib.rs"
read = {{ value = "not-run", date = "2026-12-22", rev = "1c6450814ade" }}
cited_by = ["INT-FNP-02"]
admission = "INT-FNP-02"
sheet = "foundation"
label = "FACT-to-recheck"
consequence = "Linked to INT-FNP-02 admission record."
"#,
            &pin[..12],
            &pin[..12],
            &pin[..12]
        ),
    )
    .expect("write registry");

    let adm_dir = work.join("admissions");
    fs::create_dir_all(adm_dir.join("INT-FSIM-05")).expect("mkdir INT-FSIM-05");
    fs::create_dir_all(adm_dir.join("INT-FNP-02")).expect("mkdir INT-FNP-02");

    // Older INT-FSIM-05 Pass superseded by newer Fail -> DefectPresent.
    let old_pass = make_admission_record(
        "INT-FSIM-05",
        "FD-FSIM",
        AdmissionStatus::Pass,
        "2026-12-20T00:00:00Z",
    );
    let new_fail = make_admission_record(
        "INT-FSIM-05",
        "FD-FSIM",
        AdmissionStatus::Fail,
        "2026-12-22T00:00:00Z",
    );
    let fnp_pass = make_admission_record(
        "INT-FNP-02",
        "FD-FNP",
        AdmissionStatus::Pass,
        "2026-12-22T00:00:00Z",
    );
    fs::write(
        adm_dir.join("INT-FSIM-05/001.json"),
        old_pass.to_canonical_bytes().expect("canon").as_bytes(),
    )
    .expect("write old pass");
    fs::write(
        adm_dir.join("INT-FSIM-05/002.json"),
        new_fail.to_canonical_bytes().expect("canon").as_bytes(),
    )
    .expect("write new fail");
    fs::write(
        adm_dir.join("INT-FNP-02/001.json"),
        fnp_pass.to_canonical_bytes().expect("canon").as_bytes(),
    )
    .expect("write fnp pass");

    let out = run_cli([
        "report",
        "--sheet",
        "foundation",
        "--lock",
        lock_path.to_str().expect("utf8 lock path"),
        "--registry",
        reg_path.to_str().expect("utf8 reg path"),
        "--admissions-dir",
        adm_dir.to_str().expect("utf8 adm path"),
    ])
    .expect("CLI foundation report must succeed");

    let parsed = json::admit(out.as_bytes(), &Limits::default()).expect("valid canonical JSON");
    let root = parsed.value();
    assert_eq!(
        root.get("schema").and_then(|v| v.as_str()),
        Some(SIBLING_FACTS_REPORT_SCHEMA)
    );
    assert_eq!(
        root.get("sheet_filter").and_then(|v| v.as_str()),
        Some("foundation")
    );
    let facts = root
        .get("facts")
        .and_then(|v| v.as_array())
        .expect("facts array");
    let ids: Vec<&str> = facts
        .iter()
        .filter_map(|f| f.get("id").and_then(|v| v.as_str()))
        .collect();
    assert_eq!(ids, vec!["SF-FSIM-007", "SF-FSIM-064", "SF-FNP-002"]);

    let by_id: BTreeMap<&str, (&str, &str)> = facts
        .iter()
        .map(|f| {
            (
                f.get("id").and_then(|v| v.as_str()).expect("id"),
                (
                    f.get("status").and_then(|v| v.as_str()).expect("status"),
                    f.get("observed")
                        .and_then(|v| v.as_str())
                        .expect("observed"),
                ),
            )
        })
        .collect();
    assert_eq!(by_id["SF-FSIM-007"], ("unchanged", "256"));
    assert_eq!(by_id["SF-FSIM-064"], ("defect-present", "defect-present"));
    assert_eq!(by_id["SF-FNP-002"], ("defect-fixed", "defect-fixed"));

    // Verify load_admissions_from_dir parses committed repo admissions without error.
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root");
    let live_adm = load_admissions_from_dir(&repo_root.join(DEFAULT_ADMISSIONS_DIR_REL))
        .expect("committed receipts/admissions must parse cleanly");
    if let Some(st) = live_adm.get("INT-FSIM-01") {
        assert_eq!(*st, AdmissionLinkStatus::DefectFixed);
    }
}

#[test]
fn negative_control_empty_consequence_is_refused() {
    let bad = r#"
schema = "frob.sibling-facts/1"

[[fact]]
id = "SF-FSIM-999"
repo = "frankensim"
kind = "file-exists"
path = "Cargo.toml"
read = { value = "exists", date = "2026-12-22", rev = "a6633996dbf7" }
cited_by = ["INT-FSIM-01"]
sheet = "foundation"
label = "FACT"
consequence = "   "
"#;
    let err = FactRegistry::parse_str(bad).expect_err("empty consequence must be refused");
    assert!(
        matches!(&err, LoadError::Validation(msg) if msg.contains("consequence")),
        "unexpected error: {err}"
    );
}

#[test]
fn negative_control_off_pin_checkout_reads_pinned_commit_via_git() {
    let reg = live_registry();
    let metal_cap = reg
        .get("SF-FT-002")
        .expect("SF-FT-002 Metal MAX_ARGUMENTS row");

    let repo = MiniGitRepo::init("off-pin-checkout");
    repo.write(
        "crates/ft-kernel-metal/src/compute.rs",
        "pub const MAX_ARGUMENTS: usize = 31;\n",
    );
    let pinned_rev = repo.commit("pinned 31");

    // Advance HEAD to a newer commit with MAX_ARGUMENTS = 64; checkout is now off-pin.
    repo.write(
        "crates/ft-kernel-metal/src/compute.rs",
        "pub const MAX_ARGUMENTS: usize = 64;\n",
    );
    let head_rev = repo.commit("moved checkout to 64");
    assert_ne!(pinned_rev, head_rev);

    let single = FactRegistry {
        schema: reg.schema.clone(),
        facts: vec![metal_cap.clone()],
    };
    let receipt = ProbeReceipt::from_pins(vec![RepoPin {
        fd: "FD-FT".into(),
        repo: "frankentorch".into(),
        dir: repo.dir.clone(),
        pin_rev: pinned_rev.clone(),
    }]);
    let report = probe_all_with_options(
        &single,
        &receipt,
        &ProbeOptions {
            sheet: Some("foundation".into()),
            admissions: BTreeMap::new(),
        },
    )
    .expect("off-pin checkout must not refuse; it reads pinned commit via git");
    assert_eq!(report.facts[0].status, FactStatus::Unchanged);
    assert_eq!(report.facts[0].observed, "31");
    assert_eq!(report.facts[0].pin, pinned_rev);
    assert_eq!(report.facts[0].read_source, Some(ReadSource::GitPin));
    assert_eq!(report.repos[0].head, head_rev);
}

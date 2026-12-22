#![deny(unsafe_code)]

//! Unit and integration tests for the sibling fact registry and pin-safe probe runner
//! (`N33a-09`, §33 preamble, §33.2–§33.4, §16.4).
//!
//! Covers all seventeen named test-plan items on synthetic mini-repositories plus
//! schema/consequence validation, read-only byte-identity & D0 determinism, live-dependency
//! pin perturbation, and live FrankenSim probing when the sibling checkout is present.
//! Never deletes files or directories (COMMON.md 9b).

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::sibling_facts::git::{GitReadError, ReadSource};
use frob_conformance::sibling_facts::{
    AdmissionLinkStatus, DispositionKind, FactRegistry, FactStatus, LoadError, PinMoveDisposition,
    ProbeError, ProbeOptions, ProbeReceipt, RepoPin, SIBLING_FACTS_REPORT_SCHEMA, SUITE_SEED_ROWS,
    audit_pin_move, check_failures, extract_consequence_refs, probe_all_with_options, run_cli,
    validate_suite_seeds, verify_append_only,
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
        .join("frob-sibling-facts-tests")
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
        run_git(&dir, &["init", "-q"], &[]);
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
        self.commit_at(msg, "2026-11-21T12:00:00Z")
    }

    fn commit_at(&self, msg: &str, iso_utc: &str) -> String {
        run_git(&self.dir, &["add", "-A"], &[]);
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
            &[
                ("GIT_AUTHOR_DATE", iso_utc),
                ("GIT_COMMITTER_DATE", iso_utc),
            ],
        );
        run_git_stdout(&self.dir, &["rev-parse", "HEAD"])
    }
}

fn run_git(dir: &Path, args: &[&str], envs: &[(&str, &str)]) {
    let mut cmd = Command::new("git");
    // A commit may start background maintenance, whose lock file then appears in the comparisons.
    cmd.args(["-c", "maintenance.auto=false"]);
    cmd.arg("-C").arg(dir).args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("launch git");
    assert!(
        out.status.success(),
        "git {args:?} failed in {}:\nstdout: {}\nstderr: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn run_git_stdout(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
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

fn receipt_for(repo: &str, fd: &str, dir: &Path, pin_rev: &str) -> ProbeReceipt {
    ProbeReceipt::from_pins(vec![RepoPin {
        fd: fd.into(),
        repo: repo.into(),
        dir: dir.to_path_buf(),
        pin_rev: pin_rev.into(),
    }])
}

fn single_fact_toml(body: &str) -> FactRegistry {
    let full = format!("schema = \"frob.sibling-facts/1\"\n\n{body}\n");
    FactRegistry::parse_str(&full).expect("parse synthetic sibling_facts TOML")
}

fn snapshot_tree_bytes(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, cur: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let mut entries: Vec<_> = fs::read_dir(cur)
            .expect("read_dir")
            .flatten()
            .map(|e| e.path())
            .collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                walk(base, &p, out);
            } else if p.is_file() {
                let rel = p
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, fs::read(&p).expect("read file bytes"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn live_registry_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("registry/sibling_facts.toml")
}

#[test]
fn probe_constant_reads_capture() {
    let repo = MiniGitRepo::init("const-reads");
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 21;\n",
    );
    let rev = repo.commit("seed MAX_CONTACTS=21");
    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-007"
repo = "frankensim"
kind = "constant"
path = "crates/fs-contact/src/sustained/solve.rs"
pattern = "pub const MAX_CONTACTS: usize = (\\d+)"
read = { value = "21", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-04", "INT-FSIM-07"]
posture = "over-capacity contact sets refuse by name; capacity is a field of RefereeContact"
sheet = "suite"
label = "FACT"
consequence = "RefereeContact (N33a-14) and BET-34 lean on MAX_CONTACTS = 21."
"#,
    );
    let receipt = receipt_for("frankensim", "FD-FSIM", &repo.dir, &rev);
    let report = probe_all_with_options(&reg, &receipt, &ProbeOptions::default()).expect("probe");
    assert_eq!(report.facts.len(), 1);
    assert_eq!(report.facts[0].observed, "21");
    assert_eq!(report.facts[0].status, FactStatus::Unchanged);
    assert!(report.stale_fact.is_empty());
    assert!(report.postures_to_review.is_empty());
}

#[test]
fn probe_constant_changed() {
    let repo = MiniGitRepo::init("const-changed");
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 24;\n",
    );
    let rev = repo.commit("bump MAX_CONTACTS=24");
    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-007"
repo = "frankensim"
kind = "constant"
path = "crates/fs-contact/src/sustained/solve.rs"
pattern = "pub const MAX_CONTACTS: usize = (\\d+)"
read = { value = "21", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-04", "INT-FSIM-07"]
posture = "over-capacity contact sets refuse by name; capacity is a field of RefereeContact"
sheet = "suite"
label = "FACT"
consequence = "RefereeContact (N33a-14) and BET-34 lean on MAX_CONTACTS = 21."
"#,
    );
    let receipt = receipt_for("frankensim", "FD-FSIM", &repo.dir, &rev);
    let report = probe_all_with_options(&reg, &receipt, &ProbeOptions::default()).expect("probe");
    assert_eq!(report.facts[0].observed, "24");
    assert_eq!(report.facts[0].status, FactStatus::Changed);
    assert_eq!(report.summary.changed, 1);
}

#[test]
fn probe_reads_at_pin_not_worktree() {
    let repo = MiniGitRepo::init("pin-not-worktree");
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 21;\n",
    );
    let pin = repo.commit("pinned 21");
    // Dirty the working tree with 24 without committing.
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 24;\n",
    );
    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-007"
repo = "frankensim"
kind = "constant"
path = "crates/fs-contact/src/sustained/solve.rs"
pattern = "pub const MAX_CONTACTS: usize = (\\d+)"
read = { value = "21", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-04", "INT-FSIM-07"]
posture = "capacity posture"
sheet = "suite"
label = "FACT"
consequence = "Capacity must be read at pin, not dirty worktree."
"#,
    );
    let receipt = receipt_for("frankensim", "FD-FSIM", &repo.dir, &pin);
    let report = probe_all_with_options(&reg, &receipt, &ProbeOptions::default()).expect("probe");
    assert_eq!(report.facts[0].observed, "21");
    assert_eq!(report.facts[0].status, FactStatus::Unchanged);
    assert_eq!(report.facts[0].read_source, Some(ReadSource::GitPin));
    assert!(report.repos[0].dirty);
}

#[test]
fn probe_git_log_count() {
    let repo = MiniGitRepo::init("git-log-count");
    // 1 commit outside the 30-day window (2026-09-01).
    repo.write("crates/fs-mbd/src/lib.rs", "// old\n");
    repo.commit_at("old commit", "2026-09-01T12:00:00Z");

    // 5 commits on 3 distinct days inside [2026-10-22, 2026-11-21].
    repo.write("crates/fs-mbd/src/lib.rs", "// d1 c1\n");
    repo.commit_at("day1 c1", "2026-11-01T10:00:00Z");
    repo.write("crates/fs-mbd/src/lib.rs", "// d1 c2\n");
    repo.commit_at("day1 c2", "2026-11-01T16:00:00Z");
    repo.write("crates/fs-mbd/src/lib.rs", "// d2 c3\n");
    repo.commit_at("day2 c3", "2026-11-10T09:00:00Z");
    repo.write("crates/fs-mbd/src/lib.rs", "// d3 c4\n");
    repo.commit_at("day3 c4", "2026-11-21T08:00:00Z");
    repo.write("crates/fs-mbd/src/lib.rs", "// d3 c5\n");
    let pin = repo.commit_at("day3 c5", "2026-11-21T18:00:00Z");

    // Unrelated commit on another path should not be counted.
    repo.write("crates/other/src/lib.rs", "// unrelated\n");
    let head_pin = repo.commit_at("unrelated", "2026-11-21T19:00:00Z");
    let _ = pin;

    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-001"
repo = "frankensim"
kind = "git-log-count"
path = "crates/fs-mbd"
window_days = 30
read = { value = "5 commits on 3 distinct days", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["BET-04", "KILL-FSIM"]
sheet = "suite"
label = "FACT"
consequence = "Tracks 30-day churn of fs-mbd for BET-04 and KILL-FSIM."
"#,
    );
    let receipt = receipt_for("frankensim", "FD-FSIM", &repo.dir, &head_pin);
    let report = probe_all_with_options(&reg, &receipt, &ProbeOptions::default()).expect("probe");
    assert_eq!(report.facts[0].observed, "5 commits on 3 distinct days");
    assert_eq!(report.facts[0].status, FactStatus::Unchanged);
}

#[test]
fn probe_closure_counts() {
    let repo = MiniGitRepo::init("closure-counts");
    // Four manifests: a -> b, b -> c, a -> opt_d (optional, must be excluded!).
    repo.write(
        "crates/crate-a/Cargo.toml",
        r#"[package]
name = "crate-a"
version = "0.1.0"
edition = "2024"

[dependencies]
crate-b = { path = "../crate-b" }
crate-d = { path = "../crate-d", optional = true }
"#,
    );
    repo.write("crates/crate-a/src/lib.rs", "pub fn a() {}\n// line2\n"); // 2 lines

    repo.write(
        "crates/crate-b/Cargo.toml",
        r#"[package]
name = "crate-b"
version = "0.1.0"
edition = "2024"

[dependencies]
crate-c = { path = "../crate-c" }
"#,
    );
    repo.write("crates/crate-b/src/lib.rs", "1\n2\n3\n"); // 3 lines

    repo.write(
        "crates/crate-c/Cargo.toml",
        r#"[package]
name = "crate-c"
version = "0.1.0"
edition = "2024"
"#,
    );
    repo.write("crates/crate-c/src/lib.rs", "1\n2\n3\n4\n5\n"); // 5 lines

    repo.write(
        "crates/crate-d/Cargo.toml",
        r#"[package]
name = "crate-d"
version = "0.1.0"
edition = "2024"
"#,
    );
    repo.write(
        "crates/crate-d/src/lib.rs",
        "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n",
    ); // 10 lines (optional!)

    let pin = repo.commit("4-crate closure graph");

    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-008"
repo = "frankensim"
kind = "closure"
path = "crates"
scope = "total"
crates = ["crate-a"]
read = { value = "3 crates, 10 lines", date = "2026-11-21", rev = "483d09c682f2" }
tolerance = "0.05"
cited_by = ["INT-FSIM-01"]
sheet = "suite"
label = "FACT"
consequence = "Verifies exact non-optional transitive closure count and src line total."

[[fact]]
id = "SF-FSIM-009"
repo = "frankensim"
kind = "closure"
path = "crates"
scope = "other"
crates = ["crate-a"]
read = { value = "2 crates, 8 lines", date = "2026-11-21", rev = "483d09c682f2" }
tolerance = "0.05"
cited_by = ["INT-FSIM-01"]
sheet = "suite"
label = "FACT"
consequence = "Verifies other-crates closure excluding seed crate."
"#,
    );
    let receipt = receipt_for("frankensim", "FD-FSIM", &repo.dir, &pin);
    let report = probe_all_with_options(&reg, &receipt, &ProbeOptions::default()).expect("probe");
    assert_eq!(report.facts[0].observed, "3 crates, 10 lines");
    assert_eq!(report.facts[0].status, FactStatus::Unchanged);
    assert_eq!(report.facts[1].observed, "2 crates, 8 lines");
    assert_eq!(report.facts[1].status, FactStatus::Unchanged);
}

#[test]
fn probe_lock_entry() {
    let repo = MiniGitRepo::init("lock-entry");
    repo.write(
        "Cargo.lock",
        r#"version = 4

[[package]]
name = "nalgebra"
version = "0.35.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "asupersync"
version = "0.5.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "asupersync"
version = "0.6.2"
"#,
    );
    let pin = repo.commit("fixture Cargo.lock with duplicate package name");

    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-011"
repo = "frankensim"
kind = "lock-entry"
path = "Cargo.lock"
pattern = "nalgebra"
read = { value = "0.35.0 (registry+https://github.com/rust-lang/crates.io-index)", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-01"]
sheet = "suite"
label = "FACT"
consequence = "Tracks nalgebra version and source in lockfile."

[[fact]]
id = "SF-FSIM-004"
repo = "frankensim"
kind = "lock-entry"
path = "Cargo.lock"
pattern = "asupersync"
read = { value = "0.5.0 (registry+https://github.com/rust-lang/crates.io-index); 0.6.2 (path)", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-ASUP-01"]
sheet = "suite"
label = "FACT"
consequence = "Two versions of asupersync must both be reported."
"#,
    );
    let receipt = receipt_for("frankensim", "FD-FSIM", &repo.dir, &pin);
    let report = probe_all_with_options(&reg, &receipt, &ProbeOptions::default()).expect("probe");
    assert_eq!(
        report.facts[0].observed,
        "0.35.0 (registry+https://github.com/rust-lang/crates.io-index)"
    );
    assert_eq!(report.facts[0].status, FactStatus::Unchanged);
    assert_eq!(
        report.facts[1].observed,
        "0.5.0 (registry+https://github.com/rust-lang/crates.io-index); 0.6.2 (path)"
    );
    assert_eq!(report.facts[1].status, FactStatus::Unchanged);
}

#[test]
fn probe_unreadable_on_missing_file() {
    let repo = MiniGitRepo::init("missing-file");
    repo.write("README.md", "hello\n");
    let pin = repo.commit("no solve.rs");

    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-007"
repo = "frankensim"
kind = "constant"
path = "crates/fs-contact/src/sustained/solve.rs"
pattern = "pub const MAX_CONTACTS: usize = (\\d+)"
read = { value = "21", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-04"]
sheet = "suite"
label = "FACT"
consequence = "Deleted file must be unreadable, never unchanged."
"#,
    );
    let receipt = receipt_for("frankensim", "FD-FSIM", &repo.dir, &pin);
    let report = probe_all_with_options(&reg, &receipt, &ProbeOptions::default()).expect("probe");
    assert_eq!(report.facts[0].status, FactStatus::Unreadable);
    assert_eq!(report.summary.unreadable, 1);
    assert_eq!(report.summary.unchanged, 0);
}

#[test]
fn manifest_recorded_missing_reads_unchanged_until_it_comes_back() {
    let repo = MiniGitRepo::init("manifest-missing");
    repo.write("README.md", "the crate was folded into another\n");
    let gone = repo.commit("no fs-g1-train");
    let fact = |value: &str| {
        single_fact_toml(&format!(
            r#"
[[fact]]
id = "SF-FSIM-017"
repo = "frankensim"
kind = "manifest-field"
path = "crates/fs-g1-train/Cargo.toml"
pattern = "dependencies.libm"
read = {{ value = "{value}", date = "2026-12-21", rev = "483d09c682f2" }}
cited_by = ["ADR-SUITE-01"]
sheet = "suite"
label = "FACT"
consequence = "A removed manifest is recorded as missing, or it is unreadable."
"#
        ))
    };
    let read = |value: &str, pin: &str| {
        let receipt = receipt_for("frankensim", "FD-FSIM", &repo.dir, pin);
        let report = probe_all_with_options(&fact(value), &receipt, &ProbeOptions::default())
            .expect("probe");
        (report.facts[0].status, report.facts[0].observed.clone())
    };

    assert_eq!(
        read("missing", &gone),
        (FactStatus::Unchanged, "missing".to_owned())
    );
    // Recorded with a value, the absent manifest is still unreadable, never unchanged.
    assert_eq!(read("0.2", &gone).0, FactStatus::Unreadable);

    repo.write(
        "crates/fs-g1-train/Cargo.toml",
        "[package]\nname = \"fs-g1-train\"\n\n[dependencies]\nlibm = \"0.2\"\n",
    );
    let back = repo.commit("fs-g1-train is back");
    assert_eq!(
        read("missing", &back),
        (FactStatus::Changed, "present".to_owned())
    );
    assert_eq!(read("0.2", &back).0, FactStatus::Unchanged);
}

#[test]
fn line_count_flag_threshold() {
    let make_lines = |n: usize| -> String {
        let mut s = String::with_capacity(n * 8);
        for i in 0..n {
            s.push_str(&format!("// l{i}\n"));
        }
        s
    };

    // Case 1: 1,000 -> 1,040 under default 5% -> unchanged with "1040" recorded.
    let r1 = MiniGitRepo::init("lc-1040");
    r1.write("crates/sample/src/lib.rs", &make_lines(1_040));
    let p1 = r1.commit("1040 lines");

    // Case 2: 1,000 -> 1,060 under default 5% -> changed; under tolerance = 0.10 -> unchanged.
    let r2 = MiniGitRepo::init("lc-1060");
    r2.write("crates/sample/src/lib.rs", &make_lines(1_060));
    let p2 = r2.commit("1060 lines");

    // Case 3: 1,000 -> 1,110 under tolerance = 0.10 -> changed.
    let r3 = MiniGitRepo::init("lc-1110");
    r3.write("crates/sample/src/lib.rs", &make_lines(1_110));
    let p3 = r3.commit("1110 lines");

    let reg_default = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-013"
repo = "frankensim"
kind = "line-count"
path = "crates/sample"
scope = "src"
read = { value = "1000", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["ADR-SUITE-01"]
sheet = "suite"
label = "FACT"
consequence = "Default 5% tolerance on line-count."
"#,
    );
    let reg_ten = single_fact_toml(
        r#"
[[fact]]
id = "SF-FLN-001"
repo = "frankensim"
kind = "line-count"
path = "crates/sample"
scope = "src"
read = { value = "1000", date = "2026-11-21", rev = "483d09c682f2" }
tolerance = "0.10"
cited_by = ["INT-FLN-01"]
sheet = "foundation"
label = "FACT"
consequence = "Explicit 10% tolerance on growing tactic crate."
"#,
    );

    let rep1 = probe_all_with_options(
        &reg_default,
        &receipt_for("frankensim", "FD-FSIM", &r1.dir, &p1),
        &ProbeOptions::default(),
    )
    .expect("probe 1040");
    assert_eq!(rep1.facts[0].observed, "1040");
    assert_eq!(rep1.facts[0].status, FactStatus::Unchanged);

    let rep2_def = probe_all_with_options(
        &reg_default,
        &receipt_for("frankensim", "FD-FSIM", &r2.dir, &p2),
        &ProbeOptions::default(),
    )
    .expect("probe 1060 default");
    assert_eq!(rep2_def.facts[0].observed, "1060");
    assert_eq!(rep2_def.facts[0].status, FactStatus::Changed);

    let rep2_ten = probe_all_with_options(
        &reg_ten,
        &receipt_for("frankensim", "FD-FSIM", &r2.dir, &p2),
        &ProbeOptions::default(),
    )
    .expect("probe 1060 tol 10%");
    assert_eq!(rep2_ten.facts[0].observed, "1060");
    assert_eq!(rep2_ten.facts[0].status, FactStatus::Unchanged);

    let rep3_ten = probe_all_with_options(
        &reg_ten,
        &receipt_for("frankensim", "FD-FSIM", &r3.dir, &p3),
        &ProbeOptions::default(),
    )
    .expect("probe 1110 tol 10%");
    assert_eq!(rep3_ten.facts[0].observed, "1110");
    assert_eq!(rep3_ten.facts[0].status, FactStatus::Changed);
}

#[test]
fn symbol_moved_is_reported_with_new_path() {
    let repo = MiniGitRepo::init("symbol-moved");
    repo.write("src/a.rs", "pub struct ContactWitness;\n");
    let _rev_old = repo.commit("defined in a.rs");
    // Move symbol from src/a.rs into src/b.rs in next commit.
    repo.write("src/a.rs", "// moved elsewhere\n");
    repo.write("src/b.rs", "pub struct ContactWitness;\n");
    let rev_new = repo.commit("moved to b.rs");

    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-030"
repo = "frankensim"
kind = "symbol-exists"
path = "src/a.rs"
pattern = "ContactWitness"
read = { value = "defined at src/a.rs", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-04"]
sheet = "foundation"
label = "FACT"
consequence = "Symbol movement must report moved and new path."
"#,
    );
    let receipt = receipt_for("frankensim", "FD-FSIM", &repo.dir, &rev_new);
    let report = probe_all_with_options(&reg, &receipt, &ProbeOptions::default()).expect("probe");
    assert_eq!(report.facts[0].status, FactStatus::Moved);
    assert_eq!(report.facts[0].moved_to.as_deref(), Some("src/b.rs"));
    assert_eq!(report.facts[0].observed, "moved to src/b.rs");
    assert_eq!(report.stale_fact.len(), 1);
    assert_eq!(report.stale_fact[0].gate, "INT-FSIM-04");
}

#[test]
fn text_absent_fact_fails_when_text_appears() {
    let repo = MiniGitRepo::init("text-absent");
    repo.write("crates/fs-uq/src/lib.rs", "pub fn mlmc() {}\n");
    let rev_clean = repo.commit("no subset simulation");

    repo.write("crates/fs-uq/src/subset_sim.rs", "pub fn subset_sim() {}\n");
    let rev_added = repo.commit("add subset_sim.rs");

    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-031"
repo = "frankensim"
kind = "text-absent"
path = "crates/fs-uq"
pattern = "subset_sim"
read = { value = "not found at this commit", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-01"]
sheet = "foundation"
label = "FACT"
consequence = "No splitting or subset-simulation code exists in FrankenSim."
"#,
    );

    let rep_clean = probe_all_with_options(
        &reg,
        &receipt_for("frankensim", "FD-FSIM", &repo.dir, &rev_clean),
        &ProbeOptions::default(),
    )
    .expect("probe clean");
    assert_eq!(rep_clean.facts[0].status, FactStatus::Unchanged);
    assert_eq!(rep_clean.facts[0].observed, "not found at this commit");

    let rep_added = probe_all_with_options(
        &reg,
        &receipt_for("frankensim", "FD-FSIM", &repo.dir, &rev_added),
        &ProbeOptions::default(),
    )
    .expect("probe added");
    assert_eq!(rep_added.facts[0].status, FactStatus::Changed);
    assert!(
        rep_added.facts[0].observed.contains("subset_sim.rs"),
        "expected subset_sim.rs in observed: {}",
        rep_added.facts[0].observed
    );

    // Once reviewed, the fact is re-recorded as found; it reads unchanged while the text stays
    // where it was, and changes again when the text leaves.
    let reviewed = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-031"
repo = "frankensim"
kind = "text-absent"
path = "crates/fs-uq"
pattern = "subset_sim"
read = { value = "found: crates/fs-uq/src/subset_sim.rs", date = "2026-12-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-01"]
sheet = "foundation"
label = "FACT"
consequence = "Subset simulation exists in FrankenSim."
"#,
    );
    let read = |rev: &str| {
        let report = probe_all_with_options(
            &reviewed,
            &receipt_for("frankensim", "FD-FSIM", &repo.dir, rev),
            &ProbeOptions::default(),
        )
        .expect("probe reviewed");
        report.facts[0].status
    };
    assert_eq!(read(&rev_added), FactStatus::Unchanged);
    assert_eq!(read(&rev_clean), FactStatus::Changed);
}

#[test]
fn behaviour_fact_links_admission_record() {
    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-040"
repo = "frankensim"
kind = "behaviour"
path = "crates/fs-mbd/src/planar_drive.rs"
read = { value = "defect-present", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-05"]
admission = "INT-FSIM-05"
sheet = "foundation"
label = "FACT-to-recheck"
consequence = "Planar drive near-straight bug is checked by INT-FSIM-05."
"#,
    );
    // Empty receipt proves behaviour rows NEVER open or touch any sibling repo.
    let empty_receipt = ProbeReceipt::from_pins(vec![]);

    let rep_not_run =
        probe_all_with_options(&reg, &empty_receipt, &ProbeOptions::default()).expect("not-run");
    assert_eq!(rep_not_run.facts[0].status, FactStatus::BehaviourNotRun);
    assert_eq!(rep_not_run.facts[0].observed, "not-run");
    assert_eq!(rep_not_run.facts[0].read_source, None);

    let mut present_opts = ProbeOptions::default();
    present_opts
        .admissions
        .insert("INT-FSIM-05".into(), AdmissionLinkStatus::DefectPresent);
    let rep_present =
        probe_all_with_options(&reg, &empty_receipt, &present_opts).expect("defect-present");
    assert_eq!(
        rep_present.facts[0].status,
        FactStatus::BehaviourDefectPresent
    );
    assert_eq!(rep_present.facts[0].observed, "defect-present");

    let mut fixed_opts = ProbeOptions::default();
    fixed_opts
        .admissions
        .insert("INT-FSIM-05".into(), AdmissionLinkStatus::DefectFixed);
    let rep_fixed =
        probe_all_with_options(&reg, &empty_receipt, &fixed_opts).expect("defect-fixed");
    assert_eq!(rep_fixed.facts[0].status, FactStatus::BehaviourDefectFixed);
    assert_eq!(rep_fixed.facts[0].observed, "defect-fixed");
}

#[test]
fn every_fact_has_consequence() {
    for sheet in ["suite", "foundation", "toolchain"] {
        let bad = format!(
            r#"schema = "frob.sibling-facts/1"

[[fact]]
id = "SF-FSIM-099"
repo = "frankensim"
kind = "file-exists"
path = "Cargo.toml"
read = {{ value = "exists", date = "2026-11-21", rev = "483d09c682f2" }}
cited_by = ["INT-FSIM-01"]
sheet = "{sheet}"
label = "FACT"
consequence = "   "
"#
        );
        let err = FactRegistry::parse_str(&bad).expect_err("empty consequence must fail load");
        assert!(
            matches!(err, LoadError::Validation(ref m) if m.contains("consequence")),
            "expected consequence error for sheet `{sheet}`, got: {err}"
        );
    }

    let live = FactRegistry::load_file(&live_registry_path()).expect("live registry loads");
    assert!(live.facts.iter().all(|f| !f.consequence.trim().is_empty()));
}

#[test]
fn off_pin_checkout_is_read_at_the_pin_not_refused() {
    let repo = MiniGitRepo::init("off-pin");
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 21;\n",
    );
    let pin = repo.commit("pinned 21");

    // Advance HEAD to a newer commit with 42.
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 42;\n",
    );
    let head = repo.commit("moved ahead to 42");
    assert_ne!(pin, head);

    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-007"
repo = "frankensim"
kind = "constant"
path = "crates/fs-contact/src/sustained/solve.rs"
pattern = "pub const MAX_CONTACTS: usize = (\\d+)"
read = { value = "21", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-04"]
sheet = "suite"
label = "FACT"
consequence = "Off-pin checkout is read at pin via git show, never refused."
"#,
    );
    let report = probe_all_with_options(
        &reg,
        &receipt_for("frankensim", "FD-FSIM", &repo.dir, &pin),
        &ProbeOptions::default(),
    )
    .expect("off-pin checkout must not be refused");
    assert_eq!(report.facts[0].observed, "21");
    assert_eq!(report.facts[0].status, FactStatus::Unchanged);
    assert_eq!(report.facts[0].read_source, Some(ReadSource::GitPin));
    assert_eq!(report.repos[0].head, head);
    assert_eq!(report.repos[0].pin, pin);

    // Live-dependency test: perturbing the pin to `head` must observe 42 instead of 21.
    let report_head = probe_all_with_options(
        &reg,
        &receipt_for("frankensim", "FD-FSIM", &repo.dir, &head),
        &ProbeOptions::default(),
    )
    .expect("probe at head pin");
    assert_eq!(report_head.facts[0].observed, "42");
    assert_eq!(report_head.facts[0].status, FactStatus::Changed);
    assert_eq!(report_head.facts[0].read_source, Some(ReadSource::Worktree));
}

#[test]
fn unknown_pin_commit_refused() {
    let repo = MiniGitRepo::init("unknown-pin");
    repo.write("README.md", "ok\n");
    let _rev = repo.commit("initial");

    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-026"
repo = "frankensim"
kind = "file-exists"
path = "README.md"
read = { value = "exists", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-01"]
sheet = "suite"
label = "FACT"
consequence = "Unknown pin commit must be refused."
"#,
    );
    let err = probe_all_with_options(
        &reg,
        &receipt_for(
            "frankensim",
            "FD-FSIM",
            &repo.dir,
            "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
        ),
        &ProbeOptions::default(),
    )
    .expect_err("unknown pin must fail");
    assert!(
        matches!(err, ProbeError::Git(GitReadError::UnknownPin { .. })),
        "expected UnknownPin error, got: {err:?}"
    );
}

#[test]
fn disposition_required_at_pin_move() {
    let repo = MiniGitRepo::init("pin-move-disp");
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 21;\n",
    );
    let rev1 = repo.commit("pin 1: 21");
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 64;\n",
    );
    let rev2 = repo.commit("pin 2: 64");

    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-007"
repo = "frankensim"
kind = "constant"
path = "crates/fs-contact/src/sustained/solve.rs"
pattern = "pub const MAX_CONTACTS: usize = (\\d+)"
read = { value = "21", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-04", "INT-FSIM-07"]
posture = "capacity is a field of RefereeContact"
sheet = "suite"
label = "FACT"
consequence = "MAX_CONTACTS rising affects N33a-14 and BET-34."
"#,
    );
    let before = probe_all_with_options(
        &reg,
        &receipt_for("frankensim", "FD-FSIM", &repo.dir, &rev1),
        &ProbeOptions::default(),
    )
    .expect("before");
    let after = probe_all_with_options(
        &reg,
        &receipt_for("frankensim", "FD-FSIM", &repo.dir, &rev2),
        &ProbeOptions::default(),
    )
    .expect("after");

    // Without disposition: pin move is NOT complete.
    let incomplete = audit_pin_move(&before, &after, &[]);
    assert!(!incomplete.complete);
    assert_eq!(incomplete.missing_dispositions, vec!["SF-FSIM-007"]);
    assert_eq!(
        incomplete.changes[0].affected_beads,
        vec!["BET-34", "N33a-14"]
    );

    // Empty reference disposition is rejected as incomplete.
    let empty_ref = audit_pin_move(
        &before,
        &after,
        &[PinMoveDisposition {
            fact_id: "SF-FSIM-007".into(),
            kind: DispositionKind::DesignUpdated,
            reference: "   ".into(),
        }],
    );
    assert!(!empty_ref.complete);

    // Recorded disposition completes the pin move.
    let complete = audit_pin_move(
        &before,
        &after,
        &[PinMoveDisposition {
            fact_id: "SF-FSIM-007".into(),
            kind: DispositionKind::DesignUpdated,
            reference: "ADR-FSIM-CAP-64".into(),
        }],
    );
    assert!(complete.complete);
    assert!(complete.missing_dispositions.is_empty());
}

#[test]
fn stale_marking() {
    let repo = MiniGitRepo::init("stale-marking");
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 24;\n",
    );
    repo.write(
        "crates/fs-ports/src/component.rs",
        "pub const COMPONENT_CONTRACT_VERSION: u16 = 0;\n",
    );
    let pin = repo.commit("24 changed, 0 unchanged");

    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-002"
repo = "frankensim"
kind = "constant"
path = "crates/fs-ports/src/component.rs"
pattern = "pub const COMPONENT_CONTRACT_VERSION: u16 = (\\d+)"
read = { value = "0", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-01"]
posture = "PortSystem adapter posture"
sheet = "suite"
label = "FACT"
consequence = "Unchanged fact must not mark INT-FSIM-01 stale."

[[fact]]
id = "SF-FSIM-007"
repo = "frankensim"
kind = "constant"
path = "crates/fs-contact/src/sustained/solve.rs"
pattern = "pub const MAX_CONTACTS: usize = (\\d+)"
read = { value = "21", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-04", "INT-FSIM-07"]
posture = "over-capacity contact sets refuse by name; capacity is a field of RefereeContact"
sheet = "suite"
label = "FACT"
consequence = "Changed capacity marks INT-FSIM-04 and INT-FSIM-07 stale."
"#,
    );
    let report = probe_all_with_options(
        &reg,
        &receipt_for("frankensim", "FD-FSIM", &repo.dir, &pin),
        &ProbeOptions::default(),
    )
    .expect("probe");

    assert_eq!(report.stale_fact.len(), 2);
    assert_eq!(report.stale_fact[0].gate, "INT-FSIM-04");
    assert_eq!(report.stale_fact[0].fact_id, "SF-FSIM-007");
    assert_eq!(report.stale_fact[0].read_value, "21");
    assert_eq!(report.stale_fact[0].observed_value, "24");
    assert_eq!(report.stale_fact[1].gate, "INT-FSIM-07");
    assert_eq!(report.stale_fact[1].fact_id, "SF-FSIM-007");
    assert_eq!(report.stale_fact[1].read_value, "21");
    assert_eq!(report.stale_fact[1].observed_value, "24");

    assert_eq!(report.postures_to_review.len(), 1);
    assert_eq!(report.postures_to_review[0].fact_id, "SF-FSIM-007");
    assert!(
        report.postures_to_review[0]
            .posture
            .contains("RefereeContact")
    );

    // Attachment helper: facts_reread_for_gate returns exact subset for INT-FSIM-04.
    let reread = report.facts_reread_for_gate("INT-FSIM-04");
    assert_eq!(reread.len(), 1);
    assert_eq!(reread[0].fact, "SF-FSIM-007");
    assert_eq!(reread[0].value, "24");
}

#[test]
fn example_report_json() {
    let work = scratch_dir("example-report-json");
    let repo = MiniGitRepo::init("example-cli-repo");
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 24;\n",
    );
    let pin = repo.commit("changed 24");

    let reg_path = work.join("sibling_facts.toml");
    fs::write(
        &reg_path,
        r#"schema = "frob.sibling-facts/1"

[[fact]]
id = "SF-FSIM-007"
repo = "frankensim"
kind = "constant"
path = "crates/fs-contact/src/sustained/solve.rs"
pattern = "pub const MAX_CONTACTS: usize = (\\d+)"
read = { value = "21", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-04", "INT-FSIM-07"]
posture = "capacity posture"
sheet = "suite"
label = "FACT"
consequence = "Suite fact for CLI test."

[[fact]]
id = "SF-FSIM-050"
repo = "frankensim"
kind = "file-exists"
path = "crates/fs-contact/src/sustained/solve.rs"
read = { value = "exists", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-04"]
sheet = "foundation"
label = "FACT"
consequence = "Foundation sheet fact for sheet filter test."
"#,
    )
    .expect("write synthetic registry");

    let lock_path = work.join("franken-stack.lock");
    fs::write(
        &lock_path,
        format!(
            "toolchain = \"nightly-2026-08-31\"\n\n[[foundation]]\nid = \"FD-FSIM\"\nname = \"frankensim\"\npath = \"{}\"\ngit_rev = \"{pin}\"\n",
            repo.dir.display()
        ),
    )
    .expect("write synthetic lock");

    // 1. Full report exits Ok (exit 0) even with a `changed` row, and parses as frob.sibling-facts.report/1.
    let json_out = run_cli([
        "report",
        "--registry",
        reg_path.to_str().unwrap(),
        "--lock",
        lock_path.to_str().unwrap(),
    ])
    .expect("report with changed row must succeed (exit 0)");
    let parsed = json::admit(json_out.as_bytes(), &Limits::default()).expect("parse report JSON");
    let root = parsed.value();
    assert!(root.as_object().is_some(), "report is JSON object");
    assert_eq!(
        root.get("schema").and_then(|v| v.as_str()),
        Some(SIBLING_FACTS_REPORT_SCHEMA)
    );
    let facts = root
        .get("facts")
        .and_then(|v| v.as_array())
        .expect("facts array");
    assert_eq!(facts.len(), 2);

    // 2. --sheet suite returns only suite sheet rows.
    let suite_out = run_cli([
        "report",
        "--sheet",
        "suite",
        "--registry",
        reg_path.to_str().unwrap(),
        "--lock",
        lock_path.to_str().unwrap(),
    ])
    .expect("suite sheet report");
    let suite_parsed =
        json::admit(suite_out.as_bytes(), &Limits::default()).expect("parse suite JSON");
    let suite_facts = suite_parsed
        .value()
        .get("facts")
        .and_then(|v| v.as_array())
        .expect("suite facts array");
    assert_eq!(suite_facts.len(), 1);
    assert_eq!(
        suite_facts[0].get("id").and_then(|v| v.as_str()),
        Some("SF-FSIM-007")
    );

    // 3. Invalid registry (empty consequence) exits non-zero.
    let bad_reg = work.join("bad_registry.toml");
    fs::write(
        &bad_reg,
        r#"schema = "frob.sibling-facts/1"

[[fact]]
id = "SF-FSIM-007"
repo = "frankensim"
kind = "file-exists"
path = "README.md"
read = { value = "exists", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-01"]
sheet = "suite"
label = "FACT"
consequence = ""
"#,
    )
    .expect("write bad registry");
    let err = run_cli([
        "report",
        "--registry",
        bad_reg.to_str().unwrap(),
        "--lock",
        lock_path.to_str().unwrap(),
    ])
    .expect_err("bad registry must fail non-zero");
    assert_ne!(err.0, 0);
}

#[test]
fn check_fails_on_a_fact_that_no_longer_reads_as_recorded_and_names_both_values() {
    let work = scratch_dir("check-cli");
    let repo = MiniGitRepo::init("check-cli-repo");
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 256;\n",
    );
    let pin = repo.commit("capacity 256");
    let lock_path = work.join("franken-stack.lock");
    fs::write(
        &lock_path,
        format!(
            "toolchain = \"nightly-2026-08-31\"\n\n[[foundation]]\nid = \"FD-FSIM\"\nname = \"frankensim\"\npath = \"{}\"\ngit_rev = \"{pin}\"\n",
            repo.dir.display()
        ),
    )
    .expect("write synthetic lock");
    let registry = |value: &str| {
        let path = work.join(format!("sibling_facts_{value}.toml"));
        fs::write(
            &path,
            format!(
                r#"schema = "frob.sibling-facts/1"

[[fact]]
id = "SF-FSIM-007"
repo = "frankensim"
kind = "constant"
path = "crates/fs-contact/src/sustained/solve.rs"
pattern = "pub const MAX_CONTACTS: usize = (\\d+)"
read = {{ value = "{value}", date = "2026-12-21", rev = "{}" }}
cited_by = ["INT-FSIM-04"]
sheet = "suite"
label = "FACT"
consequence = "Check-mode test."
"#,
                &pin[..12]
            ),
        )
        .expect("write registry");
        path
    };
    let run = |mode: &str, reg: &Path| {
        run_cli([
            mode,
            "--registry",
            reg.to_str().unwrap(),
            "--lock",
            lock_path.to_str().unwrap(),
        ])
    };

    let current = registry("256");
    let out = run("check", &current).expect("a fact read as recorded passes check");
    let parsed = json::admit(out.as_bytes(), &Limits::default()).expect("check prints the report");
    assert_eq!(
        parsed.value().get("schema").and_then(|v| v.as_str()),
        Some(SIBLING_FACTS_REPORT_SCHEMA)
    );

    // Negative control: the recorded value set back to 21.
    let stale = registry("21");
    run("report", &stale).expect("report still exits 0 on a changed fact");
    let (code, msg) = run("check", &stale).expect_err("check must fail on a changed fact");
    assert_eq!(code, 1, "{msg}");
    assert!(msg.contains("1 of 1 facts"), "{msg}");
    assert!(
        msg.contains("SF-FSIM-007 changed") && msg.contains("recorded `21`"),
        "{msg}"
    );
    assert!(
        msg.contains("read `256`") && msg.contains(&pin[..12]),
        "{msg}"
    );

    // A fact that cannot be read at the pin fails too: never a pass.
    let unreadable_reg = work.join("sibling_facts_unreadable.toml");
    fs::write(
        &unreadable_reg,
        fs::read_to_string(&current)
            .unwrap()
            .replace("sustained/solve.rs\"", "sustained/gone.rs\""),
    )
    .unwrap();
    let (code, msg) = run("check", &unreadable_reg).expect_err("unreadable fact fails check");
    assert_eq!(code, 1);
    assert!(msg.contains("SF-FSIM-007 unreadable"), "{msg}");

    let (code, _) = run("verify", &current).expect_err("unknown mode is a usage error");
    assert_eq!(code, 3);
}

#[test]
fn registry_ids_append_only() {
    let live = FactRegistry::load_file(&live_registry_path()).expect("live registry loads");
    validate_suite_seeds(&live).expect("live registry preserves all committed suite seed IDs");

    // Appending a higher-numbered row passes verify_append_only.
    let mut appended = live.clone();
    let mut extra = live.facts[0].clone();
    extra.id = "SF-FSIM-099".into();
    extra.sheet = "foundation".into();
    appended.facts.push(extra);
    verify_append_only(&live, &appended).expect("appending higher ID is allowed");

    // Planted renumbering of SF-FSIM-007 -> SF-FSIM-098 fails both checks.
    let mut renumbered = live.clone();
    for row in &mut renumbered.facts {
        if row.id == "SF-FSIM-007" {
            row.id = "SF-FSIM-098".into();
        }
    }
    let errs = verify_append_only(&live, &renumbered).expect_err("renumbering must fail");
    assert!(errs.iter().any(|v| v.id == "SF-FSIM-007"));
    let seed_errs = validate_suite_seeds(&renumbered).expect_err("seed check catches renumber");
    assert!(seed_errs.iter().any(|v| v.id == "SF-FSIM-007"));
}

#[test]
fn live_registry_covers_suite_and_accepts_foundation_sheet() {
    let raw = fs::read_to_string(live_registry_path()).expect("read live sibling_facts.toml");
    let live = FactRegistry::parse_str(&raw).expect("parse live sibling_facts.toml");
    let suite_rows = live.facts_for_sheet(Some("suite"));
    assert_eq!(suite_rows.len(), SUITE_SEED_ROWS.len());
    assert!(live.facts.len() >= SUITE_SEED_ROWS.len());

    // Every sheet = "suite" row is present and SF-FSIM-007 carries N33a-14 + BET-34.
    let cap = live.get("SF-FSIM-007").expect("SF-FSIM-007 present");
    let refs = extract_consequence_refs(&cap.consequence);
    assert!(refs.contains(&"N33a-14".to_owned()));
    assert!(refs.contains(&"BET-34".to_owned()));

    // Appending an additional foundation-sheet row requires zero code changes.
    let with_foundation = format!(
        r#"{raw}
[[fact]]
id = "SF-FT-099"
repo = "frankentorch"
kind = "constant"
path = "crates/ft-kernel-metal/src/compute.rs"
pattern = "MAX_ARGUMENTS: usize = (\\d+)"
read = {{ value = "31", date = "2026-11-21", rev = "d138a752cf7f" }}
cited_by = ["INT-FT-01"]
sheet = "foundation"
label = "FACT"
consequence = "Metal gateway 31-argument cap shapes packed kernel argument design."
"#
    );
    let parsed = FactRegistry::parse_str(&with_foundation).expect("foundation row loads cleanly");
    let foundation_rows = parsed.facts_for_sheet(Some("foundation"));
    assert!(foundation_rows.iter().any(|r| r.id == "SF-FT-099"));
    assert!(foundation_rows.iter().any(|r| r.id == "SF-FT-002"));
    // Shared rows (SF-FSIM-005, SF-FSIM-007, SF-FT-001) also appear on foundation sheet without duplication.
    assert!(foundation_rows.iter().any(|r| r.id == "SF-FSIM-007"));
    assert!(foundation_rows.iter().any(|r| r.id == "SF-FSIM-005"));

    // Negative control: tolerance on a constant row is forbidden.
    let bad_tol = r#"schema = "frob.sibling-facts/1"

[[fact]]
id = "SF-FSIM-007"
repo = "frankensim"
kind = "constant"
path = "crates/fs-contact/src/sustained/solve.rs"
pattern = "pub const MAX_CONTACTS: usize = (\\d+)"
read = { value = "21", date = "2026-11-21", rev = "483d09c682f2" }
tolerance = "0.05"
cited_by = ["INT-FSIM-04"]
sheet = "suite"
label = "FACT"
consequence = "Constants never allow tolerance."
"#;
    assert!(FactRegistry::parse_str(bad_tol).is_err());
}

#[test]
fn probe_leaves_sibling_byte_identical_and_is_d0_deterministic() {
    let repo = MiniGitRepo::init("readonly-d0");
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 21;\n",
    );
    let pin = repo.commit("pinned");
    // Also add an uncommitted modification so git-show path runs.
    repo.write(
        "crates/fs-contact/src/sustained/solve.rs",
        "pub const MAX_CONTACTS: usize = 99;\n",
    );
    let before_bytes = snapshot_tree_bytes(&repo.dir);

    let reg = single_fact_toml(
        r#"
[[fact]]
id = "SF-FSIM-007"
repo = "frankensim"
kind = "constant"
path = "crates/fs-contact/src/sustained/solve.rs"
pattern = "pub const MAX_CONTACTS: usize = (\\d+)"
read = { value = "21", date = "2026-11-21", rev = "483d09c682f2" }
cited_by = ["INT-FSIM-04"]
sheet = "suite"
label = "FACT"
consequence = "Probes must be D0 deterministic and leave siblings byte-identical."
"#,
    );
    let receipt = receipt_for("frankensim", "FD-FSIM", &repo.dir, &pin);
    let r1 = probe_all_with_options(&reg, &receipt, &ProbeOptions::default()).expect("run 1");
    let r2 = probe_all_with_options(&reg, &receipt, &ProbeOptions::default()).expect("run 2");
    let b1 = r1.to_canonical_bytes().expect("canon 1");
    let b2 = r2.to_canonical_bytes().expect("canon 2");
    assert_eq!(b1.as_bytes(), b2.as_bytes(), "report bytes must be D0");

    let after_bytes = snapshot_tree_bytes(&repo.dir);
    assert_eq!(
        before_bytes, after_bytes,
        "probe modified bytes inside sibling repository"
    );
}

#[test]
fn lock_reader_skips_xtask_root_keys_and_refuses_unknown_ones() {
    let dir = scratch_dir("lock-root-keys");
    let lock = dir.join("franken-stack.lock");
    let row = "[[foundation]]\nid = \"FD-FSIM\"\nname = \"frankensim\"\n\
               git_rev = \"0123456789abcdef0123456789abcdef01234567\"\n";

    // The live lock carries `[auditor]` and `[json_library]` beside the foundation rows.
    fs::write(
        &lock,
        format!(
            "toolchain = \"nightly-2026-08-31\"\n\n[auditor]\nstable = \"1.99.0\"\n\n\
             [json_library]\npackage = \"serde_json\"\n\n[freeze]\nreason = \"pin move\"\n\n{row}"
        ),
    )
    .expect("write lock");
    let receipt = ProbeReceipt::from_lock_file(&lock).expect("xtask's root keys load");
    let pin = receipt.pins.get("frankensim").expect("frankensim pin");
    assert_eq!(pin.fd, "FD-FSIM");
    assert_eq!(pin.pin_rev, "0123456789abcdef0123456789abcdef01234567");
    assert_eq!(pin.dir, dir.join("../frankensim"));

    // A root key outside frob.stack-lock/1 is still refused.
    fs::write(
        &lock,
        format!("toolchain = \"nightly-2026-08-31\"\n\n[bogus]\nnote = \"x\"\n\n{row}"),
    )
    .expect("rewrite lock");
    let err = ProbeReceipt::from_lock_file(&lock).expect_err("unknown root key is refused");
    assert!(
        matches!(&err, LoadError::Validation(m) if m.contains("bogus")),
        "unexpected error: {err}"
    );
}

#[test]
fn live_frankensim_probe_when_sibling_present() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root");
    let fsim_git = repo_root.join("../frankensim/.git");
    if !fsim_git.exists() {
        // Remote RCH workers without sibling .git metadata skip the live host check.
        return;
    }
    let lock = ProbeReceipt::from_lock_file(&repo_root.join("franken-stack.lock"))
        .expect("load live franken-stack.lock");
    if let Some(fsim_pin) = lock.pins.get("frankensim") {
        let has_pin = Command::new("git")
            .current_dir(&fsim_pin.dir)
            .args([
                "cat-file",
                "-e",
                &format!("{}^{{commit}}", fsim_pin.pin_rev),
            ])
            .status()
            .is_ok_and(|s| s.success());
        if !has_pin {
            // Remote RCH workers with shallow/synthetic sibling clones lacking the historical
            // lock commit skip the live host check; synthetic git-repo tests above cover all
            // 12 probe kinds and UnknownPin handling deterministically.
            return;
        }
    }
    let live = FactRegistry::load_file(&live_registry_path()).expect("load live sibling_facts");
    let fsim_only = FactRegistry {
        schema: live.schema.clone(),
        facts: live
            .facts
            .into_iter()
            .filter(|f| f.repo == "frankensim")
            .collect(),
    };
    let fsim_suite_count = fsim_only
        .facts
        .iter()
        .filter(|f| f.sheet == "suite")
        .count();
    assert_eq!(fsim_suite_count, 28);
    assert!(fsim_only.facts.len() >= 28);
    let report = probe_all_with_options(&fsim_only, &lock, &ProbeOptions::default())
        .expect("probe live pinned frankensim");
    // Every FrankenSim fact is recorded as it reads at the pin the lock names, so a pin move that
    // leaves the facts behind fails here (RC2-04).
    let failures = check_failures(&report);
    assert!(
        failures.is_empty(),
        "every pinned FrankenSim fact must read at the pin as recorded; re-read them:\n{}",
        failures.join("\n")
    );
}

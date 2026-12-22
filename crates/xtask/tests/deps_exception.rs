//! Named exceptions to rule L-5 (`N37-31`): `cap-std` in `frob-verbs`, and nothing else.
//!
//! Every fixture is a real git repository beside a real sibling checkout, resolved by
//! `cargo metadata --locked --offline` against a local registry directory. The admission record is
//! judged by the validator that judges the real one.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use xtask::check_deps::{
    NAMED_EXCEPTIONS, RULE_L5_EXCEPTION_DRIFT, RULE_L5_EXCEPTION_UNADMITTED, RULE_L5_EXCEPTION_USE,
    RULE_L5_THIRD_PARTY, check_deps,
};
use xtask::check_deps_exception::FOLLOWED_REQUIREMENT_FACT;
use xtask::metadata::{WorkspaceRoot, normalize_rel_path};
use xtask::report::FactValue;
use xtask::stack::admission::{
    ADMISSION_SCHEMA, AdmissionCovers, AdmissionRecord, AdmissionStatus, ControlResult, FactReread,
    HostInfo, RecordedBy,
};
use xtask::stack::lock;
use xtask::stack::verify::{VerifyOptions, run_write_receipt};

const ADR: &str = "docs/adr/ADR-DEC-N37-31-cap-std-path-jail.md";
const DEPENDENCY: &str = "[dependencies]\ncap-std = \"=4.0.3\"\n";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/xtask sits two levels below the root")
        .to_path_buf()
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("create parent directories");
    fs::write(path, text).expect("write a fixture file");
}

fn run(dir: &Path, mut command: Command, args: &[&str]) -> String {
    let out = command
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "synthetic")
        .env("GIT_AUTHOR_EMAIL", "synthetic@example.invalid")
        .env("GIT_COMMITTER_NAME", "synthetic")
        .env("GIT_COMMITTER_EMAIL", "synthetic@example.invalid")
        .output()
        .expect("spawn a fixture command");
    assert!(
        out.status.success(),
        "{command:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn commit(dir: &Path) -> String {
    if !dir.join(".git").exists() {
        run(dir, Command::new("git"), &["init", "-q", "-b", "main"]);
    }
    run(dir, Command::new("git"), &["add", "."]);
    run(
        dir,
        Command::new("git"),
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "fixture",
        ],
    );
    run(dir, Command::new("git"), &["rev-parse", "HEAD"])
}

/// A core workspace of `frob-verbs` and `frob-io` beside a `fastmcp_rust` checkout.
struct Fixture {
    base: PathBuf,
    repo: PathBuf,
    /// The commit before the dependency line, whose lockfile has no `cap-std`.
    rev_without: String,
    rev: String,
    sibling_rev: String,
    receipt: String,
}

impl Fixture {
    /// The dependency line and its row are in place; the row names no record yet.
    fn new(label: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let base = std::env::temp_dir().join(format!(
            "frob_xtask_exception_{label}_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = base.join("repo");
        let sibling = base.join("fastmcp_rust");
        write(&sibling.join("Cargo.toml"), "[workspace]\nmembers = []\n");
        let sibling_rev = commit(&sibling);

        for version in ["4.0.2", "4.0.3"] {
            let dir = base.join(format!("registry/cap-std-{version}"));
            write(
                &dir.join("Cargo.toml"),
                &format!(
                    "[package]\nname = \"cap-std\"\nversion = \"{version}\"\nedition = \"2021\"\n"
                ),
            );
            write(&dir.join("src/lib.rs"), "");
            write(&dir.join(".cargo-checksum.json"), "{\"files\":{}}\n");
        }
        write(
            &base.join(".cargo/config.toml"),
            &format!(
                "[source.crates-io]\nreplace-with = \"local\"\n\n[source.local]\ndirectory = \"{}\"\n",
                normalize_rel_path(&base.join("registry"))
            ),
        );

        write(
            &repo.join("Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/frob-io\", \"crates/frob-verbs\"]\n",
        );
        write(
            &repo.join("rust-toolchain.toml"),
            "[toolchain]\nchannel = \"nightly-2026-08-31\"\n",
        );
        write(
            &repo.join("registries/lifts.toml"),
            "schema = \"frob.lifts/1\"\n",
        );
        write(&repo.join(ADR), "# The decision\n");
        let mut fixture = Self {
            base,
            repo,
            rev_without: String::new(),
            rev: String::new(),
            sibling_rev,
            receipt: String::new(),
        };
        fixture.write_stack_lock("=4.0.3", None);
        fixture.write_crate("frob-io", "");
        fixture.write_crate("frob-verbs", "");
        fixture.resolve();
        fixture.rev_without = commit(&fixture.repo);
        fixture.write_crate("frob-verbs", DEPENDENCY);
        fixture.resolve();
        fixture.rev = commit(&fixture.repo);
        fixture.receipt = fixture.write_receipt();
        fixture
    }

    /// The same, with a valid record that the row names.
    fn admitted(label: &str) -> Self {
        let fixture = Self::new(label);
        fixture.admit(|_| ());
        fixture
    }

    fn write_crate(&self, name: &str, tail: &str) {
        let dir = self.repo.join("crates").join(name);
        write(
            &dir.join("Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n{tail}"
            ),
        );
        if !dir.join("src/lib.rs").exists() {
            write(&dir.join("src/lib.rs"), "");
        }
    }

    fn resolve(&self) {
        run(
            &self.repo,
            Command::new("cargo"),
            &["generate-lockfile", "--offline"],
        );
    }

    fn write_stack_lock(&self, version: &str, record: Option<&str>) {
        let record = record.map_or_else(String::new, |r| format!("record = \"{r}\"\n"));
        write(
            &self.repo.join("franken-stack.lock"),
            &format!(
                "toolchain = \"nightly-2026-08-31\"\n\n\
[[foundation]]\nid = \"FD-FMCP\"\nname = \"fastmcp_rust\"\nposture = \"consume\"\n\
path = \"../fastmcp_rust\"\ngit_rev = \"{}\"\nversion = \"=0.14.0\"\n\
confined_to = [\"surface/frob-mcp\"]\nadmission_gate = \"INT-FMCP-01\"\nfallback = \"KILL-MCP.\"\n\n\
[[exception]]\npackage = \"cap-std\"\nversion = \"{version}\"\npurpose = \"paths\"\n\
confined_to = \"frob-verbs\"\nmodule = \"jail\"\nfollows = \"FD-FMCP\"\n\
admission_gate = \"ADMIT-CAP-STD\"\n{record}fallback = \"interim posture\"\nadr = \"{ADR}\"\n",
                self.sibling_rev
            ),
        );
    }

    fn write_receipt(&self) -> String {
        let out =
            run_write_receipt(&self.repo, &VerifyOptions::default()).expect("write a receipt");
        match out.facts.get("wrote_receipt") {
            Some(FactValue::Str(hash)) => hash.clone(),
            other => panic!(
                "expected wrote_receipt, got {other:?} and {:?}",
                out.findings
            ),
        }
    }

    /// Store a record after `edit` and name it in the row.
    fn admit(&self, edit: impl FnOnce(&mut AdmissionRecord)) {
        let output = b"nine probes hold\n";
        let output_hash = fs_blake3::hash_bytes(output).to_hex();
        write(
            &self
                .repo
                .join(format!("receipts/outputs/{output_hash}.txt")),
            "nine probes hold\n",
        );
        let mut record = AdmissionRecord {
            schema: ADMISSION_SCHEMA.to_owned(),
            gate: "ADMIT-CAP-STD".to_owned(),
            foundation: "FD-FMCP".to_owned(),
            covers: AdmissionCovers {
                crates: vec!["cap-std".to_owned()],
                groups: Vec::new(),
                tool: None,
            },
            repo_rev: self.rev.clone(),
            workspace: "core".to_owned(),
            stack_receipt: format!("sr:{}", self.receipt),
            sibling_rev: Some(self.sibling_rev.clone()),
            toolchain: "nightly-2026-08-31".to_owned(),
            harness_receipt: None,
            command: vec!["cargo".to_owned(), "test".to_owned()],
            exit: 0,
            output_hash,
            output_excerpt: "nine probes hold\n".to_owned(),
            measured: Vec::new(),
            controls: vec![ControlResult {
                id: "NC-ADMIT-CAP-STD-check-then-open".to_owned(),
                caught: true,
            }],
            facts_reread: vec![FactReread {
                fact: FOLLOWED_REQUIREMENT_FACT.to_owned(),
                path: "../fastmcp_rust/Cargo.toml".to_owned(),
                value: "=4.0.3".to_owned(),
            }],
            status: AdmissionStatus::Pass,
            host: HostInfo {
                class: "trj".to_owned(),
                fingerprint: None,
            },
            recorded: RecordedBy {
                date: "2026-12-21T00:00:00Z".to_owned(),
                session: "recorder".to_owned(),
                implemented_by: "implementer".to_owned(),
            },
        };
        edit(&mut record);
        let bytes = record.to_canonical_bytes().expect("a canonical record");
        let hash = fs_blake3::hash_bytes(bytes.as_bytes()).to_hex();
        write(
            &self
                .repo
                .join(format!("receipts/admissions/{}/{hash}.json", record.gate)),
            bytes.as_str(),
        );
        self.write_stack_lock("=4.0.3", Some(&hash));
    }

    /// `(rule, subject, message)` of every L-5 finding.
    fn findings(&self) -> Vec<(&'static str, String, String)> {
        check_deps(&self.repo, &[WorkspaceRoot::core(&self.repo)])
            .expect("check-deps runs")
            .findings
            .into_iter()
            .filter(|f| f.rule.starts_with("L-5"))
            .map(|f| {
                (
                    f.rule,
                    f.subject,
                    format!("{}:{:?} {}", f.path, f.line, f.message),
                )
            })
            .collect()
    }

    /// Exactly one L-5 finding, by rule and subject, whose message holds `needle`.
    fn assert_only(&self, rule: &str, subject: &str, needle: &str) {
        let findings = self.findings();
        assert_eq!(findings.len(), 1, "{needle}: {findings:?}");
        let (got_rule, got_subject, message) = &findings[0];
        assert_eq!(
            (*got_rule, got_subject.as_str()),
            (rule, subject),
            "{message}"
        );
        assert!(message.contains(needle), "`{needle}` not in `{message}`");
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // The directory is this fixture's own.
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn exception_row_suppresses_only_its_triple() {
    let fx = Fixture::admitted("triple");
    assert_eq!(fx.findings(), [], "the admitted triple must pass");

    // The same package in another crate, for tests only, or under another name is not excepted.
    fx.write_crate("frob-io", DEPENDENCY);
    fx.resolve();
    fx.assert_only(RULE_L5_THIRD_PARTY, "frob-io -> cap-std", "third-party");
    fx.write_crate("frob-io", "");
    for (tail, kind) in [
        ("[dev-dependencies]\ncap-std = \"=4.0.3\"\n", "dev"),
        (
            "[dependencies]\npaths = { package = \"cap-std\", version = \"=4.0.3\" }\n",
            "normal",
        ),
    ] {
        fx.write_crate("frob-verbs", tail);
        fx.resolve();
        fx.assert_only(RULE_L5_THIRD_PARTY, "frob-verbs -> cap-std", kind);
    }
}

#[test]
fn missing_row_is_unadmitted() {
    let fx = Fixture::new("missing");
    let edge = "frob-verbs -> cap-std";
    fx.assert_only(
        RULE_L5_EXCEPTION_UNADMITTED,
        edge,
        "its row names no record",
    );
    fx.write_stack_lock("=4.0.3", Some(&"a".repeat(64)));
    fx.assert_only(
        RULE_L5_EXCEPTION_UNADMITTED,
        edge,
        "failed to read admission record",
    );

    fx.admit(|_| ());
    assert_eq!(fx.findings(), []);
    fs::rename(fx.repo.join(ADR), fx.repo.join("elsewhere.md")).expect("move the ADR away");
    fx.assert_only(RULE_L5_EXCEPTION_UNADMITTED, edge, "its decision is");
    let lock_path = fx.repo.join("franken-stack.lock");
    let text = fs::read_to_string(&lock_path).expect("read the lock");
    let (kept, _) = text
        .split_once("[[exception]]")
        .expect("the lock has the row");
    write(&lock_path, kept);
    fx.assert_only(
        RULE_L5_EXCEPTION_UNADMITTED,
        edge,
        "has no [[exception]] row",
    );
}

#[test]
fn stale_record_is_unadmitted() {
    let mut fx = Fixture::new("stale");
    let edge = "frob-verbs -> cap-std";
    let without = fx.rev_without.clone();
    type Edit = Box<dyn FnOnce(&mut AdmissionRecord)>;
    let cases: [(Edit, &str); 6] = [
        // The cited commit's lockfile lacks the package.
        (
            Box::new(move |r| r.repo_rev = without),
            "lockfile-lacks-foundation",
        ),
        (
            Box::new(|r| r.recorded.session = "implementer".to_owned()),
            "self-certified",
        ),
        (
            Box::new(|r| r.controls[0].caught = false),
            "pass-without-control",
        ),
        (
            Box::new(|r| r.status = AdmissionStatus::Fail),
            "has status `fail`",
        ),
        (Box::new(|r| r.covers.crates.clear()), "crates []"),
        (
            Box::new(|r| r.facts_reread.clear()),
            "has no `followed_requirement` fact",
        ),
    ];
    for (edit, needle) in cases {
        fx.admit(edit);
        fx.assert_only(RULE_L5_EXCEPTION_UNADMITTED, edge, needle);
    }

    // The MCP library's pin moves; the record was taken at the old one.
    let mut hash = String::new();
    fx.admit(|r| {
        let bytes = r.to_canonical_bytes().expect("a canonical record");
        hash = fs_blake3::hash_bytes(bytes.as_bytes()).to_hex();
    });
    assert_eq!(fx.findings(), []);
    write(&fx.base.join("fastmcp_rust/moved"), "");
    fx.sibling_rev = commit(&fx.base.join("fastmcp_rust"));
    fx.write_stack_lock("=4.0.3", Some(&hash));
    fx.assert_only(RULE_L5_EXCEPTION_UNADMITTED, edge, "is stale");
}

#[test]
fn version_drift_detected() {
    let fx = Fixture::new("drift");
    let edge = "frob-verbs -> cap-std";
    // The MCP library moved to another version, as its manifest was re-read at the pin.
    fx.admit(|r| r.facts_reread[0].value = "=4.1.0".to_owned());
    fx.assert_only(
        RULE_L5_EXCEPTION_DRIFT,
        edge,
        "requires `=4.1.0` at its pin",
    );
    // The dependency line moved.
    fx.admit(|_| ());
    fx.write_crate("frob-verbs", &DEPENDENCY.replace("4.0.3", "4.0.2"));
    fx.resolve();
    fx.assert_only(RULE_L5_EXCEPTION_DRIFT, edge, "requires `cap-std` `=4.0.2`");
}

#[test]
fn use_outside_jail_fails_scan() {
    let fx = Fixture::admitted("scan");
    let crates = fx.repo.join("crates");
    write(
        &crates.join("frob-verbs/src/jail/mod.rs"),
        "use cap_std::fs::Dir;\n",
    );
    write(
        &crates.join("frob-verbs/tests/admit_cap_std.rs"),
        "use cap_std::fs::Dir;\n",
    );
    write(
        &crates.join("frob-verbs/src/lib.rs"),
        "// cap_std stays in the jail.\nconst NAME: &str = \"cap_std\";\nfn uncap_std() {}\n",
    );
    assert_eq!(
        fx.findings(),
        [],
        "the jail, the admission test, comments and strings may name it"
    );

    for (file, subject) in [
        ("frob-verbs/src/jailer.rs", "frob-verbs::cap_std"),
        ("frob-verbs/tests/other.rs", "frob-verbs::cap_std"),
        ("frob-io/src/jail/mod.rs", "frob-io::cap_std"),
    ] {
        let path = crates.join(file);
        write(&path, "\nuse cap_std::fs::Dir;\n");
        fx.assert_only(
            RULE_L5_EXCEPTION_USE,
            subject,
            &format!("crates/{file}:Some(2)"),
        );
        fs::remove_file(&path).expect("remove the plant");
    }
}

#[test]
fn lockfile_single_version() {
    let text = fs::read_to_string(repo_root().join("Cargo.lock")).expect("read Cargo.lock");
    for package in ["cap-std", "cap-primitives", "rustix"] {
        let line = format!("name = \"{package}\"");
        assert_eq!(
            text.lines().filter(|l| *l == line).count(),
            1,
            "versions of {package}"
        );
    }
}

#[test]
fn named_exceptions_and_lock_rows_agree() {
    let root = repo_root();
    let stack = lock::load(&root.join("franken-stack.lock")).expect("the real lock loads");
    let rows: Vec<_> = stack
        .exceptions
        .iter()
        .map(|x| {
            let pair = (x.confined_to.as_str(), x.package.as_str());
            (
                pair,
                x.adr.as_str(),
                x.follows.as_str(),
                x.admission_gate.as_str(),
            )
        })
        .collect();
    let named: Vec<_> = NAMED_EXCEPTIONS
        .iter()
        .map(|x| {
            (
                (x.crate_name, x.package),
                x.adr,
                x.follows,
                x.admission_gate,
            )
        })
        .collect();
    assert_eq!(rows, named);
    for ((_, package), adr, _, _) in named {
        let text = fs::read_to_string(root.join(adr)).expect("read the decision");
        assert!(
            text.contains("**Status:** `accepted"),
            "{package}: {adr} is not accepted"
        );
    }
}

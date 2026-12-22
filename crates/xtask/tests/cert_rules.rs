//! Integration and unit tests for `N34-25`: independent-auditor rules in `xtask check-deps`
//! (L-9, ADR-WS-02, INV-WS-02, RISK-36, GATE-WS-03 clause (a), CX-362 plants 1 & 2).
//!
//! Invoked via `cargo test -p xtask --test cert_rules`. Never deletes files or directories
//! (Rule 6); stages isolated synthetic scratch workspaces under
//! `${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-cert-rules-tests/`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use frob_core::json::{Json, Limits, admit};
use xtask::check_deps::{
    self, CERT_LINE_CAP, RULE_CERT_AMBIENT_ACCESS, RULE_CERT_INHERITS_WORKSPACE,
    RULE_CERT_NO_TOOLCHAIN_FILE, RULE_CERT_SHARED_SOURCE, RULE_CERT_SOURCE_ESCAPE,
    RULE_CERT_TOOLCHAIN_MOVED, RULE_CERT_WRITER_LINKS_READER, RULE_L9_CERT_DEPENDENT,
    RULE_L9_CERT_HAS_DEPS, check_deps,
};
use xtask::cli::{self, CheckFn, EXIT_FINDINGS, EXIT_OK};
use xtask::crate_map::Finding;
use xtask::metadata::WorkspaceRoot;
use xtask::report::{REPORT_SCHEMA, validate_report_json};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

const TEST_COMMANDS: &[(&str, CheckFn)] = &[("check-deps", check_deps::run_command)];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/xtask has repo root grandparent")
        .to_path_buf()
}

fn fixture_dir(plant: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/cert-plants")
        .join(plant)
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write file");
}

struct CertEnv {
    repo: PathBuf,
}

impl CertEnv {
    fn new(tag: &str) -> Self {
        let base = std::env::var_os("RCH_TARGET_BASE")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("frob-cert-rules-tests");
        let n = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let repo = base.join(format!("{tag}-{}-{n}", std::process::id()));
        fs::create_dir_all(&repo).expect("create scratch repo");
        Self { repo }
    }

    fn write_workspace(&self, members: &[&str], extra_root: &str) {
        let joined = members
            .iter()
            .map(|m| format!("\"{m}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let body = format!("[workspace]\nresolver = \"3\"\nmembers = [{joined}]\n{extra_root}\n");
        write_file(&self.repo.join("Cargo.toml"), &body);
    }

    fn write_stack_lock(&self, extra: &str) {
        let body = format!("toolchain = \"nightly-2026-08-31\"\n{extra}\n");
        write_file(&self.repo.join("franken-stack.lock"), &body);
    }

    fn write_crate(
        &self,
        rel_dir: &str,
        name: &str,
        layer: &str,
        rank: u32,
        extra_manifest: &str,
        lib_rs: &str,
    ) {
        let manifest = format!(
            "[package]\nname = \"{name}\"\nversion = \"0.0.1\"\nedition = \"2024\"\npublish = false\n\n\
             [package.metadata.frob]\nlayer = {layer}\nrank = {rank}\n\n{extra_manifest}\n"
        );
        write_file(&self.repo.join(rel_dir).join("Cargo.toml"), &manifest);
        let src = if lib_rs.is_empty() {
            format!(
                "//! synthetic {name}\npub fn marker_{}() -> u32 {{ 1 }}\n",
                name.replace('-', "_")
            )
        } else {
            lib_rs.to_owned()
        };
        write_file(&self.repo.join(rel_dir).join("src/lib.rs"), &src);
    }

    fn write_clean_cert(&self, channel: &str, extra_manifest: &str, lib_rs: &str) {
        let src = if lib_rs.is_empty() {
            "#![forbid(unsafe_code)]\npub fn cert_ok() -> bool { true }\n"
        } else {
            lib_rs
        };
        self.write_crate("crates/frob-cert", "frob-cert", "6", 1, extra_manifest, src);
        write_file(
            &self.repo.join("crates/frob-cert/rust-toolchain.toml"),
            &format!("[toolchain]\nchannel = \"{channel}\"\n"),
        );
    }

    fn generate_lockfile(&self) {
        let out = Command::new("cargo")
            .arg("generate-lockfile")
            .arg("--offline")
            .arg("--manifest-path")
            .arg(self.repo.join("Cargo.toml"))
            .current_dir(&self.repo)
            .output()
            .expect("invoke cargo generate-lockfile");
        assert!(
            out.status.success(),
            "cargo generate-lockfile failed in {}:\nstdout={}\nstderr={}",
            self.repo.display(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn run_cli_json(&self) -> (ExitCode, Vec<u8>) {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let args = vec![
            "check-deps".to_owned(),
            "--root".to_owned(),
            self.repo.to_string_lossy().into_owned(),
            "--json".to_owned(),
        ];
        let code = cli::run(TEST_COMMANDS, &args, &mut out, &mut err);
        assert!(
            err.is_empty(),
            "unexpected stderr from check-deps: {}",
            String::from_utf8_lossy(&err)
        );
        validate_report_json(&out).expect("report JSON must match frob.xtask.report/1");
        (code, out)
    }
}

fn rules_of(findings: &[Finding]) -> Vec<&'static str> {
    let mut r: Vec<&'static str> = findings.iter().map(|f| f.rule).collect();
    r.sort_unstable();
    r
}

fn generate_unique_code_block(prefix: &str, count: usize) -> String {
    let mut out = String::new();
    for i in 0..count {
        out.push_str(&format!(
            "pub const {prefix}_LINE_{i:03}: u64 = {};\n",
            0x1000_0000_u64 + (i as u64) * 7919
        ));
    }
    out
}

fn json_get<'a>(val: &'a Json<'a>, path: &[&str]) -> Option<&'a Json<'a>> {
    let mut cur = val;
    for &key in path {
        cur = &cur.get(key)?.value;
    }
    Some(cur)
}

fn json_i64(val: &Json<'_>) -> Option<i64> {
    val.as_int53().ok()
}

// ============================================================================
// 1. Dependency-count & manifest rules (N34-25 + CX-362 plant 1)
// ============================================================================

#[test]
fn empty_deps_pass() {
    let env = CertEnv::new("empty-deps-pass");
    env.write_workspace(&["crates/*"], "");
    env.write_clean_cert("1.99.0", "[dependencies]\n\n[dev-dependencies]\n", "");
    env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    env.generate_lockfile();

    let (code, raw) = env.run_cli_json();
    assert_eq!(
        code,
        ExitCode::from(EXIT_OK),
        "clean frob-cert must exit 0: {}",
        String::from_utf8_lossy(&raw)
    );
    let admitted = admit(&raw, &Limits::default()).expect("admit report");
    let v = admitted.value();
    assert_eq!(json_get(v, &["ok"]).and_then(Json::as_bool), Some(true));
    assert_eq!(
        json_get(v, &["facts", "frob_cert", "present"]).and_then(Json::as_bool),
        Some(true)
    );
    assert_eq!(
        json_get(v, &["facts", "frob_cert", "dependency_count"]).and_then(json_i64),
        Some(0)
    );
    assert_eq!(
        json_get(v, &["facts", "frob_cert", "cargo_tree_lines"]).and_then(json_i64),
        Some(1)
    );
    assert_eq!(
        json_get(v, &["facts", "frob_cert", "stable_channel"]).and_then(Json::as_str),
        Some("1.99.0")
    );
    assert_eq!(
        json_get(
            v,
            &["facts", "frob_cert", "gate_ws_03_clause_a", "satisfied"]
        )
        .and_then(Json::as_bool),
        Some(true)
    );
}

#[test]
fn any_dependency_fails() {
    // Load CX-362 plant 1 fixture (`N34-25:cert-depends-on-core`).
    let plant = fixture_dir("cert-depends-on-core");
    let plant_manifest = fs::read_to_string(plant.join("Cargo.toml")).expect("plant Cargo.toml");
    let plant_lib = fs::read_to_string(plant.join("src/lib.rs")).expect("plant src/lib.rs");
    let plant_tc = fs::read_to_string(plant.join("rust-toolchain.toml.fixture"))
        .expect("plant rust-toolchain.toml.fixture");
    let plant_meta = fs::read_to_string(plant.join("plant.toml")).expect("plant.toml");
    assert!(plant_meta.contains("N34-25:cert-depends-on-core"));

    let env = CertEnv::new("any-dep-fails-cx362");
    env.write_workspace(&["crates/*"], "");
    env.write_crate("crates/frob-core", "frob-core", "0", 1, "", "");
    write_file(
        &env.repo.join("crates/frob-cert/Cargo.toml"),
        &plant_manifest,
    );
    write_file(&env.repo.join("crates/frob-cert/src/lib.rs"), &plant_lib);
    write_file(
        &env.repo.join("crates/frob-cert/rust-toolchain.toml"),
        &plant_tc,
    );
    env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    env.generate_lockfile();

    let (code, raw) = env.run_cli_json();
    assert_eq!(
        code,
        ExitCode::from(EXIT_FINDINGS),
        "CX-362 plant 1 must exit 2: {}",
        String::from_utf8_lossy(&raw)
    );
    let outcome = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect("check_deps");
    assert_eq!(rules_of(&outcome.findings), vec![RULE_L9_CERT_HAS_DEPS]);

    let admitted = admit(&raw, &Limits::default()).expect("admit report");
    let v = admitted.value();
    assert_eq!(
        json_get(v, &["facts", "frob_cert", "dependency_count"]).and_then(json_i64),
        Some(1)
    );
    assert_eq!(
        json_get(
            v,
            &["facts", "frob_cert", "gate_ws_03_clause_a", "satisfied"]
        )
        .and_then(Json::as_bool),
        Some(false)
    );
}

#[test]
fn dev_dependency_fails() {
    let env = CertEnv::new("dev-dep-fails");
    env.write_workspace(&["crates/*"], "");
    env.write_crate("crates/frob-core", "frob-core", "0", 1, "", "");
    env.write_clean_cert(
        "1.99.0",
        "[dev-dependencies]\nfrob-core = { path = \"../frob-core\" }\n",
        "",
    );
    env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    env.generate_lockfile();

    let (code, raw) = env.run_cli_json();
    assert_eq!(code, ExitCode::from(EXIT_FINDINGS));
    let outcome = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect("check_deps");
    assert_eq!(rules_of(&outcome.findings), vec![RULE_L9_CERT_HAS_DEPS]);
    let admitted = admit(&raw, &Limits::default()).expect("admit");
    assert_eq!(
        json_get(
            admitted.value(),
            &["facts", "frob_cert", "dependency_count"]
        )
        .and_then(json_i64),
        Some(1)
    );
}

#[test]
fn build_script_fails() {
    // Case A: `crates/frob-cert/build.rs` present on disk.
    let env = CertEnv::new("build-script-file");
    env.write_workspace(&["crates/*"], "");
    env.write_clean_cert("1.99.0", "", "");
    write_file(
        &env.repo.join("crates/frob-cert/build.rs"),
        "fn main() {}\n",
    );
    env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    env.generate_lockfile();

    let (code, _) = env.run_cli_json();
    assert_eq!(code, ExitCode::from(EXIT_FINDINGS));
    let outcome = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect("check_deps");
    assert_eq!(rules_of(&outcome.findings), vec![RULE_CERT_SOURCE_ESCAPE]);
    assert_eq!(outcome.findings[0].path, "crates/frob-cert/build.rs");

    // Case B: custom `[package].build = "custom_build.rs"` in manifest.
    let env_custom = CertEnv::new("build-script-custom");
    env_custom.write_workspace(&["crates/*"], "");
    let custom_manifest = "[package]\nname = \"frob-cert\"\nversion = \"0.0.1\"\nedition = \"2024\"\nbuild = \"custom_build.rs\"\n\n[package.metadata.frob]\nlayer = 6\nrank = 1\n";
    write_file(
        &env_custom.repo.join("crates/frob-cert/Cargo.toml"),
        custom_manifest,
    );
    write_file(
        &env_custom.repo.join("crates/frob-cert/src/lib.rs"),
        "#![forbid(unsafe_code)]\npub fn ok() -> bool { true }\n",
    );
    write_file(
        &env_custom.repo.join("crates/frob-cert/custom_build.rs"),
        "fn main() {}\n",
    );
    write_file(
        &env_custom.repo.join("crates/frob-cert/rust-toolchain.toml"),
        "[toolchain]\nchannel = \"1.99.0\"\n",
    );
    env_custom.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    env_custom.generate_lockfile();

    let outcome_b =
        check_deps(&env_custom.repo, &[WorkspaceRoot::core(&env_custom.repo)]).expect("check_deps");
    assert_eq!(rules_of(&outcome_b.findings), vec![RULE_CERT_SOURCE_ESCAPE]);
}

// ============================================================================
// 2. Workspace inheritance (three spellings)
// ============================================================================

#[test]
fn workspace_inheritance_fails() {
    let root_extra = "[workspace.package]\nversion = \"0.0.1\"\nedition = \"2024\"\n\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n";

    // Spelling 1: dotted key (`edition.workspace = true`).
    let s1 = CertEnv::new("ws-inherit-dotted");
    s1.write_workspace(&["crates/*"], root_extra);
    write_file(
        &s1.repo.join("crates/frob-cert/Cargo.toml"),
        "[package]\nname = \"frob-cert\"\nversion = \"0.0.1\"\nedition.workspace = true\n\n[package.metadata.frob]\nlayer = 6\nrank = 1\n",
    );
    write_file(
        &s1.repo.join("crates/frob-cert/src/lib.rs"),
        "#![forbid(unsafe_code)]\npub fn s1() -> bool { true }\n",
    );
    write_file(
        &s1.repo.join("crates/frob-cert/rust-toolchain.toml"),
        "[toolchain]\nchannel = \"1.99.0\"\n",
    );
    s1.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    s1.generate_lockfile();
    let (code1, _) = s1.run_cli_json();
    assert_eq!(code1, ExitCode::from(EXIT_FINDINGS));
    let out1 = check_deps(&s1.repo, &[WorkspaceRoot::core(&s1.repo)]).expect("s1");
    assert_eq!(rules_of(&out1.findings), vec![RULE_CERT_INHERITS_WORKSPACE]);

    // Spelling 2: inline table (`version = { workspace = true }`).
    let s2 = CertEnv::new("ws-inherit-inline");
    s2.write_workspace(&["crates/*"], root_extra);
    write_file(
        &s2.repo.join("crates/frob-cert/Cargo.toml"),
        "[package]\nname = \"frob-cert\"\nversion = { workspace = true }\nedition = \"2024\"\n\n[package.metadata.frob]\nlayer = 6\nrank = 1\n",
    );
    write_file(
        &s2.repo.join("crates/frob-cert/src/lib.rs"),
        "#![forbid(unsafe_code)]\npub fn s2() -> bool { true }\n",
    );
    write_file(
        &s2.repo.join("crates/frob-cert/rust-toolchain.toml"),
        "[toolchain]\nchannel = \"1.99.0\"\n",
    );
    s2.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    s2.generate_lockfile();
    let out2 = check_deps(&s2.repo, &[WorkspaceRoot::core(&s2.repo)]).expect("s2");
    assert_eq!(rules_of(&out2.findings), vec![RULE_CERT_INHERITS_WORKSPACE]);

    // Spelling 3: table section (`[lints]\nworkspace = true`).
    let s3 = CertEnv::new("ws-inherit-section");
    s3.write_workspace(&["crates/*"], root_extra);
    s3.write_clean_cert("1.99.0", "[lints]\nworkspace = true\n", "");
    s3.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    s3.generate_lockfile();
    let out3 = check_deps(&s3.repo, &[WorkspaceRoot::core(&s3.repo)]).expect("s3");
    assert_eq!(rules_of(&out3.findings), vec![RULE_CERT_INHERITS_WORKSPACE]);
}

// ============================================================================
// 3. Toolchain file rules (`cert.no-toolchain-file`, `cert.toolchain-moved`)
// ============================================================================

#[test]
fn toolchain_stable_passes() {
    for ch in ["1.99.0", "1.85"] {
        let env = CertEnv::new(&format!("tc-stable-{}", ch.replace('.', "_")));
        env.write_workspace(&["crates/*"], "");
        env.write_clean_cert(ch, "", "");
        env.write_stack_lock(&format!("[auditor]\nstable = \"{ch}\"\n"));
        env.generate_lockfile();

        let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect(ch);
        assert!(
            out.findings.is_empty(),
            "stable channel `{ch}` must pass, got {:?}",
            out.findings
        );
    }

    // Mismatch against `franken-stack.lock` `[auditor].stable` fails with `cert.toolchain-moved`.
    let moved = CertEnv::new("tc-moved");
    moved.write_workspace(&["crates/*"], "");
    moved.write_clean_cert("1.99.0", "", "");
    moved.write_stack_lock("[auditor]\nstable = \"1.98.0\"\n");
    moved.generate_lockfile();

    let (code, _) = moved.run_cli_json();
    assert_eq!(code, ExitCode::from(EXIT_FINDINGS));
    let out_moved = check_deps(&moved.repo, &[WorkspaceRoot::core(&moved.repo)]).expect("moved");
    assert_eq!(
        rules_of(&out_moved.findings),
        vec![RULE_CERT_TOOLCHAIN_MOVED]
    );
}

#[test]
fn toolchain_nightly_fails() {
    for bad_ch in [
        "nightly-2026-08-31",
        "nightly",
        "beta",
        "stable",
        "1.99.0-beta.1",
    ] {
        let env = CertEnv::new(&format!("tc-bad-{}", bad_ch.replace(['.', '-'], "_")));
        env.write_workspace(&["crates/*"], "");
        env.write_clean_cert(bad_ch, "", "");
        env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
        env.generate_lockfile();

        let (code, _) = env.run_cli_json();
        assert_eq!(
            code,
            ExitCode::from(EXIT_FINDINGS),
            "channel `{bad_ch}` must exit 2"
        );
        let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect(bad_ch);
        assert_eq!(
            rules_of(&out.findings),
            vec![RULE_CERT_NO_TOOLCHAIN_FILE],
            "channel `{bad_ch}` must fail cert.no-toolchain-file, got {:?}",
            out.findings
        );
    }
}

#[test]
fn toolchain_missing_fails() {
    let env = CertEnv::new("tc-missing");
    env.write_workspace(&["crates/*"], "");
    env.write_crate(
        "crates/frob-cert",
        "frob-cert",
        "6",
        1,
        "",
        "#![forbid(unsafe_code)]\npub fn ok() -> bool { true }\n",
    );
    env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    env.generate_lockfile();

    let (code, _) = env.run_cli_json();
    assert_eq!(code, ExitCode::from(EXIT_FINDINGS));
    let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect("missing");
    assert_eq!(rules_of(&out.findings), vec![RULE_CERT_NO_TOOLCHAIN_FILE]);
    assert_eq!(out.findings[0].path, "crates/frob-cert/rust-toolchain.toml");
}

// ============================================================================
// 4. One-owner boundary: `unsafe.cert-forbid` is NOT reported by `check-deps`
// ============================================================================

#[test]
fn cert_forbid_is_not_reported_here() {
    let env = CertEnv::new("cert-no-forbid-not-reported-here");
    env.write_workspace(&["crates/*"], "");
    // Deliberately omit `#![forbid(unsafe_code)]`.
    env.write_clean_cert("1.99.0", "", "pub fn no_forbid_attr() -> u32 { 42 }\n");
    env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    env.generate_lockfile();

    let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect("check_deps");
    assert!(
        out.findings.is_empty(),
        "missing `#![forbid(unsafe_code)]` is owned exclusively by check-unsafe (N34-07), got {:?}",
        out.findings
    );
}

// ============================================================================
// 5. Ambient-access scan (`cert.ambient-access`)
// ============================================================================

#[test]
fn ambient_access_scan() {
    let cases: &[(&str, &str)] = &[
        (
            "std-env-var",
            "#![forbid(unsafe_code)]\npub fn leak() -> Option<String> { std::env::var(\"HOME\").ok() }\n",
        ),
        (
            "std-env-args-in-lib",
            "#![forbid(unsafe_code)]\npub fn bad_lib() -> usize { std::env::args_os().count() }\n",
        ),
        (
            "std-net",
            "#![forbid(unsafe_code)]\npub fn sock() -> bool { std::net::TcpStream::connect(\"127.0.0.1:1\").is_ok() }\n",
        ),
        (
            "std-process-command",
            "#![forbid(unsafe_code)]\npub fn spawn() -> bool { std::process::Command::new(\"true\").status().is_ok() }\n",
        ),
        (
            "std-process-brace-import",
            "#![forbid(unsafe_code)]\nuse std::process::{Command, ExitCode};\npub fn spawn() -> ExitCode { let _ = Command::new(\"true\"); ExitCode::SUCCESS }\n",
        ),
        (
            "std-os-unix-net",
            "#![forbid(unsafe_code)]\npub fn uds() -> bool { std::os::unix::net::UnixStream::connect(\"/tmp/x\").is_ok() }\n",
        ),
        (
            "extern-c",
            "#![forbid(unsafe_code)]\nextern \"C\" { fn puts(s: *const i8) -> i32; }\n",
        ),
    ];

    for &(tag, src) in cases {
        let env = CertEnv::new(&format!("ambient-{tag}"));
        env.write_workspace(&["crates/*"], "");
        env.write_clean_cert("1.99.0", "", src);
        env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
        env.generate_lockfile();

        let (code, _) = env.run_cli_json();
        assert_eq!(
            code,
            ExitCode::from(EXIT_FINDINGS),
            "case {tag} must exit 2"
        );
        let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect(tag);
        assert_eq!(
            rules_of(&out.findings),
            vec![RULE_CERT_AMBIENT_ACCESS],
            "case `{tag}` must trigger cert.ambient-access, got {:?}",
            out.findings
        );
    }

    // Positive control: CLI binary reading argv via `std::env::args_os()` + `std::process::ExitCode`
    // and doc comments / string literals mentioning forbidden paths must NOT false-fire.
    let ok = CertEnv::new("ambient-bin-argv-and-comments-ok");
    ok.write_workspace(&["crates/*"], "");
    ok.write_clean_cert(
        "1.99.0",
        "[[bin]]\nname = \"frob-verify\"\npath = \"src/bin/frob-verify.rs\"\n",
        "#![forbid(unsafe_code)]\n//! Never calls std::env::var, std::net, std::process::Command, std::os::unix::net, or extern \"C\".\npub const NOTE: &str = \"std::env::var std::net extern \\\"C\\\"\";\n",
    );
    write_file(
        &ok.repo.join("crates/frob-cert/src/bin/frob-verify.rs"),
        "#![forbid(unsafe_code)]\nuse std::process::ExitCode;\nfn main() -> ExitCode {\n    let _n = std::env::args_os().count();\n    ExitCode::SUCCESS\n}\n",
    );
    ok.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    ok.generate_lockfile();

    let out_ok = check_deps(&ok.repo, &[WorkspaceRoot::core(&ok.repo)]).expect("ok");
    assert!(
        out_ok.findings.is_empty(),
        "CLI argv + ExitCode + comments/strings must pass, got {:?}",
        out_ok.findings
    );

    // Negative control inside bin: `std::env::var` in `src/bin/frob-verify.rs` MUST still fail!
    let bad_bin = CertEnv::new("ambient-bin-env-var-fails");
    bad_bin.write_workspace(&["crates/*"], "");
    bad_bin.write_clean_cert(
        "1.99.0",
        "[[bin]]\nname = \"frob-verify\"\npath = \"src/bin/frob-verify.rs\"\n",
        "",
    );
    write_file(
        &bad_bin.repo.join("crates/frob-cert/src/bin/frob-verify.rs"),
        "#![forbid(unsafe_code)]\nfn main() { let _ = std::env::var(\"SECRET\"); }\n",
    );
    bad_bin.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    bad_bin.generate_lockfile();
    let out_bad_bin =
        check_deps(&bad_bin.repo, &[WorkspaceRoot::core(&bad_bin.repo)]).expect("bad_bin");
    assert_eq!(
        rules_of(&out_bad_bin.findings),
        vec![RULE_CERT_AMBIENT_ACCESS]
    );

    // RC2-43 positive & negative controls for `crates/frob-cert/src/planted.rs`:
    // `#[cfg(feature = "planted")]` + `std::env::var_os("FROB_PLANTED")` in `src/planted.rs` passes,
    // while reading any other variable in `src/planted.rs` or reading `FROB_PLANTED` in `src/lib.rs` fails.
    let ok_planted = CertEnv::new("ambient-planted-env-ok");
    ok_planted.write_workspace(&["crates/*"], "");
    ok_planted.write_clean_cert("1.99.0", "", "#![forbid(unsafe_code)]\npub mod planted;\n");
    write_file(
        &ok_planted.repo.join("crates/frob-cert/src/planted.rs"),
        "#[cfg(feature = \"planted\")]\npub fn read() -> bool { std::env::var_os(\"FROB_PLANTED\").is_some() }\n",
    );
    ok_planted.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    ok_planted.generate_lockfile();
    let out_ok_planted =
        check_deps(&ok_planted.repo, &[WorkspaceRoot::core(&ok_planted.repo)]).expect("ok_planted");
    assert!(
        out_ok_planted.findings.is_empty(),
        "planted-gated FROB_PLANTED read in src/planted.rs must pass, got {:?}",
        out_ok_planted.findings
    );

    let bad_planted = CertEnv::new("ambient-planted-other-var-fails");
    bad_planted.write_workspace(&["crates/*"], "");
    bad_planted.write_clean_cert("1.99.0", "", "#![forbid(unsafe_code)]\npub mod planted;\n");
    write_file(
        &bad_planted.repo.join("crates/frob-cert/src/planted.rs"),
        "#[cfg(feature = \"planted\")]\npub fn read() -> bool { std::env::var_os(\"SECRET\").is_some() }\n",
    );
    bad_planted.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    bad_planted.generate_lockfile();
    let out_bad_planted = check_deps(&bad_planted.repo, &[WorkspaceRoot::core(&bad_planted.repo)])
        .expect("bad_planted");
    assert_eq!(
        rules_of(&out_bad_planted.findings),
        vec![RULE_CERT_AMBIENT_ACCESS]
    );
}

// ============================================================================
// 6. Source escape (`include*!`, `#[path]`, symlinks)
// ============================================================================

#[test]
fn include_outside_crate_fails() {
    let cases: &[(&str, &str)] = &[
        (
            "include-str",
            "#![forbid(unsafe_code)]\npub const LEAK: &str = include_str!(\"../../frob-core/src/json.rs\");\n",
        ),
        (
            "include-bytes",
            "#![forbid(unsafe_code)]\npub const LEAK: &[u8] = include_bytes!(\"../../frob-core/src/lib.rs\");\n",
        ),
        (
            "include-rs",
            "#![forbid(unsafe_code)]\ninclude!(\"../../frob-core/src/lib.rs\");\n",
        ),
        (
            "include-dynamic-env",
            "#![forbid(unsafe_code)]\npub const LEAK: &str = include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../frob-core/src/lib.rs\"));\n",
        ),
    ];

    for &(tag, src) in cases {
        let env = CertEnv::new(&format!("escape-{tag}"));
        env.write_workspace(&["crates/*"], "");
        env.write_crate("crates/frob-core", "frob-core", "0", 1, "", "");
        env.write_clean_cert("1.99.0", "", src);
        env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
        env.generate_lockfile();

        let (code, _) = env.run_cli_json();
        assert_eq!(code, ExitCode::from(EXIT_FINDINGS), "{tag} must exit 2");
        let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect(tag);
        assert_eq!(
            rules_of(&out.findings),
            vec![RULE_CERT_SOURCE_ESCAPE],
            "case `{tag}` must trigger cert.source-escape, got {:?}",
            out.findings
        );
    }

    // Positive control: `include_str!("../CONTRACT.md")` from `crates/frob-cert/tests/` stays inside `crates/frob-cert/`.
    let ok = CertEnv::new("escape-internal-include-ok");
    ok.write_workspace(&["crates/*"], "");
    ok.write_clean_cert("1.99.0", "", "");
    write_file(
        &ok.repo.join("crates/frob-cert/CONTRACT.md"),
        "# Contract\n",
    );
    write_file(
        &ok.repo.join("crates/frob-cert/tests/contract_check.rs"),
        "const DOC: &str = include_str!(\"../CONTRACT.md\");\n#[test] fn t() { assert!(!DOC.is_empty()); }\n",
    );
    ok.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    ok.generate_lockfile();
    let out_ok = check_deps(&ok.repo, &[WorkspaceRoot::core(&ok.repo)]).expect("ok");
    assert!(
        out_ok.findings.is_empty(),
        "in-crate include_str! must pass, got {:?}",
        out_ok.findings
    );
}

#[test]
fn path_attribute_outside_fails() {
    let env = CertEnv::new("escape-path-attr");
    env.write_workspace(&["crates/*"], "");
    env.write_crate("crates/frob-core", "frob-core", "0", 1, "", "");
    env.write_clean_cert(
        "1.99.0",
        "",
        "#![forbid(unsafe_code)]\n#[path = \"../../frob-core/src/lib.rs\"]\nmod stolen;\n",
    );
    env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    env.generate_lockfile();

    let (code, _) = env.run_cli_json();
    assert_eq!(code, ExitCode::from(EXIT_FINDINGS));
    let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect("path attr");
    assert_eq!(rules_of(&out.findings), vec![RULE_CERT_SOURCE_ESCAPE]);

    // Positive control: `#[path = "local.rs"]` inside `crates/frob-cert/src/` stays confined.
    let ok = CertEnv::new("escape-path-attr-local-ok");
    ok.write_workspace(&["crates/*"], "");
    ok.write_clean_cert(
        "1.99.0",
        "",
        "#![forbid(unsafe_code)]\n#[path = \"local.rs\"]\nmod local;\n",
    );
    write_file(
        &ok.repo.join("crates/frob-cert/src/local.rs"),
        "pub fn local_ok() -> u32 { 7 }\n",
    );
    ok.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    ok.generate_lockfile();
    let out_ok = check_deps(&ok.repo, &[WorkspaceRoot::core(&ok.repo)]).expect("ok");
    assert!(
        out_ok.findings.is_empty(),
        "in-crate #[path] must pass, got {:?}",
        out_ok.findings
    );
}

#[cfg(unix)]
#[test]
fn symlink_fails() {
    use std::os::unix::fs::symlink;

    let env = CertEnv::new("escape-symlink");
    env.write_workspace(&["crates/*"], "");
    env.write_crate("crates/frob-core", "frob-core", "0", 1, "", "");
    env.write_clean_cert("1.99.0", "", "");
    symlink(
        env.repo.join("crates/frob-core/src/lib.rs"),
        env.repo.join("crates/frob-cert/src/linked.rs"),
    )
    .expect("create symlink");
    env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    env.generate_lockfile();

    let (code, _) = env.run_cli_json();
    assert_eq!(code, ExitCode::from(EXIT_FINDINGS));
    let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect("symlink");
    assert_eq!(rules_of(&out.findings), vec![RULE_CERT_SOURCE_ESCAPE]);
    assert_eq!(out.findings[0].path, "crates/frob-cert/src/linked.rs");
}

// ============================================================================
// 7. Shared-source scan (RISK-36 + CX-362 plant 2)
// ============================================================================

#[test]
fn shared_file_detected() {
    // 7a. Identical normalized file inside another repo crate (`frob-core`).
    let env = CertEnv::new("shared-file-repo");
    env.write_workspace(&["crates/*"], "");
    let shared_body = "pub fn compute_digest_seed(x: u64) -> u64 {\n    x.wrapping_mul(0x517cc1b727220a95) ^ 0x9e3779b97f4a7c15\n}\n";
    env.write_crate("crates/frob-core", "frob-core", "0", 1, "", shared_body);
    env.write_clean_cert(
        "1.99.0",
        "",
        &format!("// Different header comment only!\n\n{shared_body}\n"),
    );
    env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    env.generate_lockfile();

    let (code, _) = env.run_cli_json();
    assert_eq!(code, ExitCode::from(EXIT_FINDINGS));
    let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect("shared file");
    assert_eq!(rules_of(&out.findings), vec![RULE_CERT_SHARED_SOURCE]);

    // 7b. Identical normalized file inside a sibling named in `franken-stack.lock`.
    let sib_env = CertEnv::new("shared-file-sibling");
    let sib_dir = sib_env.repo.parent().expect("parent").join(format!(
        "synth-sib-{}",
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let sib_name = sib_dir
        .file_name()
        .and_then(|s| s.to_str())
        .expect("sib name")
        .to_owned();
    write_file(&sib_dir.join("src/hash.rs"), shared_body);
    sib_env.write_workspace(&["crates/*"], "");
    sib_env.write_clean_cert("1.99.0", "", shared_body);
    sib_env.write_stack_lock(&format!(
        "[auditor]\nstable = \"1.99.0\"\n\n\
         [[foundation]]\n\
         id = \"FD-SIB\"\n\
         name = \"synth-sib\"\n\
         posture = \"pattern\"\n\
         path = \"../{sib_name}\"\n\
         git_rev = \"0123456789abcdef0123456789abcdef01234567\"\n\
         confined_to = []\n\
         admission_gate = \"none\"\n\
         fallback = \"none\"\n"
    ));
    sib_env.generate_lockfile();

    let out_sib = check_deps(&sib_env.repo, &[WorkspaceRoot::core(&sib_env.repo)]).expect("sib");
    assert_eq!(
        rules_of(&out_sib.findings),
        vec![RULE_CERT_SHARED_SOURCE],
        "identical sibling source must trigger cert.shared-source, got {:?}",
        out_sib.findings
    );

    // 7c. Exempt `crates/frob-conformance/src/oracles.rs` does NOT trigger `cert.shared-source`.
    let exempt = CertEnv::new("shared-file-conformance-oracle-exempt");
    exempt.write_workspace(&["crates/*"], "");
    exempt.write_clean_cert("1.99.0", "", shared_body);
    exempt.write_crate(
        "crates/frob-conformance",
        "frob-conformance",
        "7",
        4,
        "",
        "",
    );
    write_file(
        &exempt.repo.join("crates/frob-conformance/src/oracles.rs"),
        shared_body,
    );
    exempt.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    exempt.generate_lockfile();

    let out_ex = check_deps(&exempt.repo, &[WorkspaceRoot::core(&exempt.repo)]).expect("exempt");
    assert!(
        out_ex.findings.is_empty(),
        "frob-conformance/src/oracles.rs must be exempt, got {:?}",
        out_ex.findings
    );
}

#[test]
fn shared_40_line_run_detected() {
    // Part A: exact 40-line shared run embedded in larger distinct files.
    let env = CertEnv::new("shared-40-line-run");
    env.write_workspace(&["crates/*"], "");
    let shared_40 = generate_unique_code_block("RUN40", 40);
    let core_src = format!(
        "pub fn core_prefix() -> u64 {{ 1 }}\n{shared_40}pub fn core_suffix() -> u64 {{ 2 }}\n"
    );
    let cert_src = format!(
        "#![forbid(unsafe_code)]\npub fn cert_prefix() -> u64 {{ 10 }}\n{shared_40}pub fn cert_suffix() -> u64 {{ 20 }}\n"
    );
    env.write_crate("crates/frob-core", "frob-core", "0", 1, "", &core_src);
    env.write_clean_cert("1.99.0", "", &cert_src);
    env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    env.generate_lockfile();

    let (code, _) = env.run_cli_json();
    assert_eq!(code, ExitCode::from(EXIT_FINDINGS));
    let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect("40-line");
    assert_eq!(rules_of(&out.findings), vec![RULE_CERT_SHARED_SOURCE]);

    // Part B: CX-362 plant 2 fixture (`N34-25:cert-pasted-function`, 60+ line copy from real `frob-core/src/id.rs`).
    let plant = fixture_dir("cert-pasted-function");
    let plant_manifest = fs::read_to_string(plant.join("Cargo.toml")).expect("plant Cargo.toml");
    let plant_lib = fs::read_to_string(plant.join("src/lib.rs")).expect("plant src/lib.rs");
    let plant_tc = fs::read_to_string(plant.join("rust-toolchain.toml.fixture"))
        .expect("plant rust-toolchain.toml.fixture");
    let plant_meta = fs::read_to_string(plant.join("plant.toml")).expect("plant.toml");
    assert!(plant_meta.contains("N34-25:cert-pasted-function"));
    let real_core_id =
        fs::read_to_string(repo_root().join("crates/frob-core/src/id.rs")).expect("real id.rs");

    let cx = CertEnv::new("shared-cx362-pasted-fn");
    cx.write_workspace(&["crates/*"], "");
    cx.write_crate("crates/frob-core", "frob-core", "0", 1, "", "pub mod id;\n");
    write_file(&cx.repo.join("crates/frob-core/src/id.rs"), &real_core_id);
    write_file(
        &cx.repo.join("crates/frob-cert/Cargo.toml"),
        &plant_manifest,
    );
    write_file(&cx.repo.join("crates/frob-cert/src/lib.rs"), &plant_lib);
    write_file(
        &cx.repo.join("crates/frob-cert/rust-toolchain.toml"),
        &plant_tc,
    );
    cx.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    cx.generate_lockfile();

    let (cx_code, cx_raw) = cx.run_cli_json();
    assert_eq!(
        cx_code,
        ExitCode::from(EXIT_FINDINGS),
        "CX-362 plant 2 must exit 2: {}",
        String::from_utf8_lossy(&cx_raw)
    );
    let cx_out = check_deps(&cx.repo, &[WorkspaceRoot::core(&cx.repo)]).expect("cx362 plant 2");
    assert_eq!(rules_of(&cx_out.findings), vec![RULE_CERT_SHARED_SOURCE]);
    assert!(
        cx_out.findings[0]
            .message
            .contains("crates/frob-core/src/id.rs"),
        "expected finding to cite crates/frob-core/src/id.rs, got: {}",
        cx_out.findings[0].message
    );
}

#[test]
fn shared_39_line_run_not_reported() {
    let env = CertEnv::new("shared-39-line-ok");
    env.write_workspace(&["crates/*"], "");
    let shared_39 = generate_unique_code_block("RUN39", 39);
    let core_src = format!(
        "pub fn core_head() -> u64 {{ 111 }}\n{shared_39}pub fn core_tail() -> u64 {{ 222 }}\n"
    );
    let cert_src = format!(
        "#![forbid(unsafe_code)]\npub fn cert_head() -> u64 {{ 333 }}\n{shared_39}pub fn cert_tail() -> u64 {{ 444 }}\n"
    );
    env.write_crate("crates/frob-core", "frob-core", "0", 1, "", &core_src);
    env.write_clean_cert("1.99.0", "", &cert_src);
    env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    env.generate_lockfile();

    let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect("39-line");
    assert!(
        out.findings.is_empty(),
        "39-line shared run must not be reported (threshold is 40), got {:?}",
        out.findings
    );
}

#[test]
fn comment_and_blank_changes_do_not_hide_sharing() {
    let env = CertEnv::new("shared-40-disguised");
    env.write_workspace(&["crates/*"], "");
    let raw_lines: Vec<String> = (0..40)
        .map(|i| {
            format!(
                "pub const DISGUISE_{i:03}: u64 = {};",
                0x2000_0000_u64 + (i as u64) * 3571
            )
        })
        .collect();
    let core_src = format!(
        "pub fn core_a() -> u64 {{ 1 }}\n{}\npub fn core_b() -> u64 {{ 2 }}\n",
        raw_lines.join("\n")
    );
    // Disguise the cert copy with blank lines, `//` line comments, nested `/* /* */ */` block comments,
    // trailing comments, and extra indentation.
    let mut disguised = String::from("#![forbid(unsafe_code)]\npub fn cert_a() -> u64 { 9 }\n");
    for (idx, line) in raw_lines.iter().enumerate() {
        if idx % 3 == 0 {
            disguised.push_str("\n    // disguised comment line\n");
        }
        if idx % 5 == 0 {
            disguised.push_str("    /* outer /* nested */ block comment */\n");
        }
        disguised.push_str(&format!("        {line} // trailing comment #{idx}\n"));
    }
    disguised.push_str("pub fn cert_b() -> u64 { 10 }\n");

    env.write_crate("crates/frob-core", "frob-core", "0", 1, "", &core_src);
    env.write_clean_cert("1.99.0", "", &disguised);
    env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    env.generate_lockfile();

    let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect("disguised");
    assert_eq!(
        rules_of(&out.findings),
        vec![RULE_CERT_SHARED_SOURCE],
        "comments, blank lines, and indentation must not hide a 40-line copy, got {:?}",
        out.findings
    );
}

// ============================================================================
// 8. Allowed dependents & `cert.writer-links-reader`
// ============================================================================

#[test]
fn only_three_dependents_allowed() {
    // 8a. All three allowed dependents pass cleanly.
    let ok = CertEnv::new("dependents-three-allowed");
    ok.write_workspace(&["crates/*"], "");
    ok.write_clean_cert("1.99.0", "", "");
    ok.write_crate(
        "crates/frob-verbs",
        "frob-verbs",
        "6",
        4,
        "[dependencies]\nfrob-cert = { path = \"../frob-cert\" }\n",
        "",
    );
    ok.write_crate(
        "crates/frob-cli",
        "frob-cli",
        "7",
        2,
        "[dependencies]\nfrob-cert = { path = \"../frob-cert\" }\n",
        "",
    );
    ok.write_crate(
        "crates/frob-conformance",
        "frob-conformance",
        "7",
        4,
        "[dependencies]\nfrob-cert = { path = \"../frob-cert\" }\n",
        "",
    );
    ok.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    ok.generate_lockfile();
    let out_ok = check_deps(&ok.repo, &[WorkspaceRoot::core(&ok.repo)]).expect("ok");
    assert!(
        out_ok.findings.is_empty(),
        "allowed dependents must pass, got {:?}",
        out_ok.findings
    );

    // 8b. Direct `frob-lemma -> frob-cert` fails with `L-9.cert-dependent` + `cert.writer-links-reader`.
    let lemma = CertEnv::new("dependents-lemma-direct");
    lemma.write_workspace(&["crates/*"], "");
    lemma.write_clean_cert("1.99.0", "", "");
    lemma.write_crate(
        "crates/frob-lemma",
        "frob-lemma",
        "6",
        3,
        "[dependencies]\nfrob-cert = { path = \"../frob-cert\" }\n",
        "",
    );
    lemma.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    lemma.generate_lockfile();
    let (code_lemma, _) = lemma.run_cli_json();
    assert_eq!(code_lemma, ExitCode::from(EXIT_FINDINGS));
    let out_lemma = check_deps(&lemma.repo, &[WorkspaceRoot::core(&lemma.repo)]).expect("lemma");
    assert_eq!(
        rules_of(&out_lemma.findings),
        vec![RULE_L9_CERT_DEPENDENT, RULE_CERT_WRITER_LINKS_READER]
    );

    // 8c. Transitive layer 5 (`frob-arena`) -> `frob-lemma` -> `frob-cert` reports
    // `cert.writer-links-reader` for BOTH `frob-arena` (transitive) and `frob-lemma` (direct).
    let trans = CertEnv::new("dependents-layer5-transitive");
    trans.write_workspace(&["crates/*"], "");
    trans.write_clean_cert("1.99.0", "", "");
    trans.write_crate(
        "crates/frob-lemma",
        "frob-lemma",
        "6",
        3,
        "[dependencies]\nfrob-cert = { path = \"../frob-cert\" }\n",
        "",
    );
    trans.write_crate(
        "crates/frob-arena",
        "frob-arena",
        "5",
        1,
        "[dependencies]\nfrob-lemma = { path = \"../frob-lemma\" }\n",
        "",
    );
    trans.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    trans.generate_lockfile();
    let out_trans = check_deps(&trans.repo, &[WorkspaceRoot::core(&trans.repo)]).expect("trans");
    assert!(
        out_trans.findings.iter().any(|f| {
            f.rule == RULE_CERT_WRITER_LINKS_READER
                && f.subject == "frob-arena -> frob-cert"
                && f.message.contains("transitively")
        }),
        "layer-5 frob-arena transitive link to frob-cert must report cert.writer-links-reader, got {:?}",
        out_trans.findings
    );

    // 8d. Non-allowed layer-7 crate (`frob-tui`) -> `frob-cert` fails `L-9.cert-dependent`.
    let tui = CertEnv::new("dependents-tui-direct");
    tui.write_workspace(&["crates/*"], "");
    tui.write_clean_cert("1.99.0", "", "");
    tui.write_crate(
        "crates/frob-tui",
        "frob-tui",
        "7",
        1,
        "[dependencies]\nfrob-cert = { path = \"../frob-cert\" }\n",
        "",
    );
    tui.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    tui.generate_lockfile();
    let out_tui = check_deps(&tui.repo, &[WorkspaceRoot::core(&tui.repo)]).expect("tui");
    assert_eq!(rules_of(&out_tui.findings), vec![RULE_L9_CERT_DEPENDENT]);
}

#[test]
fn quote_char_literal_does_not_mask_ambient_extern_or_include() {
    let env = CertEnv::new("quote-char-literal-after-fix");
    env.write_workspace(&["crates/*"], "");
    env.write_crate("crates/frob-core", "frob-core", "0", 1, "", "");
    env.write_clean_cert(
        "1.99.0",
        "",
        "pub fn quote_byte(b: u8) -> bool { b == b'\"' }\n\
         pub fn quote_char(c: char) -> bool { c == '\"' }\n\
         pub fn leak_env() -> Option<String> { std::env::var(\"LEAK\").ok() }\n\
         extern \"C\" { fn ffi_leak(); }\n\
         pub const ESC: &str = include_str!(\"../../frob-core/src/lib.rs\");\n",
    );
    env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    env.generate_lockfile();

    let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect("quote char test");
    let subjects: Vec<&str> = out.findings.iter().map(|f| f.subject.as_str()).collect();
    assert!(
        out.findings
            .iter()
            .any(|f| f.rule == RULE_CERT_AMBIENT_ACCESS && f.subject == "frob-cert:std::env"),
        "b'\"' / '\"' must not mask std::env, got {subjects:?}"
    );
    assert!(
        out.findings
            .iter()
            .any(|f| f.rule == RULE_CERT_AMBIENT_ACCESS && f.subject == "frob-cert:extern \"C\""),
        "b'\"' / '\"' must not mask extern \"C\", got {subjects:?}"
    );
    assert!(
        out.findings
            .iter()
            .any(|f| f.rule == RULE_CERT_SOURCE_ESCAPE),
        "b'\"' / '\"' must not mask include_str! escape, got {subjects:?}"
    );
}

#[test]
fn grouped_and_aliased_ambient_imports_fail() {
    let cases: &[(&str, &str)] = &[
        (
            "std-grouped-process-command",
            "#![forbid(unsafe_code)]\nuse std::{fs, process::Command};\npub fn s() { let _ = Command::new(\"true\"); let _ = fs::read(\"/dev/null\"); }\n",
        ),
        (
            "std-nested-process-command",
            "#![forbid(unsafe_code)]\nuse std::{process::{ExitCode, Command}};\npub fn s() -> ExitCode { let _ = Command::new(\"true\"); ExitCode::SUCCESS }\n",
        ),
        (
            "std-grouped-process-glob",
            "#![forbid(unsafe_code)]\nuse std::{process::*};\npub fn s() { let _ = Command::new(\"true\"); }\n",
        ),
        (
            "std-process-aliased",
            "#![forbid(unsafe_code)]\nuse std::process as proc_mod;\npub fn s() { let _ = proc_mod::Command::new(\"true\"); }\n",
        ),
        (
            "std-grouped-process-aliased",
            "#![forbid(unsafe_code)]\nuse std::{process as proc_mod};\npub fn s() { let _ = proc_mod::Command::new(\"true\"); }\n",
        ),
        (
            "std-os-grouped-unix-net",
            "#![forbid(unsafe_code)]\nuse std::os::{unix::net::UnixStream};\npub fn s() -> bool { UnixStream::connect(\"/tmp/x\").is_ok() }\n",
        ),
        (
            "std-os-grouped-unix-glob",
            "#![forbid(unsafe_code)]\nuse std::os::{unix::*};\npub fn s() {}\n",
        ),
        (
            "std-grouped-nested-os-unix-net",
            "#![forbid(unsafe_code)]\nuse std::{os::{unix::{net::UnixStream}}};\npub fn s() -> bool { UnixStream::connect(\"/tmp/x\").is_ok() }\n",
        ),
    ];

    for &(tag, src) in cases {
        let env = CertEnv::new(&format!("ambient-{tag}"));
        env.write_workspace(&["crates/*"], "");
        env.write_clean_cert("1.99.0", "", src);
        env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
        env.generate_lockfile();

        let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect(tag);
        assert_eq!(
            rules_of(&out.findings),
            vec![RULE_CERT_AMBIENT_ACCESS],
            "case `{tag}` must trigger cert.ambient-access, got {:?}",
            out.findings
        );
    }

    // Positive control: grouped `std::{collections::BTreeMap, process::ExitCode}` must pass.
    let ok = CertEnv::new("ambient-grouped-exitcode-ok");
    ok.write_workspace(&["crates/*"], "");
    ok.write_clean_cert(
        "1.99.0",
        "",
        "#![forbid(unsafe_code)]\nuse std::{collections::BTreeMap, process::ExitCode};\npub fn ok() -> (BTreeMap<u8, u8>, ExitCode) { (BTreeMap::new(), ExitCode::SUCCESS) }\n",
    );
    ok.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    ok.generate_lockfile();
    let out_ok = check_deps(&ok.repo, &[WorkspaceRoot::core(&ok.repo)]).expect("ok");
    assert!(
        out_ok.findings.is_empty(),
        "grouped std::{{collections::BTreeMap, process::ExitCode}} must pass, got {:?}",
        out_ok.findings
    );
}

#[test]
fn cfg_attr_path_and_obfuscated_include_escapes_fail() {
    let cases: &[(&str, &str)] = &[
        (
            "cfg-attr-path",
            "#![forbid(unsafe_code)]\n#[cfg_attr(all(), path = \"../../frob-core/src/lib.rs\")]\nmod stolen;\n",
        ),
        (
            "nested-cfg-attr-path",
            "#![forbid(unsafe_code)]\n#[cfg_attr(any(unix, windows), allow(dead_code), cfg_attr(all(), path = \"../../frob-core/src/lib.rs\"))]\nmod stolen;\n",
        ),
        (
            "include-concat-abs",
            "#![forbid(unsafe_code)]\npub const LEAK: &str = include_str!(concat!(\"/etc\", \"/passwd\"));\n",
        ),
        (
            "include-concat-split-dots",
            "#![forbid(unsafe_code)]\npub const LEAK: &str = include_str!(concat!(\".\", \".\", \"/\", \".\", \".\", \"/frob-core/src/lib.rs\"));\n",
        ),
        (
            "include-hex-escape-dots",
            "#![forbid(unsafe_code)]\npub const LEAK: &str = include_str!(\"\\x2e\\x2e/\\x2e\\x2e/frob-core/src/lib.rs\");\n",
        ),
        (
            "include-unicode-escape-dots",
            "#![forbid(unsafe_code)]\npub const LEAK: &str = include_str!(\"\\u{2e}\\u{2e}/\\u{2e}\\u{2e}/frob-core/src/lib.rs\");\n",
        ),
        (
            "path-hex-escape-dots",
            "#![forbid(unsafe_code)]\n#[path = \"\\x2e\\x2e/\\x2e\\x2e/frob-core/src/lib.rs\"]\nmod stolen;\n",
        ),
    ];

    for &(tag, src) in cases {
        let env = CertEnv::new(&format!("escape-{tag}"));
        env.write_workspace(&["crates/*"], "");
        env.write_crate("crates/frob-core", "frob-core", "0", 1, "", "");
        env.write_clean_cert("1.99.0", "", src);
        env.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
        env.generate_lockfile();

        let out = check_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]).expect(tag);
        assert_eq!(
            rules_of(&out.findings),
            vec![RULE_CERT_SOURCE_ESCAPE],
            "case `{tag}` must trigger cert.source-escape, got {:?}",
            out.findings
        );
    }

    // Positive control: `#[cfg_attr(unix, path = "local.rs")]` inside `crates/frob-cert/src/` stays confined.
    let ok = CertEnv::new("escape-cfg-attr-local-ok");
    ok.write_workspace(&["crates/*"], "");
    ok.write_clean_cert(
        "1.99.0",
        "",
        "#![forbid(unsafe_code)]\n#[cfg_attr(unix, path = \"local.rs\")]\nmod local;\n",
    );
    write_file(
        &ok.repo.join("crates/frob-cert/src/local.rs"),
        "pub fn local_ok() -> u32 { 7 }\n",
    );
    ok.write_stack_lock("[auditor]\nstable = \"1.99.0\"\n");
    ok.generate_lockfile();
    let out_ok = check_deps(&ok.repo, &[WorkspaceRoot::core(&ok.repo)]).expect("ok");
    assert!(
        out_ok.findings.is_empty(),
        "in-crate #[cfg_attr(..., path = \"local.rs\")] must pass, got {:?}",
        out_ok.findings
    );
}

// ============================================================================
// 9. Clean repository: INV-WS-02, GATE-WS-03 clause (a), D0 determinism, 3s budget
// ============================================================================

#[test]
fn clean_tree_auditor_rules_and_gate_ws_03_clause_a_within_budget() {
    let root = repo_root();

    let run_once = || -> (ExitCode, Vec<u8>, Duration) {
        let t0 = Instant::now();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let args = vec![
            "check-deps".to_owned(),
            "--root".to_owned(),
            root.to_string_lossy().into_owned(),
            "--json".to_owned(),
        ];
        let code = cli::run(TEST_COMMANDS, &args, &mut out, &mut err);
        let elapsed = t0.elapsed();
        assert!(
            err.is_empty(),
            "unexpected stderr on clean repo: {}",
            String::from_utf8_lossy(&err)
        );
        (code, out, elapsed)
    };

    let (code1, raw1, dur1) = run_once();
    assert_eq!(
        code1,
        ExitCode::from(EXIT_OK),
        "clean repo must pass check-deps with exit 0: {}",
        String::from_utf8_lossy(&raw1)
    );
    validate_report_json(&raw1).expect("report schema valid");

    // D0 determinism: two direct check_deps invocations produce identical findings and facts.
    let ws = WorkspaceRoot::core(&root);
    let out1 = check_deps(&root, std::slice::from_ref(&ws)).expect("check_deps run 1");
    let out2 = check_deps(&root, std::slice::from_ref(&ws)).expect("check_deps run 2");
    assert!(out1.findings.is_empty());
    assert_eq!(
        out1.findings, out2.findings,
        "D0 determinism: repeated check-deps findings must be identical"
    );
    assert_eq!(
        out1.facts, out2.facts,
        "D0 determinism: repeated check-deps facts must be identical"
    );

    let admitted = admit(&raw1, &Limits::default()).expect("admit report 1");
    let v = admitted.value();
    assert_eq!(
        json_get(v, &["schema"]).and_then(Json::as_str),
        Some(REPORT_SCHEMA)
    );
    assert_eq!(json_get(v, &["ok"]).and_then(Json::as_bool), Some(true));
    assert_eq!(
        json_get(v, &["facts", "frob_cert", "present"]).and_then(Json::as_bool),
        Some(true)
    );
    assert_eq!(
        json_get(v, &["facts", "frob_cert", "dependency_count"]).and_then(json_i64),
        Some(0)
    );
    assert_eq!(
        json_get(v, &["facts", "frob_cert", "cargo_tree_lines"]).and_then(json_i64),
        Some(1)
    );
    assert_eq!(
        json_get(v, &["facts", "frob_cert", "stable_channel"]).and_then(Json::as_str),
        Some("1.99.0")
    );
    assert_eq!(
        json_get(v, &["facts", "frob_cert", "stack_lock_auditor_stable"]).and_then(Json::as_str),
        Some("1.99.0")
    );
    assert_eq!(
        json_get(v, &["facts", "frob_cert", "line_cap"]).and_then(json_i64),
        Some(CERT_LINE_CAP as i64)
    );
    let line_count = json_get(v, &["facts", "frob_cert", "line_count"])
        .and_then(json_i64)
        .expect("line_count int");
    assert!(
        line_count > 0 && line_count <= CERT_LINE_CAP as i64,
        "frob-cert line_count={line_count} out of (0, {CERT_LINE_CAP}]"
    );
    assert_eq!(
        json_get(v, &["facts", "frob_cert", "shared_source_findings"]).and_then(json_i64),
        Some(0)
    );
    assert_eq!(
        json_get(v, &["facts", "frob_cert", "gate_ws_03_clause_a", "gate"]).and_then(Json::as_str),
        Some("GATE-WS-03")
    );
    assert_eq!(
        json_get(v, &["facts", "frob_cert", "gate_ws_03_clause_a", "clause"])
            .and_then(Json::as_str),
        Some("a")
    );
    assert_eq!(
        json_get(
            v,
            &[
                "facts",
                "frob_cert",
                "gate_ws_03_clause_a",
                "dependency_count"
            ]
        )
        .and_then(json_i64),
        Some(0)
    );
    assert_eq!(
        json_get(
            v,
            &["facts", "frob_cert", "gate_ws_03_clause_a", "satisfied"]
        )
        .and_then(Json::as_bool),
        Some(true)
    );

    // Measure just the N34-25 auditor rules + shared-source scan on warm metadata against the 3s budget.
    // Keep the 3s GATE-WS-04 budget while allowing the best of up to 5 passes to absorb transient
    // disk contention on shared hosts (RC2-07).
    let declared = xtask::metadata::load_declared_metadata(&root, &ws).expect("declared");
    let resolved = xtask::metadata::load_resolved_metadata(&root, &ws).expect("resolved");
    let resolved_all = xtask::metadata::load_resolved_metadata_all_features(&root, &ws).ok();
    let stack_lock = xtask::stack::lock::load(&root.join("franken-stack.lock")).expect("lock");
    const BUDGET: Duration = Duration::from_secs(3);
    const MAX_PASSES: usize = 5;
    let mut best_elapsed = Duration::MAX;
    let mut pass_durations = Vec::with_capacity(MAX_PASSES);
    for _ in 0..MAX_PASSES {
        let mut auditor_findings = Vec::new();
        let t_auditor = Instant::now();
        let cert_facts = xtask::check_deps_cert::evaluate_cert_auditor(
            &root,
            &declared.members,
            &resolved,
            resolved_all.as_ref(),
            &stack_lock,
            xtask::crate_map::CRATE_MAP,
            &mut auditor_findings,
        );
        let elapsed = t_auditor.elapsed();
        assert!(
            auditor_findings.is_empty(),
            "clean tree auditor findings must be empty, got {auditor_findings:?}"
        );
        assert_eq!(cert_facts.dependency_count, 0);
        assert_eq!(cert_facts.shared_source_findings, 0);
        pass_durations.push(elapsed);
        if elapsed < best_elapsed {
            best_elapsed = elapsed;
        }
        if best_elapsed <= BUDGET {
            break;
        }
    }
    let _ = std::io::Write::write_fmt(
        &mut std::io::stderr(),
        format_args!(
            "N34-25 timing: best_auditor_elapsed={best_elapsed:?}, passes={pass_durations:?}, cli_run_elapsed={dur1:?}, line_count={line_count}\n"
        ),
    );
    assert!(
        best_elapsed <= BUDGET,
        "N34-25 auditor rules + shared-source scan best of {MAX_PASSES} passes took {best_elapsed:?} (passes={pass_durations:?}), exceeding 3s GATE-WS-04 budget (full cli check-deps took {dur1:?})"
    );
}

#![deny(unsafe_code)]

//! Integration tests for `N00-23`: the non-goal register (`registries/nongoals.toml`,
//! `NONGOAL-01`..`NONGOAL-16`), `check-deps` deny rows (`core.forbidden-package` and
//! `L-5.forbidden`), FrankenSim aero member validation at the pin, target & `cfg(windows)`
//! guards, admitted-feature map checks, Gymnasium binding symbol surface guard, delegated
//! guard meta-checks, and `docs/SCOPE.md` parity.
//!
//! Zero `unsafe`, zero network, never deletes scratch dirs (COMMON.md 9b).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::nongoals::{
    EXPECTED_NONGOAL_COUNT, EXPECTED_SUPPORTED_TARGETS, NONGOALS_REGISTRY_PATH, NongoalDepRow,
    NongoalRegister, SCOPE_DOC_MARKER, SCOPE_DOC_PATH, detect_active_milestone,
    extract_xtask_nongoal_rows, read_frankensim_pin, render_scope_markdown,
    scan_rust_source_for_windows, scan_windows_cfg, validate_admitted_features,
    validate_aero_rows_against_frankensim_pin, validate_binding_exports, validate_delegated_guards,
    validate_nongoal_dependency_rows, validate_supported_targets_bytes,
};
use frob_core::json::{Json, Limits, Spanned, admit};
use frob_core::registry::toml::{self as strict_toml, Value as TomlValue};

static COUNTER: AtomicU64 = AtomicU64::new(0);
static XTASK_BIN: OnceLock<PathBuf> = OnceLock::new();

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/frob-conformance sits two levels below repo root")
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
        .join("frob-n00-23")
        .join(format!("nongoals-{label}-{ts}-{pid}-{n}"));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write fixture file");
}

fn normalize_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn jget<'a>(val: &'a Json<'a>, key: &str) -> Option<&'a Json<'a>> {
    val.get(key).map(|sp| &sp.value)
}

fn jstr<'a>(val: &'a Json<'a>, key: &str) -> Option<&'a str> {
    jget(val, key).and_then(Json::as_str)
}

fn jarr<'a>(val: &'a Json<'a>, key: &str) -> Option<&'a [Spanned<'a>]> {
    jget(val, key).and_then(Json::as_array)
}

fn find_existing_xtask(test_exe: &Path) -> Option<PathBuf> {
    if let Ok(explicit) = env::var("FROB_XTASK_BIN") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut cur = test_exe.parent();
    for _ in 0..6 {
        let Some(dir) = cur else { break };
        let cand = dir.join("xtask");
        if cand.is_file() {
            return Some(cand);
        }
        cur = dir.parent();
    }
    None
}

fn xtask_binary() -> &'static Path {
    XTASK_BIN
        .get_or_init(|| {
            let exe = env::current_exe().expect("current test exe");
            if let Some(found) = find_existing_xtask(&exe) {
                return found;
            }
            let manifest = repo_root().join("Cargo.toml");
            let output = Command::new("cargo")
                .args([
                    "build",
                    "--offline",
                    "--quiet",
                    "--message-format=json",
                    "--manifest-path",
                    &manifest.to_string_lossy(),
                    "-p",
                    "xtask",
                    "--bin",
                    "xtask",
                ])
                .output()
                .expect("invoke cargo build for xtask binary");
            assert!(
                output.status.success(),
                "building xtask binary failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let mut found_exe: Option<PathBuf> = None;
            for line in output.stdout.split(|&b| b == b'\n') {
                if line.is_empty() {
                    continue;
                }
                let Ok(adm) = admit(line, &Limits::default()) else {
                    continue;
                };
                let doc = &adm.root().value;
                if jstr(doc, "reason") == Some("compiler-artifact")
                    && jget(doc, "target").and_then(|t| jstr(t, "name")) == Some("xtask")
                    && let Some(path) = jstr(doc, "executable")
                {
                    found_exe = Some(PathBuf::from(path));
                    break;
                }
            }
            found_exe.expect("cargo build must report xtask executable path")
        })
        .as_path()
}

#[derive(Debug, Clone)]
struct FindingRow {
    rule: String,
    subject: String,
    message: String,
}

fn run_xtask_check_deps(ws_root: &Path) -> (i32, Vec<FindingRow>, String) {
    let out = Command::new(xtask_binary())
        .args(["check-deps", "--root", &ws_root.to_string_lossy(), "--json"])
        .output()
        .expect("invoke xtask check-deps");
    let exit = out.status.code().unwrap_or(-1);
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let adm_res = admit(&out.stdout, &Limits::default());
    assert!(
        adm_res.is_ok(),
        "xtask check-deps did not emit valid JSON (exit={exit}): {:?}\nstdout={}\nstderr={stderr}",
        adm_res.as_ref().err(),
        String::from_utf8_lossy(&out.stdout)
    );
    let adm = adm_res.expect("admitted JSON report");
    let doc = &adm.root().value;
    let mut findings = Vec::new();
    if let Some(arr) = jarr(doc, "findings") {
        for sp in arr {
            let v = &sp.value;
            findings.push(FindingRow {
                rule: jstr(v, "rule").unwrap_or("").to_owned(),
                subject: jstr(v, "subject").unwrap_or("").to_owned(),
                message: jstr(v, "message").unwrap_or("").to_owned(),
            });
        }
    }
    (exit, findings, stderr)
}

/// Offline miniature workspace fixture with local directory registry for `xtask check-deps`.
struct SynthCheckDepsEnv {
    base: PathBuf,
    repo: PathBuf,
    reg: PathBuf,
}

impl SynthCheckDepsEnv {
    fn new(label: &str) -> Self {
        let base = make_scratch_dir(label);
        let repo = base.join("repo");
        let reg = base.join("local-reg");
        fs::create_dir_all(&repo).expect("mkdir repo");
        fs::create_dir_all(&reg).expect("mkdir local-reg");

        let reg_posix = normalize_path(&reg);
        write_file(
            &base.join(".cargo/config.toml"),
            &format!(
                "[source.crates-io]\nreplace-with = \"local-reg\"\n\n\
                 [source.local-reg]\ndirectory = \"{reg_posix}\"\n"
            ),
        );
        write_file(
            &repo.join("franken-stack.lock"),
            "toolchain = \"nightly-2026-08-31\"\n",
        );
        Self { base, repo, reg }
    }

    fn add_reg_crate(&self, name: &str, version: &str) {
        let dir = self.reg.join(format!("{name}-{version}"));
        write_file(
            &dir.join("Cargo.toml"),
            &format!(
                "[workspace]\n\n[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2021\"\n"
            ),
        );
        write_file(&dir.join("src/lib.rs"), "// synthetic registry crate\n");
        write_file(&dir.join(".cargo-checksum.json"), "{\"files\":{}}\n");
    }

    fn add_sibling_crate(&self, rel_from_base: &str, name: &str, version: &str) {
        let dir = self.base.join(rel_from_base);
        write_file(
            &dir.join("Cargo.toml"),
            &format!(
                "[workspace]\n\n[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2021\"\n"
            ),
        );
        write_file(&dir.join("src/lib.rs"), "// synthetic sibling crate\n");
    }

    fn write_core_workspace(&self, members: &[&str]) {
        let list = members
            .iter()
            .map(|m| format!("    \"{m}\","))
            .collect::<Vec<_>>()
            .join("\n");
        write_file(
            &self.repo.join("Cargo.toml"),
            &format!(
                "[workspace]\nresolver = \"3\"\nmembers = [\n{list}\n]\n\
                 exclude = [\"apps\", \"spark\", \"derive\", \"bindings\", \"worker\"]\n\n\
                 [workspace.lints.rust]\nunsafe_code = \"deny\"\n"
            ),
        );
    }

    fn add_core_crate(&self, rel: &str, name: &str, layer: u8, rank: u8, deps_toml: &str) {
        let dir = self.repo.join(rel);
        write_file(
            &dir.join("Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n\
                 [package.metadata.frob]\nlayer = {layer}\nrank = {rank}\n\n\
                 [dependencies]\n{deps_toml}\n\
                 [lints]\nworkspace = true\n"
            ),
        );
        write_file(&dir.join("src/lib.rs"), "// synthetic core crate\n");
    }

    fn add_apps_workspace(&self, deps_toml: &str) {
        let apps = self.repo.join("apps");
        write_file(
            &apps.join("Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"frob\"]\n",
        );
        let frob = apps.join("frob");
        write_file(
            &frob.join("Cargo.toml"),
            &format!(
                "[package]\nname = \"frob\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n\
                 [dependencies]\n{deps_toml}\n"
            ),
        );
        write_file(&frob.join("src/main.rs"), "fn main() {}\n");
    }

    fn generate_lockfile(&self, ws_dir: &Path) {
        let out = Command::new("cargo")
            .current_dir(ws_dir)
            .args([
                "generate-lockfile",
                "--offline",
                "--manifest-path",
                &ws_dir.join("Cargo.toml").to_string_lossy(),
            ])
            .output()
            .expect("invoke cargo generate-lockfile --offline");
        assert!(
            out.status.success(),
            "cargo generate-lockfile failed in {}:\n{}",
            ws_dir.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

// ============================================================================
// 1. sixteen_nongoals + empty_guard_rejected
// ============================================================================

#[test]
fn sixteen_nongoals() {
    let root = repo_root();
    let reg = NongoalRegister::load_from_path(&root.join(NONGOALS_REGISTRY_PATH))
        .expect("registries/nongoals.toml must parse cleanly");
    assert_eq!(reg.nongoals.len(), EXPECTED_NONGOAL_COUNT);
    for (idx, ng) in reg.nongoals.iter().enumerate() {
        let expected_id = format!("NONGOAL-{:02}", idx + 1);
        assert_eq!(ng.id, expected_id);
        assert!(!ng.not_in_scope.trim().is_empty());
        assert!(!ng.reason.trim().is_empty());
        assert!(!ng.guard.kind.trim().is_empty());
        assert!(!ng.guard.locator.trim().is_empty());
        assert!(!ng.guard.tests.is_empty());
        assert!(!ng.guard_owner.is_empty());
    }
}

#[test]
fn empty_guard_rejected() {
    let root = repo_root();
    let raw = fs::read_to_string(root.join(NONGOALS_REGISTRY_PATH)).expect("read nongoals.toml");
    let mutated = raw.replacen("kind = \"check-deps-core-forbidden\"", "kind = \"\"", 1);
    assert_ne!(mutated, raw, "fixture must mutate NONGOAL-01 guard.kind");
    let err = NongoalRegister::parse_bytes(mutated.as_bytes())
        .expect_err("empty guard.kind must be rejected");
    assert!(
        err.message.contains("kind") && err.message.contains("empty"),
        "unexpected error for empty guard: {err}"
    );
}

// ============================================================================
// 2. rendering_crate_in_core_graph_denied (NONGOAL-01 -> core.forbidden-package)
// ============================================================================

#[test]
fn rendering_crate_in_core_graph_denied() {
    let env = SynthCheckDepsEnv::new("nongoal01-render");
    env.add_reg_crate("three-d", "0.17.0");
    env.write_core_workspace(&["crates/frob-core"]);
    env.add_core_crate(
        "crates/frob-core",
        "frob-core",
        0,
        1,
        "three-d = { version = \"=0.17.0\", default-features = false }\n",
    );
    env.generate_lockfile(&env.repo);

    let (exit, findings, stderr) = run_xtask_check_deps(&env.repo);
    assert_eq!(
        exit, 2,
        "rendering crate in core graph must fail check-deps (stderr={stderr})"
    );
    assert!(
        findings.iter().any(|f| {
            f.rule == "core.forbidden-package"
                && f.message.contains("three-d")
                && f.message.contains("nongoal = \"NONGOAL-01\"")
        }),
        "expected core.forbidden-package citing nongoal = \"NONGOAL-01\" for three-d, got: {findings:?}"
    );
}

// ============================================================================
// 3. aero_crate_in_core_graph_denied (NONGOAL-03 -> core.forbidden-package)
// ============================================================================

#[test]
fn aero_crate_in_core_graph_denied() {
    let env = SynthCheckDepsEnv::new("nongoal03-aero");
    env.add_sibling_crate("frankensim/crates/fs-wing", "fs-wing", "0.1.0");
    env.write_core_workspace(&["crates/frob-fsim"]);
    env.add_core_crate(
        "crates/frob-fsim",
        "frob-fsim",
        0,
        2,
        "fs-wing = { path = \"../../../frankensim/crates/fs-wing\", default-features = false }\n",
    );
    env.generate_lockfile(&env.repo);

    let (exit, findings, stderr) = run_xtask_check_deps(&env.repo);
    assert_eq!(
        exit, 2,
        "fs-wing through frob-fsim must fail check-deps (stderr={stderr})"
    );
    assert!(
        findings.iter().any(|f| {
            f.rule == "core.forbidden-package"
                && f.message.contains("fs-wing")
                && f.message.contains("nongoal = \"NONGOAL-03\"")
        }),
        "expected core.forbidden-package citing nongoal = \"NONGOAL-03\" for fs-wing, got: {findings:?}"
    );
}

// ============================================================================
// 3b. aeroac_direct_dependency_denied & multiphysics_group_off_by_default
//     (NONGOAL-03 delegated decision for fs-aeroac)
// ============================================================================

#[test]
fn aeroac_direct_dependency_denied() {
    let env = SynthCheckDepsEnv::new("nongoal03-aeroac");
    env.add_sibling_crate("frankensim/crates/fs-aeroac", "fs-aeroac", "0.1.0");
    env.write_core_workspace(&["crates/frob-core"]);
    env.add_core_crate(
        "crates/frob-core",
        "frob-core",
        0,
        1,
        "fs-aeroac = { path = \"../../../frankensim/crates/fs-aeroac\", default-features = false }\n",
    );
    env.generate_lockfile(&env.repo);

    let (exit, findings, stderr) = run_xtask_check_deps(&env.repo);
    assert_eq!(
        exit, 2,
        "direct dependency on fs-aeroac must fail check-deps (stderr={stderr})"
    );
    assert!(
        findings.iter().any(|f| {
            f.rule == "L-5.forbidden"
                && f.subject.contains("fs-aeroac")
                && f.message.contains("nongoal = \"NONGOAL-03\"")
        }),
        "expected L-5.forbidden citing nongoal = \"NONGOAL-03\" for fs-aeroac, got: {findings:?}"
    );
}

#[test]
fn multiphysics_group_off_by_default() {
    let root = repo_root();

    // 1. frob-fsim/contract.toml declares `multiphysics` with `default = false`.
    let contract_bytes =
        fs::read(root.join("crates/frob-fsim/contract.toml")).expect("read frob-fsim contract");
    let contract = strict_toml::parse(&contract_bytes).expect("parse frob-fsim/contract.toml");
    let mp_default = contract
        .get("features")
        .and_then(TomlValue::as_table)
        .and_then(|f| f.get("multiphysics"))
        .and_then(TomlValue::as_table)
        .and_then(|m| m.get("default"))
        .and_then(TomlValue::as_bool);
    assert_eq!(
        mp_default,
        Some(false),
        "frob-fsim/contract.toml [features.multiphysics].default must be false"
    );

    // 2. `cargo metadata --no-deps --locked --offline` confirms `multiphysics` is NOT in
    //    `frob-fsim`'s default feature set and no core member enables it or depends directly on `fs-aeroac`.
    let out = Command::new("cargo")
        .current_dir(&root)
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--locked",
            "--offline",
        ])
        .output()
        .expect("run cargo metadata on real workspace");
    assert!(
        out.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let adm = admit(&out.stdout, &Limits::default()).expect("parse cargo metadata JSON");
    let pkgs = jarr(&adm.root().value, "packages").expect("metadata packages array");
    let mut saw_frob_fsim = false;
    for sp in pkgs {
        let pkg = &sp.value;
        let name = jstr(pkg, "name").unwrap_or("");
        if name == "frob-fsim" {
            saw_frob_fsim = true;
            if let Some(feats) = jget(pkg, "features")
                && let Some(defaults) = jarr(feats, "default")
            {
                for d in defaults {
                    assert_ne!(
                        d.value.as_str(),
                        Some("multiphysics"),
                        "frob-fsim default features must not enable `multiphysics`"
                    );
                }
            }
        }
        if let Some(deps) = jarr(pkg, "dependencies") {
            for dsp in deps {
                let dep = &dsp.value;
                let dep_name = jstr(dep, "name").unwrap_or("");
                assert_ne!(
                    dep_name, "fs-aeroac",
                    "workspace crate `{name}` must not directly depend on `fs-aeroac`"
                );
                if dep_name == "frob-fsim"
                    && let Some(req_feats) = jarr(dep, "features")
                {
                    let is_optional = jget(dep, "optional")
                        .and_then(Json::as_bool)
                        .unwrap_or(false);
                    for f in req_feats {
                        if f.value.as_str() == Some("multiphysics") {
                            assert!(
                                is_optional,
                                "workspace crate `{name}` enables frob-fsim/multiphysics unconditionally"
                            );
                        }
                    }
                }
            }
        }
    }
    assert!(
        saw_frob_fsim,
        "core workspace metadata must include frob-fsim"
    );

    // 3. Cite the existing xtask airlock & tier enforcement checks (`fsim.default-set`, `tier.default-on`).
    let airlock_src = fs::read_to_string(root.join("crates/xtask/src/check_deps_airlock.rs"))
        .expect("read check_deps_airlock.rs");
    assert!(
        airlock_src.contains("fsim.default-set") && airlock_src.contains("tier.default-on"),
        "check_deps_airlock.rs must enforce fsim.default-set and tier.default-on"
    );
}

// ============================================================================
// 4. ros_client_dependency_denied (NONGOAL-04 -> L-5.forbidden in apps/)
// ============================================================================

#[test]
fn ros_client_dependency_denied() {
    let env = SynthCheckDepsEnv::new("nongoal04-ros");
    env.add_reg_crate("rclrs", "0.4.0");
    env.write_core_workspace(&["crates/frob-core"]);
    env.add_core_crate("crates/frob-core", "frob-core", 0, 1, "");
    env.generate_lockfile(&env.repo);
    env.add_apps_workspace("rclrs = { version = \"=0.4.0\", default-features = false }\n");
    env.generate_lockfile(&env.repo.join("apps"));

    let (exit, findings, stderr) = run_xtask_check_deps(&env.repo);
    assert_eq!(
        exit, 2,
        "rclrs in apps/ must fail check-deps (stderr={stderr})"
    );
    assert!(
        findings.iter().any(|f| {
            f.rule == "L-5.forbidden"
                && f.subject.contains("rclrs")
                && f.message.contains("nongoal = \"NONGOAL-04\"")
        }),
        "expected L-5.forbidden citing nongoal = \"NONGOAL-04\" for rclrs in apps/, got: {findings:?}"
    );
}

// ============================================================================
// 5. serial_crate_denied_anywhere (NONGOAL-04 -> L-5.forbidden)
// ============================================================================

#[test]
fn serial_crate_denied_anywhere() {
    let env = SynthCheckDepsEnv::new("nongoal04-serial");
    env.add_reg_crate("serialport", "4.5.0");
    env.add_reg_crate("tokio-serial", "5.4.0");
    env.write_core_workspace(&["crates/frob-core"]);
    env.add_core_crate(
        "crates/frob-core",
        "frob-core",
        0,
        1,
        "serialport = { version = \"=4.5.0\", default-features = false }\n\
         tokio-serial = { version = \"=5.4.0\", default-features = false }\n",
    );
    env.generate_lockfile(&env.repo);

    let (exit, findings, stderr) = run_xtask_check_deps(&env.repo);
    assert_eq!(
        exit, 2,
        "serialport/tokio-serial must fail check-deps (stderr={stderr})"
    );
    assert!(
        findings.iter().any(|f| {
            f.rule == "L-5.forbidden"
                && f.subject.contains("serialport")
                && f.message.contains("nongoal = \"NONGOAL-04\"")
        }),
        "expected L-5.forbidden citing nongoal = \"NONGOAL-04\" for serialport, got: {findings:?}"
    );
    assert!(
        findings.iter().any(|f| {
            f.rule == "L-5.forbidden"
                && f.subject.contains("tokio-serial")
                && f.message.contains("nongoal = \"NONGOAL-04\"")
        }),
        "expected exact-first L-5.forbidden citing nongoal = \"NONGOAL-04\" for tokio-serial, got: {findings:?}"
    );
}

// ============================================================================
// 6. nongoal_rows_name_records
// ============================================================================

#[test]
fn nongoal_rows_name_records() {
    let root = repo_root();
    let reg = NongoalRegister::load_from_path(&root.join(NONGOALS_REGISTRY_PATH))
        .expect("load registries/nongoals.toml");
    let rows = extract_xtask_nongoal_rows(&root).expect("extract xtask nongoal rows");
    assert!(
        !rows.core_rows.is_empty(),
        "FORBIDDEN_CORE_PACKAGES must have NONGOAL-01 and NONGOAL-03 rows"
    );
    assert!(
        !rows.direct_rows.is_empty(),
        "FORBIDDEN_DIRECT_NAMES must have NONGOAL-03 and NONGOAL-04 rows"
    );

    validate_nongoal_dependency_rows(&reg, &rows)
        .expect("all live xtask nongoal rows must name records in registries/nongoals.toml");

    // Negative control: a planted row naming `NONGOAL-99` must fail.
    let mut bad_rows = rows.clone();
    bad_rows.core_rows.push(NongoalDepRow {
        pattern: "rogue-renderer".to_owned(),
        nongoal_id: "NONGOAL-99".to_owned(),
    });
    let errs = validate_nongoal_dependency_rows(&reg, &bad_rows)
        .expect_err("row citing NONGOAL-99 must fail");
    assert!(
        errs.iter().any(|e| e.contains("NONGOAL-99")),
        "expected NONGOAL-99 diagnostic, got: {errs:?}"
    );
}

// ============================================================================
// 7. aero_rows_name_frankensim_members
// ============================================================================

#[test]
#[allow(clippy::print_stdout)]
fn aero_rows_name_frankensim_members() {
    let root = repo_root();
    let fsim_repo = root.parent().expect("projects root").join("frankensim");
    assert!(
        fsim_repo.join(".git").exists() || fsim_repo.join("Cargo.toml").is_file(),
        "expected sibling checkout or git-archive export at {}",
        fsim_repo.display()
    );
    let pin = read_frankensim_pin(&root).expect("read FD-FSIM pin from franken-stack.lock");
    let rows = extract_xtask_nongoal_rows(&root).expect("extract xtask nongoal rows");
    let aero_owned: Vec<String> = rows
        .core_rows
        .into_iter()
        .chain(rows.direct_rows)
        .filter_map(|r| (r.nongoal_id == "NONGOAL-03").then_some(r.pattern))
        .collect();
    assert!(
        aero_owned.len() >= 5,
        "expected at least 5 NONGOAL-03 rows (4 core + fs-aeroac direct), got: {aero_owned:?}"
    );
    let aero_refs: Vec<&str> = aero_owned.iter().map(String::as_str).collect();

    let scan = validate_aero_rows_against_frankensim_pin(&fsim_repo, &pin, &aero_refs)
        .expect("every NONGOAL-03 row must name a FrankenSim workspace member at FD-FSIM pin");
    println!(
        "aero_rows_name_frankensim_members: source={} members={}",
        scan.source,
        scan.members.len()
    );
    assert!(
        scan.source.starts_with("git:") || scan.source.starts_with("export:"),
        "unexpected source tag: {}",
        scan.source
    );
    assert!(
        scan.members.len() > 100,
        "expected full FrankenSim workspace member scan, found only {}",
        scan.members.len()
    );

    // Negative control: a row naming no FrankenSim workspace member must fail.
    let errs = validate_aero_rows_against_frankensim_pin(
        &fsim_repo,
        &pin,
        &["fs-wing", "fs-nonexistent-aero"],
    )
    .expect_err("unknown FrankenSim aero member must fail");
    assert!(
        errs.iter().any(|e| e.contains("fs-nonexistent-aero")),
        "expected diagnostic naming fs-nonexistent-aero, got: {errs:?}"
    );

    // Export-without-.git control: verify the direct-manifest fallback when `.git` is absent.
    let synth_export = make_scratch_dir("fsim-export-no-git");
    write_file(
        &synth_export.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\"]\n",
    );
    write_file(
        &synth_export.join("crates/fs-wing/Cargo.toml"),
        "[package]\nname = \"fs-wing\"\nversion = \"0.1.0\"\n",
    );
    let exp_scan = validate_aero_rows_against_frankensim_pin(&synth_export, &pin, &["fs-wing"])
        .expect("export tree without .git must validate listed members directly");
    assert!(
        exp_scan.source.starts_with("export:"),
        "expected export: source tag when .git is absent, got {}",
        exp_scan.source
    );
    let exp_err = validate_aero_rows_against_frankensim_pin(
        &synth_export,
        &pin,
        &["fs-wing", "fs-missing-export"],
    )
    .expect_err("export tree without .git must reject missing member");
    assert!(
        exp_err.iter().any(|e| e.contains("fs-missing-export")),
        "expected fs-missing-export diagnostic, got: {exp_err:?}"
    );
}

// ============================================================================
// 8. third_target_triple_rejected
// ============================================================================

#[test]
fn third_target_triple_rejected() {
    let root = repo_root();
    let cargo_bytes = fs::read(root.join("Cargo.toml")).expect("read root Cargo.toml");
    let targets = validate_supported_targets_bytes(&cargo_bytes)
        .expect("root Cargo.toml must declare exact two supported target triples");
    assert_eq!(targets.len(), EXPECTED_SUPPORTED_TARGETS.len());

    // Negative control: adding a third target triple must fail.
    let bad_toml = b"\
[workspace]
members = []

[workspace.metadata.frob]
supported_targets = [
    \"x86_64-unknown-linux-gnu\",
    \"aarch64-apple-darwin\",
    \"x86_64-pc-windows-msvc\",
]
";
    let errs = validate_supported_targets_bytes(bad_toml)
        .expect_err("third target triple must be rejected");
    assert!(
        errs.iter().any(|e| e.contains("x86_64-pc-windows-msvc")),
        "expected diagnostic mentioning third target triple, got: {errs:?}"
    );
}

// ============================================================================
// 9. cfg_windows_block_rejected
// ============================================================================

#[test]
fn cfg_windows_block_rejected() {
    let root = repo_root();
    let live_hits = scan_windows_cfg(&root).expect("scan real workspace for cfg(windows)");
    assert!(
        live_hits.is_empty(),
        "real workspace must contain zero cfg(windows) blocks or target_os = \"windows\" attributes, found: {live_hits:?}"
    );

    // Negative control 1: Rust #[cfg(windows)] and #[cfg(target_os = "windows")] in a scratch tree.
    let scratch = make_scratch_dir("cfg-windows");
    write_file(
        &scratch.join("crates/demo/src/lib.rs"),
        "#[cfg(windows)]\npub fn win_only() {}\n\n#[cfg(target_os = \"windows\")]\npub fn win_os() {}\n",
    );
    write_file(
        &scratch.join("crates/demo/Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.0.1\"\n\n[target.'cfg(windows)'.dependencies]\nwinapi = \"0.3\"\n",
    );
    let hits = scan_windows_cfg(&scratch).expect("scan scratch tree");
    assert_eq!(
        hits.len(),
        3,
        "expected 2 Rust cfg(windows) hits + 1 Cargo.toml target hit, got: {hits:?}"
    );

    // String-literal quote of cfg(windows) does not false-positive.
    let mut benign = Vec::new();
    scan_rust_source_for_windows(
        "fn t() { let s = \"#[cfg(windows)]\"; let r = r#\"#[cfg(target_os = \"windows\")]\"#; }\n",
        "crates/demo/tests/lit.rs",
        &mut benign,
    );
    assert!(
        benign.is_empty(),
        "string literals quoting cfg(windows) must not false-positive: {benign:?}"
    );
}

// ============================================================================
// 10 & 11. admitted_feature_missing_after_due_fails & admitted_feature_of_tier_s_fails
// ============================================================================

#[test]
fn admitted_feature_missing_after_due_fails() {
    let root = repo_root();
    let reg = NongoalRegister::load_from_path(&root.join(NONGOALS_REGISTRY_PATH))
        .expect("load registries/nongoals.toml");

    // Before due milestone (M0), admitted M4/M6/M8 features are not yet required on disk.
    let active = detect_active_milestone(&root).expect("detect active milestone");
    validate_admitted_features(&reg, &root, &active)
        .expect("real workspace must pass admitted-feature check at active milestone");

    // Synthetic workspace at M8 whose `frob-foundry/contract.toml` lacks `moonshot-firmware-export`.
    let synth = make_scratch_dir("admitted-missing");
    write_file(
        &synth.join("crates/frob-foundry/contract.toml"),
        "[crate]\nname = \"frob-foundry\"\n\n[features]\n",
    );
    let errs = validate_admitted_features(&reg, &synth, "M8")
        .expect_err("missing NONGOAL-04 moonshot-firmware-export at M8 must fail");
    assert!(
        errs.iter()
            .any(|e| e.contains("NONGOAL-04") && e.contains("moonshot-firmware-export")),
        "expected NONGOAL-04 missing-feature diagnostic, got: {errs:?}"
    );
}

#[test]
fn admitted_feature_of_tier_s_fails() {
    let root = repo_root();
    let reg = NongoalRegister::load_from_path(&root.join(NONGOALS_REGISTRY_PATH))
        .expect("load registries/nongoals.toml");

    let synth = make_scratch_dir("admitted-tier-s");
    write_file(
        &synth.join("crates/frob-foundry/contract.toml"),
        "[crate]\nname = \"frob-foundry\"\n\n[features]\nmoonshot-firmware-export = { tier = \"S\", kill = \"KILL-FW\" }\n",
    );
    let errs = validate_admitted_features(&reg, &synth, "M8")
        .expect_err("NONGOAL-04 admitted feature declared as tier S must fail");
    assert!(
        errs.iter().any(|e| {
            e.contains("NONGOAL-04")
                && e.contains("moonshot-firmware-export")
                && e.contains("tier `S`")
        }),
        "expected tier S rejection diagnostic for moonshot-firmware-export, got: {errs:?}"
    );
}

// ============================================================================
// 12. binding_exports_only_env_api
// ============================================================================

#[test]
fn binding_exports_only_env_api() {
    let root = repo_root();
    let bindings = root.join("bindings/frob-gymnasium");
    let syms = validate_binding_exports(&bindings)
        .expect("real bindings/frob-gymnasium must export only environment API symbols");
    assert!(
        syms.iter().any(|s| s == "reset") && syms.iter().any(|s| s == "step"),
        "expected reset and step in binding symbols, got: {syms:?}"
    );

    // Negative control: a scratch copy planting `def design_edit():` must fail.
    let scratch = make_scratch_dir("binding-plant");
    let orig = fs::read_to_string(bindings.join("frob_gymnasium_ref.py"))
        .expect("read frob_gymnasium_ref.py");
    write_file(
        &scratch.join("frob_gymnasium_ref.py"),
        &format!("{orig}\n\ndef design_edit(design_id: str) -> None:\n    return None\n"),
    );
    let errs = validate_binding_exports(&scratch)
        .expect_err("planted design_edit export in bindings/frob-gymnasium must fail");
    assert!(
        errs.iter().any(|e| e.contains("design_edit")),
        "expected design_edit rejection, got: {errs:?}"
    );
}

// ============================================================================
// 13. delegated_guard_missing_after_due_fails
// ============================================================================

#[test]
fn delegated_guard_missing_after_due_fails() {
    let root = repo_root();
    let reg = NongoalRegister::load_from_path(&root.join(NONGOALS_REGISTRY_PATH))
        .expect("load registries/nongoals.toml");
    let active = detect_active_milestone(&root).expect("detect active milestone");
    let checked = validate_delegated_guards(&reg, &root, &active)
        .expect("all guards due at active milestone must exist by exact name");
    assert!(
        checked >= 8,
        "expected at least 8 due guard test locators at {active}, found {checked}"
    );

    // Negative control: at M1, NONGOAL-07's delegated guard test missing in a scratch tree fails.
    let synth = make_scratch_dir("delegated-missing");
    let errs = validate_delegated_guards(&reg, &synth, "M1")
        .expect_err("missing delegated guard tests at M1 must fail");
    assert!(
        errs.iter()
            .any(|e| e.contains("NONGOAL-07") && e.contains("in_hand_task_class_refused")),
        "expected NONGOAL-07 missing delegated test diagnostic, got: {errs:?}"
    );
    assert!(
        errs.iter()
            .any(|e| e.contains("NONGOAL-08") && e.contains("unknown_kind_rejects")),
        "expected NONGOAL-08 missing delegated test diagnostic, got: {errs:?}"
    );
}

// ============================================================================
// 14. scope_doc_matches_committed_file (AC5)
// ============================================================================

#[test]
fn scope_doc_matches_committed_file() {
    let root = repo_root();
    let reg = NongoalRegister::load_from_path(&root.join(NONGOALS_REGISTRY_PATH))
        .expect("load registries/nongoals.toml");
    let rendered = render_scope_markdown(&reg);
    assert!(
        rendered.starts_with(SCOPE_DOC_MARKER),
        "rendered docs/SCOPE.md must begin with SCOPE_DOC_MARKER"
    );
    let committed =
        fs::read_to_string(root.join(SCOPE_DOC_PATH)).expect("docs/SCOPE.md must be committed");
    assert_eq!(
        committed, rendered,
        "docs/SCOPE.md differs from fresh rendering of registries/nongoals.toml"
    );
    for idx in 1..=EXPECTED_NONGOAL_COUNT {
        let id = format!("NONGOAL-{idx:02}");
        assert!(committed.contains(&id), "docs/SCOPE.md missing record {id}");
    }
}

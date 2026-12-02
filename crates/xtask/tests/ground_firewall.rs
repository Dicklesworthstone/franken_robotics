#![deny(unsafe_code)]

//! Unit and integration tests for `N30a-01` (`frob-ground` crate skeleton,
//! ten ADRs, `INV-GROUND-07` file-in/file-out dependency and source firewall,
//! and `GroundResult<T>` compile-fail proof).
//!
//! Covers every test named in `N30a-01`'s test plan:
//! - `clean_graph_passes`
//! - `serial_crate_behind_feature_fails`
//! - `std_net_use_fails`
//! - `process_spawn_fails`
//!
//! Also runs real-`rustc` compile-fail verification of
//! `crates/frob-ground/tests/compile_fail/no_constructor_takes_a_class.rs`
//! (with positive control).
//!
//! Never deletes files or directories (COMMON.md 9b).

use std::cmp::Reverse;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use frob_core::id::hash_blob;
use xtask::check_contracts;
use xtask::check_deps::{
    self, GROUND_FIREWALL_RULES, GROUND_IO_DENY_REL, OWNED_RULES, RULE_GROUND_IO_CRATE,
    RULE_GROUND_IO_SOURCE, load_ground_io_deny_list, parse_ground_io_deny_list_bytes,
};
use xtask::check_layers;
use xtask::metadata::WorkspaceRoot;
use xtask::report::FactValue;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn scratch_dir(tag: &str) -> PathBuf {
    static CTR: AtomicU64 = AtomicU64::new(0);
    let n = CTR.fetch_add(1, Ordering::Relaxed);
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join("frob-AzureCarp")
        .join(format!(
            "ground_firewall_{tag}_{}_{}",
            std::process::id(),
            n
        ));
    fs::create_dir_all(&base).expect("create scratch dir");
    base
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write fixture file");
}

struct GroundSynthEnv {
    base: PathBuf,
    repo: PathBuf,
    reg: PathBuf,
}

impl GroundSynthEnv {
    fn new(label: &str) -> Self {
        let base = scratch_dir(label);
        let repo = base.join("repo");
        let reg = base.join("local-reg");
        fs::create_dir_all(&repo).expect("create repo dir");
        fs::create_dir_all(&reg).expect("create local-reg dir");

        write_file(
            &base.join(".cargo/config.toml"),
            &format!(
                "[source.crates-io]\nreplace-with = \"local-reg\"\n\n[source.local-reg]\ndirectory = \"{}\"\n",
                reg.display()
            ),
        );

        write_file(
            &repo.join("Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n",
        );

        write_file(
            &repo.join("franken-stack.lock"),
            "toolchain = \"nightly-2026-08-31\"\n",
        );

        // Copy the real authoritative denylist from the live repo into the synthetic workspace.
        let real_deny = fs::read(repo_root().join(GROUND_IO_DENY_REL))
            .expect("read live registries/deny/ground-io.toml");
        let dst = repo.join(GROUND_IO_DENY_REL);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).expect("create registries/deny");
        }
        fs::write(&dst, &real_deny).expect("copy ground-io.toml");

        // Minimal Layer 0 frob-core stub.
        write_file(
            &repo.join("crates/frob-core/Cargo.toml"),
            "[package]\nname = \"frob-core\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n[package.metadata.frob]\nlayer = 0\nrank = 1\n",
        );
        write_file(
            &repo.join("crates/frob-core/src/lib.rs"),
            "#![forbid(unsafe_code)]\npub const CORE_STUB: u32 = 1;\n",
        );

        Self { base, repo, reg }
    }

    fn write_ground_crate(&self, extra_manifest_toml: &str, lib_rs: &str) {
        let mut manifest = String::from(
            "[package]\nname = \"frob-ground\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n[package.metadata.frob]\nlayer = 5\nrank = 4\n\n[dependencies]\nfrob-core = { path = \"../frob-core\" }\n",
        );
        if !extra_manifest_toml.is_empty() {
            manifest.push_str(extra_manifest_toml);
            if !manifest.ends_with('\n') {
                manifest.push('\n');
            }
        }
        write_file(&self.repo.join("crates/frob-ground/Cargo.toml"), &manifest);
        write_file(&self.repo.join("crates/frob-ground/src/lib.rs"), lib_rs);
    }

    fn write_ground_file(&self, rel_under_crate: &str, content: &str) {
        write_file(
            &self.repo.join("crates/frob-ground").join(rel_under_crate),
            content,
        );
    }

    fn add_reg_crate(&self, name: &str, version: &str, extra_toml: &str) {
        let dir = self.reg.join(format!("{name}-{version}"));
        let mut manifest = format!(
            "[workspace]\n\n[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2021\"\n"
        );
        if !extra_toml.is_empty() {
            manifest.push('\n');
            manifest.push_str(extra_toml);
            if !manifest.ends_with('\n') {
                manifest.push('\n');
            }
        }
        write_file(&dir.join("Cargo.toml"), &manifest);
        write_file(&dir.join("src/lib.rs"), "// synthetic registry crate\n");
        write_file(&dir.join(".cargo-checksum.json"), "{\"files\":{}}\n");
    }

    fn generate_lockfile(&self) {
        let out = Command::new("cargo")
            .current_dir(&self.repo)
            .args([
                "generate-lockfile",
                "--offline",
                "--config",
                &self.base.join(".cargo/config.toml").display().to_string(),
            ])
            .output()
            .expect("spawn cargo generate-lockfile");
        assert!(
            out.status.success(),
            "cargo generate-lockfile failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn run_check_deps(&self) -> xtask::cli::CheckOutcome {
        let roots = vec![WorkspaceRoot::core(&self.repo)];
        check_deps::check_deps(&self.repo, &roots).expect("run check_deps on synthetic repo")
    }
}

fn fact_int(
    facts: &std::collections::BTreeMap<String, FactValue>,
    section: &str,
    key: &str,
) -> i64 {
    let Some(FactValue::Object(obj)) = facts.get(section) else {
        panic!("missing object fact `{section}` in {facts:?}");
    };
    let Some(FactValue::Int(n)) = obj.get(key) else {
        panic!("missing int fact `{section}.{key}` in {obj:?}");
    };
    *n
}

fn fact_str<'a>(
    facts: &'a std::collections::BTreeMap<String, FactValue>,
    section: &str,
    key: &str,
) -> &'a str {
    let Some(FactValue::Object(obj)) = facts.get(section) else {
        panic!("missing object fact `{section}` in {facts:?}");
    };
    let Some(FactValue::Str(s)) = obj.get(key) else {
        panic!("missing str fact `{section}.{key}` in {obj:?}");
    };
    s.as_str()
}

fn fact_bool(
    facts: &std::collections::BTreeMap<String, FactValue>,
    section: &str,
    key: &str,
) -> bool {
    let Some(FactValue::Object(obj)) = facts.get(section) else {
        panic!("missing object fact `{section}` in {facts:?}");
    };
    let Some(FactValue::Bool(b)) = obj.get(key) else {
        panic!("missing bool fact `{section}.{key}` in {obj:?}");
    };
    *b
}

#[test]
fn clean_graph_passes() {
    let root = repo_root();

    // 1. Both firewall rules are registered in `check_deps::OWNED_RULES`.
    for &rule in GROUND_FIREWALL_RULES {
        assert!(
            OWNED_RULES.contains(&rule),
            "rule `{rule}` must be listed in check_deps::OWNED_RULES"
        );
    }

    // 2. Authoritative denylist parses strictly and has canonical BLAKE3 digest.
    let deny_path = root.join(GROUND_IO_DENY_REL);
    let deny_bytes = fs::read(&deny_path).expect("read registries/deny/ground-io.toml");
    let expected_digest = format!("blake3:{}", hash_blob(&deny_bytes).to_hex());
    let parsed = load_ground_io_deny_list(&deny_path).expect("parse ground-io.toml");
    assert_eq!(parsed.digest, expected_digest);
    assert!(
        parsed
            .entries
            .iter()
            .any(|e| e.crate_pattern == "serialport"),
        "denylist must include serialport"
    );
    assert!(
        parsed
            .entries
            .iter()
            .any(|e| e.crate_pattern == "tokio" && e.feature.as_deref() == Some("net")),
        "denylist must include tokio with feature=net"
    );
    assert!(
        parse_ground_io_deny_list_bytes(b"schema = \"bad/1\"\n", "bad").is_err(),
        "bad schema must be rejected"
    );

    // 3. Live workspace passes check-deps with zero INV-GROUND-07 findings and clean facts.
    let roots = check_deps::discover_workspace_roots(&root);
    let deps_out = check_deps::check_deps(&root, &roots).expect("run live check-deps");
    let ground_findings: Vec<_> = deps_out
        .findings
        .iter()
        .filter(|f| f.rule.starts_with("INV-GROUND-07."))
        .collect();
    assert!(
        ground_findings.is_empty(),
        "live repo must have zero INV-GROUND-07 findings, got: {ground_findings:?}"
    );
    assert!(fact_bool(&deps_out.facts, "ground_firewall", "present"));
    assert_eq!(
        fact_int(&deps_out.facts, "ground_firewall", "denied_crate_count"),
        0
    );
    assert_eq!(
        fact_int(&deps_out.facts, "ground_firewall", "denied_source_count"),
        0
    );
    assert_eq!(
        fact_str(&deps_out.facts, "ground_firewall", "deny_list_digest"),
        expected_digest
    );

    // 4. Live workspace passes check-layers and check-contracts for frob-ground.
    let layers_out = check_layers::check_layers(&root, &roots).expect("run live check-layers");
    let ground_layer_findings: Vec<_> = layers_out
        .findings
        .iter()
        .filter(|f| f.subject.contains("frob-ground") || f.path.contains("frob-ground"))
        .collect();
    assert!(
        ground_layer_findings.is_empty(),
        "frob-ground must have zero check-layers findings: {ground_layer_findings:?}"
    );

    let contracts_out =
        check_contracts::check_contracts(&root, &roots).expect("run live check-contracts");
    let ground_contract_findings: Vec<_> = contracts_out
        .findings
        .iter()
        .filter(|f| f.subject.contains("frob-ground") || f.path.contains("frob-ground"))
        .collect();
    assert!(
        ground_contract_findings.is_empty(),
        "frob-ground must have zero check-contracts findings: {ground_contract_findings:?}"
    );

    // 5. All ten ADRs exist with decision, reason, rejected alternative, and enforcing bead.
    for idx in 1..=10 {
        let adr_id = format!("ADR-GROUND-{idx:02}");
        let adr_path = root.join(format!("docs/adr/{adr_id}.md"));
        let text = fs::read_to_string(&adr_path)
            .unwrap_or_else(|e| panic!("missing ADR `{}`: {e}", adr_path.display()));
        for heading in [
            "## Decision",
            "## Reason",
            "## Alternative excluded",
            "## Enforced by",
        ] {
            assert!(
                text.contains(heading),
                "{adr_id} missing section `{heading}`"
            );
        }
    }
}

#[test]
fn serial_crate_behind_feature_fails() {
    let env = GroundSynthEnv::new("serial_behind_feature");
    env.add_reg_crate("serialport", "4.5.0", "");
    env.write_ground_crate(
        "serialport = { version = \"=4.5.0\", optional = true }\n\n[features]\nbench = [\"dep:serialport\"]\n",
        "#![forbid(unsafe_code)]\npub fn marker() -> u32 { 1 }\n",
    );
    env.generate_lockfile();

    let out = env.run_check_deps();
    let crate_hits: Vec<_> = out
        .findings
        .iter()
        .filter(|f| f.rule == RULE_GROUND_IO_CRATE)
        .collect();
    assert!(
        !crate_hits.is_empty(),
        "expected INV-GROUND-07.io-crate finding for serialport behind [features].bench, got findings: {:?}",
        out.findings
    );
    assert!(
        crate_hits
            .iter()
            .any(|f| f.message.contains("serialport") && f.message.contains("feature=bench")),
        "finding must name both `serialport` and `feature=bench`, got: {crate_hits:?}"
    );
    assert_eq!(
        fact_int(&out.facts, "ground_firewall", "denied_crate_count"),
        1
    );

    // Also verify feature-gated crate denial (`tokio` with feature `net`).
    let env_tokio = GroundSynthEnv::new("tokio_net_feature");
    env_tokio.add_reg_crate("tokio", "1.40.0", "[features]\nnet = []\n");
    env_tokio.write_ground_crate(
        "tokio = { version = \"=1.40.0\", optional = true, features = [\"net\"] }\n\n[features]\nbench-net = [\"dep:tokio\"]\n",
        "#![forbid(unsafe_code)]\npub fn marker() -> u32 { 1 }\n",
    );
    env_tokio.generate_lockfile();

    let out_tokio = env_tokio.run_check_deps();
    assert!(
        out_tokio.findings.iter().any(|f| {
            f.rule == RULE_GROUND_IO_CRATE
                && f.message.contains("tokio")
                && f.message.contains("net")
        }),
        "expected INV-GROUND-07.io-crate for tokio[feature=net], got: {:?}",
        out_tokio.findings
    );
}

#[test]
fn std_net_use_fails() {
    let env = GroundSynthEnv::new("std_net_use");
    env.write_ground_crate(
        "",
        "\
#![forbid(unsafe_code)]
// Comments mentioning std::net::TcpStream and strings like \"std::net::TcpStream\" must not trigger.
pub const DOC_NOTE: &str = \"std::net::TcpStream is forbidden\";
",
    );
    // Planted mutant: std::net::TcpStream inside a test helper compiled into frob-ground.
    env.write_ground_file(
        "tests/bench_helper.rs",
        "\
// Synthetic negative control for INV-GROUND-07.io-source.
#[test]
fn helper_opens_socket() {
    let _ = std::net::TcpStream::connect(\"127.0.0.1:9\");
}
",
    );
    env.generate_lockfile();

    let out = env.run_check_deps();
    let src_hits: Vec<_> = out
        .findings
        .iter()
        .filter(|f| f.rule == RULE_GROUND_IO_SOURCE)
        .collect();
    assert_eq!(
        src_hits.len(),
        1,
        "expected exactly 1 INV-GROUND-07.io-source finding (comment/string in lib.rs must not false-positive), got: {src_hits:?}"
    );
    assert_eq!(src_hits[0].path, "crates/frob-ground/tests/bench_helper.rs");
    assert_eq!(src_hits[0].line, Some(4));
    assert!(
        src_hits[0].message.contains("std::net"),
        "expected std::net in message: {}",
        src_hits[0].message
    );
    assert_eq!(
        fact_int(&out.facts, "ground_firewall", "denied_source_count"),
        1
    );

    // Also verify `std::os::unix::net` is caught with exact file and line.
    let env_unix = GroundSynthEnv::new("std_os_unix_net");
    env_unix.write_ground_crate(
        "",
        "#![forbid(unsafe_code)]\nuse std::os::unix::net::UnixStream;\npub fn _u() { let _ = UnixStream::connect(\"/tmp/none\"); }\n",
    );
    env_unix.generate_lockfile();
    let out_unix = env_unix.run_check_deps();
    assert!(
        out_unix.findings.iter().any(|f| {
            f.rule == RULE_GROUND_IO_SOURCE
                && f.path == "crates/frob-ground/src/lib.rs"
                && f.line == Some(2)
                && f.message.contains("std::os::unix::net")
        }),
        "expected INV-GROUND-07.io-source for std::os::unix::net at line 2, got: {:?}",
        out_unix.findings
    );
}

#[test]
fn process_spawn_fails() {
    let env = GroundSynthEnv::new("process_spawn");
    env.write_ground_crate("", "#![forbid(unsafe_code)]\npub mod helper;\n");
    env.write_ground_file(
        "src/helper.rs",
        "\
pub fn run_probe() {
    let _ = std::process::Command::new(\"uname\").status();
}
",
    );
    env.generate_lockfile();

    let out = env.run_check_deps();
    let src_hits: Vec<_> = out
        .findings
        .iter()
        .filter(|f| f.rule == RULE_GROUND_IO_SOURCE)
        .collect();
    assert_eq!(
        src_hits.len(),
        1,
        "expected exactly 1 INV-GROUND-07.io-source finding, got: {src_hits:?}"
    );
    assert_eq!(src_hits[0].path, "crates/frob-ground/src/helper.rs");
    assert_eq!(src_hits[0].line, Some(2));
    assert!(
        src_hits[0].message.contains("std::process::Command"),
        "expected std::process::Command in message: {}",
        src_hits[0].message
    );
    assert_eq!(
        fact_int(&out.facts, "ground_firewall", "denied_source_count"),
        1
    );
}

// ============================================================================
// Real-rustc compile-fail proof for `GroundResult<T>` (`no_constructor_takes_a_class`)
// ============================================================================

fn collect_artifact_dep_dirs(exe_dir: &Path) -> (PathBuf, Vec<PathBuf>) {
    let mut profile_dir = exe_dir.to_path_buf();
    for anc in exe_dir.ancestors() {
        let name = anc.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name == "deps" || name == "build" {
            if let Some(parent) = anc.parent() {
                profile_dir = parent.to_path_buf();
            }
            break;
        }
    }

    let mut dep_dirs: Vec<PathBuf> = Vec::new();
    let mut push_if_has_artifacts = |dir: PathBuf| {
        if let Ok(rd) = fs::read_dir(&dir) {
            let has_lib = rd.flatten().any(|e| {
                let p = e.path();
                matches!(
                    p.extension().and_then(|s| s.to_str()),
                    Some("rlib" | "rmeta" | "so" | "dylib")
                )
            });
            if has_lib {
                dep_dirs.push(dir);
            }
        }
    };

    push_if_has_artifacts(exe_dir.to_path_buf());
    push_if_has_artifacts(profile_dir.clone());
    push_if_has_artifacts(profile_dir.join("deps"));

    let build_root = profile_dir.join("build");
    if build_root.is_dir()
        && let Ok(entries) = fs::read_dir(&build_root)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let direct_out = path.join("out");
            if direct_out.is_dir() {
                push_if_has_artifacts(direct_out);
            }
            if let Ok(units) = fs::read_dir(&path) {
                for unit in units.flatten() {
                    let unit_path = unit.path();
                    if !unit_path.is_dir() {
                        continue;
                    }
                    let out_dir = unit_path.join("out");
                    if out_dir.is_dir() {
                        push_if_has_artifacts(out_dir);
                    }
                    push_if_has_artifacts(unit_path);
                }
            }
        }
    }

    dep_dirs.sort();
    dep_dirs.dedup();
    (profile_dir, dep_dirs)
}

fn collect_crate_candidates(dep_dirs: &[PathBuf], crate_ident: &str) -> Vec<PathBuf> {
    let prefix = format!("lib{crate_ident}-");
    let exact_rmeta = format!("lib{crate_ident}.rmeta");
    let exact_rlib = format!("lib{crate_ident}.rlib");
    let mut rmeta: Vec<PathBuf> = Vec::new();
    let mut rlib: Vec<PathBuf> = Vec::new();

    for dir in dep_dirs {
        if let Ok(rd) = fs::read_dir(dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if (fname.starts_with(&prefix) || fname == exact_rmeta) && fname.ends_with(".rmeta")
                {
                    rmeta.push(p);
                } else if (fname.starts_with(&prefix) || fname == exact_rlib)
                    && fname.ends_with(".rlib")
                {
                    rlib.push(p);
                }
            }
        }
    }

    let sort_newest = |list: &mut Vec<PathBuf>| {
        list.sort_by(|a, b| {
            let ma = fs::metadata(a).and_then(|m| m.modified()).ok();
            let mb = fs::metadata(b).and_then(|m| m.modified()).ok();
            Reverse(ma.unwrap_or(SystemTime::UNIX_EPOCH))
                .cmp(&Reverse(mb.unwrap_or(SystemTime::UNIX_EPOCH)))
                .then_with(|| a.cmp(b))
        });
        list.dedup();
    };
    sort_newest(&mut rmeta);
    sort_newest(&mut rlib);
    rmeta.extend(rlib);
    rmeta
}

#[test]
fn no_constructor_takes_a_class_compile_fail() {
    let root = repo_root();
    let ground_dir = root.join("crates/frob-ground");
    let exe = env::current_exe().expect("current_exe");
    let exe_dir = exe.parent().expect("exe parent");
    let (profile_dir, dep_dirs) = collect_artifact_dep_dirs(exe_dir);
    let core_cands = collect_crate_candidates(&dep_dirs, "frob_core");
    assert!(
        !core_cands.is_empty(),
        "expected libfrob_core artifact under {}",
        profile_dir.display()
    );

    let out_dir = scratch_dir("compile_fail_ground_result");
    let rustc = env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());

    // Build `frob_ground` metadata against an ABI-compatible `libfrob_core` in dep_dirs.
    let mut matched: Option<(PathBuf, PathBuf)> = None;
    let mut diags = Vec::new();
    for (idx, core_lib) in core_cands.iter().enumerate() {
        let ground_rmeta = out_dir.join(format!("libfrob_ground_{idx}.rmeta"));
        let mut cmd = Command::new(&rustc);
        cmd.current_dir(&ground_dir)
            .args([
                "--edition=2024",
                "--crate-name=frob_ground",
                "--crate-type=lib",
                "--emit=metadata",
            ])
            .arg(format!("--extern=frob_core={}", core_lib.display()));
        for d in &dep_dirs {
            cmd.arg(format!("-Ldependency={}", d.display()));
        }
        let out = cmd
            .arg("-o")
            .arg(&ground_rmeta)
            .arg(ground_dir.join("src/lib.rs"))
            .output()
            .expect("invoke rustc for frob_ground metadata");
        if out.status.success() {
            matched = Some((ground_rmeta, core_lib.clone()));
            break;
        }
        diags.push(String::from_utf8_lossy(&out.stderr).into_owned());
    }

    let (ground_lib, core_lib) = matched.unwrap_or_else(|| {
        panic!("failed to compile frob_ground metadata against libfrob_core: {diags:?}")
    });

    // Positive control: `GroundResult::estimated` compiles cleanly.
    let pos_src = out_dir.join("positive_ground_result.rs");
    write_file(
        &pos_src,
        "\
use frob_core::evidence::EvidenceClass;
use frob_ground::GroundResult;

fn main() {
    let r = GroundResult::estimated(7u32, &[]);
    assert_eq!(r.class(), EvidenceClass::Estimated);
}
",
    );
    let mut pos_cmd = Command::new(&rustc);
    pos_cmd
        .current_dir(&ground_dir)
        .args(["--edition=2024", "--crate-type=bin", "--emit=metadata"])
        .arg(format!("--extern=frob_ground={}", ground_lib.display()))
        .arg(format!("--extern=frob_core={}", core_lib.display()));
    for d in &dep_dirs {
        pos_cmd.arg(format!("-Ldependency={}", d.display()));
    }
    let pos_out = pos_cmd
        .arg("-o")
        .arg(out_dir.join("positive_ground_result.rmeta"))
        .arg(&pos_src)
        .output()
        .expect("invoke rustc positive control");
    assert!(
        pos_out.status.success(),
        "positive control failed to compile:\n{}",
        String::from_utf8_lossy(&pos_out.stderr)
    );

    // Negative control: `no_constructor_takes_a_class.rs` MUST fail to compile.
    let cf_src = ground_dir.join("tests/compile_fail/no_constructor_takes_a_class.rs");
    assert!(
        cf_src.is_file(),
        "compile-fail fixture missing: {}",
        cf_src.display()
    );
    let mut cf_cmd = Command::new(&rustc);
    cf_cmd
        .current_dir(&ground_dir)
        .args(["--edition=2024", "--crate-type=bin", "--emit=metadata"])
        .arg(format!("--extern=frob_ground={}", ground_lib.display()))
        .arg(format!("--extern=frob_core={}", core_lib.display()));
    for d in &dep_dirs {
        cf_cmd.arg(format!("-Ldependency={}", d.display()));
    }
    let cf_out = cf_cmd
        .arg("-o")
        .arg(out_dir.join("no_constructor_takes_a_class.rmeta"))
        .arg(&cf_src)
        .output()
        .expect("invoke rustc compile-fail fixture");
    let stderr = String::from_utf8_lossy(&cf_out.stderr);
    assert!(
        !cf_out.status.success(),
        "no_constructor_takes_a_class.rs unexpectedly compiled!"
    );
    assert!(
        stderr.contains("E0599") || stderr.contains("E0061") || stderr.contains("E0451"),
        "expected rustc constructor/field visibility error (E0599/E0061/E0451), got:\n{stderr}"
    );
}

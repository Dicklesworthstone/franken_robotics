#![deny(unsafe_code)]

//! Unit and integration tests for `N21c-24` (Routes considered and not taken,
//! Spark annex policy, GPU `links` heuristic, and `INV-SPARK-01` deny rules).
//!
//! Covers all six test functions named in `N21c-24`'s test plan plus the
//! negative control (removing `wgpu` from a custom deny list makes its fixture match nothing)
//! and round-4 review note #1 (`core.forbidden-package` on direct and transitive core paths):
//! - `core_denies_gpu_crates`
//! - `core_denies_transitive`
//! - `metal_annex_denies_direct_binding`
//! - `cuda_annex_requires_exact_pin`
//! - `links_heuristic_flags_unknown_gpu_crate`
//! - `routes_registry_complete`
//!
//! Never deletes files or directories (COMMON.md 9b).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_core::json::{Limits, admit};
use frob_core::registry::routes_not_taken::{
    self, ROUTES_NOT_TAKEN_REL, ROUTES_NOT_TAKEN_SCHEMA, RouteNotTaken,
};
use xtask::check_deps::{
    self, OWNED_RULES, RULE_CORE_FORBIDDEN_PACKAGE, RULE_L5_PYTHON_OUTSIDE_BINDINGS,
    RULE_SPARK_ANNEX_FORBIDDEN_PACKAGE, RULE_SPARK_CUDA_PIN_NOT_EXACT, RULE_SPARK_GPU_LINKS,
    RULE_SPARK_METAL_DIRECT_BINDING,
};
use xtask::check_deps_spark::{is_gpu_driver_links, validate_routes_against_policy};
use xtask::check_generated::run_check as run_check_generated;
use xtask::generate::BUILTIN_GENERATORS;
use xtask::generate::routes_not_taken::ROUTES_MD_REL;
use xtask::metadata::WorkspaceRoot;
use xtask::workspaces::{
    FORBIDDEN_CORE_PACKAGES, ForbiddenPackage, match_forbidden_in,
    validate_workspace_table_against_repo,
};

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
    let base = std::env::temp_dir().join(format!(
        "frob_xtask_spark_policy_{tag}_{}_{}",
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

struct SynthEnv {
    base: PathBuf,
    repo: PathBuf,
    reg: PathBuf,
}

impl SynthEnv {
    fn new(label: &str) -> Self {
        let base = scratch_dir(label);
        let repo = base.join("repo");
        let reg = base.join("local-reg");
        fs::create_dir_all(&repo).expect("create repo dir");
        fs::create_dir_all(&reg).expect("create reg dir");
        write_file(
            &base.join(".cargo/config.toml"),
            &format!(
                "[source.crates-io]\nreplace-with = \"local-reg\"\n\n[source.local-reg]\ndirectory = \"{}\"\n",
                reg.display()
            ),
        );
        Self { base, repo, reg }
    }

    fn write_workspace_at(&self, ws_rel: &str, members: &[&str], exclude: &[&str]) {
        let ws_dir = if ws_rel.is_empty() {
            self.repo.clone()
        } else {
            self.repo.join(ws_rel)
        };
        let mem: Vec<String> = members.iter().map(|m| format!("\"{m}\"")).collect();
        let exc: Vec<String> = exclude.iter().map(|e| format!("\"{e}\"")).collect();
        let mut toml = format!(
            "[workspace]\nresolver = \"3\"\nmembers = [{}]\n",
            mem.join(", ")
        );
        if !exc.is_empty() {
            toml.push_str(&format!("exclude = [{}]\n", exc.join(", ")));
        }
        write_file(&ws_dir.join("Cargo.toml"), &toml);
    }

    fn write_crate(&self, rel_dir: &str, name: &str, layer_toml: &str, rank: u8, extra_toml: &str) {
        let dir = self.repo.join(rel_dir);
        let mut manifest =
            format!("[package]\nname = \"{name}\"\nversion = \"0.0.1\"\nedition = \"2024\"\n");
        if !layer_toml.is_empty() {
            manifest.push_str(&format!(
                "\n[package.metadata.frob]\nlayer = {layer_toml}\nrank = {rank}\n"
            ));
        }
        if !extra_toml.is_empty() {
            manifest.push('\n');
            manifest.push_str(extra_toml);
            manifest.push('\n');
        }
        write_file(&dir.join("Cargo.toml"), &manifest);
        write_file(&dir.join("src/lib.rs"), "// synthetic crate\n");
    }

    fn add_reg_crate(&self, name: &str, version: &str, extra_toml: &str) {
        let dir = self.reg.join(format!("{name}-{version}"));
        let mut manifest = format!(
            "[workspace]\n\n[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2021\"\n"
        );
        if !extra_toml.is_empty() {
            manifest.push('\n');
            manifest.push_str(extra_toml);
            manifest.push('\n');
        }
        write_file(&dir.join("Cargo.toml"), &manifest);
        write_file(&dir.join("src/lib.rs"), "// synthetic registry crate\n");
        write_file(&dir.join(".cargo-checksum.json"), "{\"files\":{}}\n");
    }

    fn add_reg_crate_with_links(&self, name: &str, version: &str, links: &str) {
        let dir = self.reg.join(format!("{name}-{version}"));
        let manifest = format!(
            "[workspace]\n\n[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2021\"\nlinks = \"{links}\"\n"
        );
        write_file(&dir.join("Cargo.toml"), &manifest);
        write_file(&dir.join("build.rs"), "fn main() {}\n");
        write_file(&dir.join("src/lib.rs"), "// synthetic links crate\n");
        write_file(&dir.join(".cargo-checksum.json"), "{\"files\":{}}\n");
    }

    fn write_sibling_crate(
        &self,
        rel_from_base: &str,
        name: &str,
        version: &str,
        extra_toml: &str,
    ) {
        let dir = self.base.join(rel_from_base);
        let mut manifest = format!(
            "[workspace]\n\n[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2021\"\n"
        );
        if !extra_toml.is_empty() {
            manifest.push('\n');
            manifest.push_str(extra_toml);
            manifest.push('\n');
        }
        write_file(&dir.join("Cargo.toml"), &manifest);
        write_file(&dir.join("src/lib.rs"), "// synthetic sibling crate\n");
    }

    fn write_stack_lock(&self, foundations_toml: &str) {
        let text = format!("toolchain = \"nightly-2026-08-31\"\n\n{foundations_toml}");
        write_file(&self.repo.join("franken-stack.lock"), &text);
    }

    fn generate_lockfile(&self, ws_dir: &Path) {
        let out = Command::new("cargo")
            .current_dir(ws_dir)
            .args([
                "generate-lockfile",
                "--offline",
                "--manifest-path",
                &ws_dir.join("Cargo.toml").display().to_string(),
            ])
            .output()
            .expect("spawn cargo generate-lockfile");
        assert!(
            out.status.success(),
            "cargo generate-lockfile failed in {}: stdout={}, stderr={}",
            ws_dir.display(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn run_deps(repo: &Path, roots: &[WorkspaceRoot]) -> xtask::cli::CheckOutcome {
    check_deps::check_deps(repo, roots).expect("check_deps should execute without fault")
}

#[test]
fn core_denies_gpu_crates() {
    // Every GPU / Spark route-not-taken / Python crate denied in the core workspace (`INV-SPARK-01`).
    let denied_cases: &[(&str, &str, &str)] = &[
        ("cudarc", "0.19.9", "annex = \"spark-cuda\""),
        ("metal", "0.29.0", "annex = \"spark-metal\""),
        ("objc2-metal", "0.3.0", "annex = \"spark-metal\""),
        ("ft-kernel-metal", "0.1.0", "annex = \"spark-metal\""),
        ("wgpu", "30.0.0", "route = \"ROUTE-SPARK-WGPU\""),
        ("ash", "0.38.0", "route = \"ROUTE-SPARK-WGPU\""),
        ("vulkano", "0.35.0", "route = \"ROUTE-SPARK-WGPU\""),
        ("opencl3", "0.9.5", "route = \"ROUTE-SPARK-WGPU\""),
        ("cubecl", "0.5.0", "route = \"ROUTE-SPARK-RUSTGPU-BURN\""),
        ("burn", "0.17.0", "route = \"ROUTE-SPARK-RUSTGPU-BURN\""),
        ("spirv-std", "0.9.0", "route = \"ROUTE-SPARK-RUSTGPU-BURN\""),
        ("slang-sys", "0.1.0", "route = \"ROUTE-SPARK-SLANG\""),
        ("pyo3", "0.24.0", "annex = \"bindings\""),
    ];

    for &(pkg, ver, expected_why) in denied_cases {
        let env = SynthEnv::new(&format!("core-deny-{pkg}"));
        env.write_workspace_at("", &["crates/*"], &[]);
        env.add_reg_crate(pkg, ver, "");
        env.write_crate(
            "crates/frob-core",
            "frob-core",
            "0",
            1,
            &format!("[dependencies]\n{pkg} = \"={ver}\""),
        );
        env.write_stack_lock("");
        env.generate_lockfile(&env.repo);

        let out = run_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]);
        let forb: Vec<_> = out
            .findings
            .iter()
            .filter(|f| f.rule == RULE_CORE_FORBIDDEN_PACKAGE)
            .collect();
        assert!(
            !forb.is_empty(),
            "core depending on `{pkg}` must trigger `{RULE_CORE_FORBIDDEN_PACKAGE}`, got findings: {:?}",
            out.findings
        );
        assert!(
            forb.iter()
                .any(|f| f.message.contains(pkg) && f.message.contains(expected_why)),
            "finding for `{pkg}` must name `{expected_why}`, got: {forb:?}"
        );
        if pkg == "pyo3" {
            assert!(
                out.findings
                    .iter()
                    .any(|f| f.rule == RULE_L5_PYTHON_OUTSIDE_BINDINGS),
                "core depending on `pyo3` must also fire `{RULE_L5_PYTHON_OUTSIDE_BINDINGS}`"
            );
        }
    }

    // Fifth negative control (N21c-24 test plan): removing `wgpu` from the deny list makes
    // matching `wgpu` pass, proving the deny list entry is what catches `wgpu`.
    assert!(match_forbidden_in(FORBIDDEN_CORE_PACKAGES, "wgpu").is_some());
    let without_wgpu: Vec<ForbiddenPackage> = FORBIDDEN_CORE_PACKAGES
        .iter()
        .copied()
        .filter(|e| e.package != "wgpu" && e.package != "wgpu-*")
        .collect();
    assert!(
        match_forbidden_in(&without_wgpu, "wgpu").is_none(),
        "removing `wgpu` from deny list must stop catching `wgpu` (control verification)"
    );
}

#[test]
fn core_denies_transitive() {
    // Round-4 review note #1: core -> helper -> cudarc (including when a dev-dep is promoted to a
    // normal dependency) MUST fail with `core.forbidden-package` and print the full path.
    let env = SynthEnv::new("core-trans-cudarc");
    env.write_workspace_at("", &["crates/*"], &[]);
    env.add_reg_crate("cudarc", "0.19.9", "");
    env.write_sibling_crate(
        "helper",
        "helper",
        "0.1.0",
        "[dependencies]\ncudarc = \"=0.19.9\"",
    );
    env.write_crate(
        "crates/frob-core",
        "frob-core",
        "0",
        1,
        "[dependencies]\nhelper = { path = \"../../../helper\", default-features = false }",
    );
    env.write_stack_lock(
        "[[foundation]]\n\
         id = \"FD-HELPER\"\n\
         name = \"helper\"\n\
         posture = \"consume-path\"\n\
         path = \"../helper\"\n\
         git_rev = \"0123456789abcdef0123456789abcdef01234567\"\n\
         confined_to = [\"frob-core\"]\n\
         admission_gate = \"INT-HELPER-01\"\n\
         receipt = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n\
         fallback = \"synthetic fallback\"\n",
    );
    env.generate_lockfile(&env.repo);

    let out = run_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]);
    let hits: Vec<_> = out
        .findings
        .iter()
        .filter(|f| f.rule == RULE_CORE_FORBIDDEN_PACKAGE)
        .collect();
    assert_eq!(
        hits.len(),
        1,
        "expected exactly 1 `{RULE_CORE_FORBIDDEN_PACKAGE}` finding on transitive cudarc, got: {:?}",
        out.findings
    );
    assert_eq!(hits[0].subject, "frob-core -> helper -> cudarc");
    assert!(
        hits[0].message.contains("cudarc")
            && hits[0].message.contains("frob-core -> helper -> cudarc")
            && hits[0].message.contains("annex = \"spark-cuda\""),
        "finding must print offending package, dependency path, and justification: {}",
        hits[0].message
    );
}

#[test]
fn metal_annex_denies_direct_binding() {
    // 1. Metal annex depending directly on `metal` -> fails `spark.metal-direct-binding`.
    let env_metal = SynthEnv::new("metal-direct-metal");
    env_metal.write_workspace_at("", &["crates/*"], &["spark"]);
    env_metal.write_crate("crates/frob-core", "frob-core", "0", 1, "");
    env_metal.add_reg_crate("metal", "0.29.0", "");
    env_metal.write_crate(
        "spark/frob-spark-metal",
        "frob-spark-metal",
        "\"annex\"",
        1,
        "[workspace]\n\n[dependencies]\nmetal = \"=0.29.0\"",
    );
    env_metal.write_stack_lock("");
    env_metal.generate_lockfile(&env_metal.repo);
    env_metal.generate_lockfile(&env_metal.repo.join("spark/frob-spark-metal"));

    let metal_root = WorkspaceRoot::annex(
        "spark-metal",
        "spark/frob-spark-metal",
        env_metal.repo.join("spark/frob-spark-metal"),
    );
    let out = run_deps(&env_metal.repo, &[metal_root]);
    assert!(
        out.findings
            .iter()
            .any(|f| f.rule == RULE_SPARK_METAL_DIRECT_BINDING
                && f.message.contains("metal")
                && f.message.contains("ROUTE-SPARK-DIRECT-METAL")),
        "direct `metal` dep in spark-metal must fail `{RULE_SPARK_METAL_DIRECT_BINDING}`, got: {:?}",
        out.findings
    );

    // 2. Metal annex depending on `wgpu` -> fails `spark.annex-forbidden-package` citing ROUTE-SPARK-WGPU.
    let env_wgpu = SynthEnv::new("metal-wgpu");
    env_wgpu.write_workspace_at("", &["crates/*"], &["spark"]);
    env_wgpu.write_crate("crates/frob-core", "frob-core", "0", 1, "");
    env_wgpu.add_reg_crate("wgpu", "30.0.0", "");
    env_wgpu.write_crate(
        "spark/frob-spark-metal",
        "frob-spark-metal",
        "\"annex\"",
        1,
        "[workspace]\n\n[dependencies]\nwgpu = \"=30.0.0\"",
    );
    env_wgpu.write_stack_lock("");
    env_wgpu.generate_lockfile(&env_wgpu.repo);
    env_wgpu.generate_lockfile(&env_wgpu.repo.join("spark/frob-spark-metal"));

    let metal_root_wgpu = WorkspaceRoot::annex(
        "spark-metal",
        "spark/frob-spark-metal",
        env_wgpu.repo.join("spark/frob-spark-metal"),
    );
    let out_wgpu = run_deps(&env_wgpu.repo, &[metal_root_wgpu]);
    assert!(
        out_wgpu
            .findings
            .iter()
            .any(|f| f.rule == RULE_SPARK_ANNEX_FORBIDDEN_PACKAGE
                && f.message.contains("wgpu")
                && f.message.contains("ROUTE-SPARK-WGPU")),
        "`wgpu` in spark-metal must fail `{RULE_SPARK_ANNEX_FORBIDDEN_PACKAGE}`, got: {:?}",
        out_wgpu.findings
    );

    // 3. Clean Metal annex routing exclusively through `ft-kernel-metal` (even if `ft-kernel-metal`
    // internally uses `metal`) passes with zero Spark policy findings!
    let env_ok = SynthEnv::new("metal-gateway-ok");
    env_ok.write_workspace_at("", &["crates/*"], &["spark"]);
    env_ok.write_crate("crates/frob-core", "frob-core", "0", 1, "");
    env_ok.add_reg_crate("metal", "0.29.0", "");
    env_ok.write_sibling_crate(
        "frankentorch/crates/ft-kernel-metal",
        "ft-kernel-metal",
        "0.1.0",
        "[dependencies]\nmetal = \"=0.29.0\"",
    );
    env_ok.write_crate(
        "spark/frob-spark-metal",
        "frob-spark-metal",
        "\"annex\"",
        1,
        "[workspace]\n\n[dependencies]\nft-kernel-metal = { path = \"../../../frankentorch/crates/ft-kernel-metal\", default-features = false }",
    );
    env_ok.write_stack_lock(
        "[[foundation]]\n\
         id = \"FD-FT\"\n\
         name = \"frankentorch\"\n\
         posture = \"consume-path\"\n\
         path = \"../frankentorch\"\n\
         git_rev = \"0123456789abcdef0123456789abcdef01234567\"\n\
         confined_to = [\"spark/frob-spark-metal\"]\n\
         admission_gate = \"INT-FT-01\"\n\
         receipt = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n\
         fallback = \"CPU reference\"\n",
    );
    env_ok.generate_lockfile(&env_ok.repo);
    env_ok.generate_lockfile(&env_ok.repo.join("spark/frob-spark-metal"));

    let metal_root_ok = WorkspaceRoot::annex(
        "spark-metal",
        "spark/frob-spark-metal",
        env_ok.repo.join("spark/frob-spark-metal"),
    );
    let out_ok = run_deps(&env_ok.repo, &[metal_root_ok]);
    assert!(
        out_ok.findings.is_empty(),
        "clean spark-metal using ft-kernel-metal gateway must pass, got: {:?}",
        out_ok.findings
    );
}

#[test]
fn cuda_annex_requires_exact_pin() {
    // 1. Caret `cudarc = "0.19.9"` fails with `spark.cuda-pin-not-exact`.
    let env_caret = SynthEnv::new("cuda-caret");
    env_caret.write_workspace_at("", &["crates/*"], &["spark"]);
    env_caret.write_crate("crates/frob-core", "frob-core", "0", 1, "");
    env_caret.add_reg_crate("cudarc", "0.19.9", "");
    env_caret.write_crate(
        "spark/frob-spark-cuda",
        "frob-spark-cuda",
        "\"annex\"",
        1,
        "[workspace]\n\n[dependencies]\ncudarc = \"0.19.9\"",
    );
    env_caret.write_stack_lock(
        "[[foundation]]\n\
         id = \"FD-CUDA\"\n\
         name = \"cudarc\"\n\
         posture = \"consume\"\n\
         version = \"=0.19.9\"\n\
         confined_to = [\"spark/frob-spark-cuda\"]\n\
         admission_gate = \"INT-CUDA-01\"\n\
         receipt = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n\
         fallback = \"CPU reference\"\n",
    );
    env_caret.generate_lockfile(&env_caret.repo);
    env_caret.generate_lockfile(&env_caret.repo.join("spark/frob-spark-cuda"));

    let cuda_caret_root = WorkspaceRoot::annex(
        "spark-cuda",
        "spark/frob-spark-cuda",
        env_caret.repo.join("spark/frob-spark-cuda"),
    );
    let out_caret = run_deps(&env_caret.repo, &[cuda_caret_root]);
    assert!(
        out_caret
            .findings
            .iter()
            .any(|f| f.rule == RULE_SPARK_CUDA_PIN_NOT_EXACT && f.message.contains("=0.19.9")),
        "caret cudarc must fail `{RULE_SPARK_CUDA_PIN_NOT_EXACT}`, got: {:?}",
        out_caret.findings
    );

    // 2. Exact pin `cudarc = "=0.19.9"` passes cleanly!
    let env_exact = SynthEnv::new("cuda-exact");
    env_exact.write_workspace_at("", &["crates/*"], &["spark"]);
    env_exact.write_crate("crates/frob-core", "frob-core", "0", 1, "");
    env_exact.add_reg_crate("cudarc", "0.19.9", "");
    env_exact.write_crate(
        "spark/frob-spark-cuda",
        "frob-spark-cuda",
        "\"annex\"",
        1,
        "[workspace]\n\n[dependencies]\ncudarc = { version = \"=0.19.9\", default-features = false }",
    );
    env_exact.write_stack_lock(
        "[[foundation]]\n\
         id = \"FD-CUDA\"\n\
         name = \"cudarc\"\n\
         posture = \"consume\"\n\
         version = \"=0.19.9\"\n\
         confined_to = [\"spark/frob-spark-cuda\"]\n\
         admission_gate = \"INT-CUDA-01\"\n\
         receipt = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n\
         fallback = \"CPU reference\"\n",
    );
    env_exact.generate_lockfile(&env_exact.repo);
    env_exact.generate_lockfile(&env_exact.repo.join("spark/frob-spark-cuda"));

    let cuda_exact_root = WorkspaceRoot::annex(
        "spark-cuda",
        "spark/frob-spark-cuda",
        env_exact.repo.join("spark/frob-spark-cuda"),
    );
    let out_exact = run_deps(&env_exact.repo, &[cuda_exact_root]);
    assert!(
        out_exact.findings.is_empty(),
        "exact cudarc = \"=0.19.9\" in spark-cuda must pass, got: {:?}",
        out_exact.findings
    );
}

#[test]
fn links_heuristic_flags_unknown_gpu_crate() {
    // Direct unit check on the `links` classifier: catches GPU driver names, ignores non-GPU libs.
    assert!(is_gpu_driver_links("cuda"));
    assert!(is_gpu_driver_links("libcuda"));
    assert!(is_gpu_driver_links("vulkan-1"));
    assert!(is_gpu_driver_links("nvrtc"));
    assert!(is_gpu_driver_links("metal"));
    assert!(is_gpu_driver_links("OpenCL"));
    assert!(is_gpu_driver_links("d3d12"));
    assert!(!is_gpu_driver_links("zlib"));
    assert!(!is_gpu_driver_links("glib-2.0"));
    assert!(!is_gpu_driver_links("sqlite3"));

    // Renamed/forked GPU crate not on the name deny list, pulled transitively into core:
    // core -> neutral-helper -> mystery-accel (links = "cuda") -> MUST fire `spark.gpu-links`!
    let env = SynthEnv::new("links-unknown-gpu");
    env.write_workspace_at("", &["crates/*"], &[]);
    env.add_reg_crate_with_links("mystery-accel", "0.1.0", "cuda");
    env.write_sibling_crate(
        "neutral-helper",
        "neutral-helper",
        "0.1.0",
        "[dependencies]\nmystery-accel = \"=0.1.0\"",
    );
    env.write_crate(
        "crates/frob-core",
        "frob-core",
        "0",
        1,
        "[dependencies]\nneutral-helper = { path = \"../../../neutral-helper\", default-features = false }",
    );
    env.write_stack_lock(
        "[[foundation]]\n\
         id = \"FD-HELPER\"\n\
         name = \"neutral-helper\"\n\
         posture = \"consume-path\"\n\
         path = \"../neutral-helper\"\n\
         git_rev = \"0123456789abcdef0123456789abcdef01234567\"\n\
         confined_to = [\"frob-core\"]\n\
         admission_gate = \"INT-HELPER-01\"\n\
         receipt = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n\
         fallback = \"synthetic fallback\"\n",
    );
    env.generate_lockfile(&env.repo);

    let out = run_deps(&env.repo, &[WorkspaceRoot::core(&env.repo)]);
    assert!(
        out.findings.iter().any(|f| f.rule == RULE_SPARK_GPU_LINKS
            && f.subject == "frob-core -> neutral-helper -> mystery-accel"
            && f.message.contains("links = \"cuda\"")),
        "unknown crate declaring `links = \"cuda\"` must fire `{RULE_SPARK_GPU_LINKS}`, got: {:?}",
        out.findings
    );
}

#[test]
fn routes_registry_complete() {
    let root = repo_root();

    // 1. Registry parses strictly with exact schema and 8 routes, each carrying reason & revisit_when.
    let reg = routes_not_taken::load(&root.join(ROUTES_NOT_TAKEN_REL))
        .expect("registries/routes_not_taken.toml must load");
    assert_eq!(reg.schema, ROUTES_NOT_TAKEN_SCHEMA);
    assert_eq!(
        reg.routes.len(),
        8,
        "routes_not_taken.toml must hold all 8 researched Spark routes"
    );
    for row in &reg.routes {
        assert!(!row.reason.trim().is_empty(), "{} missing reason", row.id);
        assert!(
            !row.revisit_when.trim().is_empty(),
            "{} missing revisit_when",
            row.id
        );
        assert!(
            !row.enforced_by.trim().is_empty(),
            "{} missing enforced_by",
            row.id
        );
    }

    // 2. JSON Schema parses cleanly.
    let schema_bytes = fs::read(root.join("schemas/registries/routes_not_taken.schema.json"))
        .expect("read routes_not_taken.schema.json");
    admit(&schema_bytes, &Limits::default()).expect("valid JSON Schema");

    // 3. Cross-check against N34p4-02's single FORBIDDEN_CORE_PACKAGES list and check_deps::OWNED_RULES.
    validate_workspace_table_against_repo(&root)
        .expect("workspace table must validate against registries/routes_not_taken.toml");
    validate_routes_against_policy(&reg, FORBIDDEN_CORE_PACKAGES, OWNED_RULES)
        .expect("routes_not_taken.toml must match FORBIDDEN_CORE_PACKAGES and OWNED_RULES");

    // 4. Negative controls (AC4):
    //    (a) An added FORBIDDEN_CORE_PACKAGES entry naming a route absent from routes_not_taken.toml fails.
    let mut bad_forb = FORBIDDEN_CORE_PACKAGES.to_vec();
    bad_forb.push(ForbiddenPackage::route(
        "phantom-gpu",
        "ROUTE-SPARK-PHANTOM",
    ));
    let errs_a = validate_routes_against_policy(&reg, &bad_forb, OWNED_RULES)
        .expect_err("dangling route entry must fail");
    assert!(errs_a.iter().any(|e| e.contains("ROUTE-SPARK-PHANTOM")));

    //    (b) A route row marked enforced by `core.forbidden-package` with NO entry in FORBIDDEN_CORE_PACKAGES fails.
    let mut bad_reg = reg.clone();
    bad_reg.routes.push(RouteNotTaken {
        id: "ROUTE-SPARK-UNWIRED".to_owned(),
        route: "Unwired test route".to_owned(),
        state_as_of: "Test".to_owned(),
        decision: "Not taken".to_owned(),
        reason: "Test reason".to_owned(),
        revisit_when: "Never".to_owned(),
        enforced_by: "core.forbidden-package".to_owned(),
    });
    let errs_b = validate_routes_against_policy(&bad_reg, FORBIDDEN_CORE_PACKAGES, OWNED_RULES)
        .expect_err("enforced route row with no deny-list entry must fail");
    assert!(errs_b.iter().any(|e| e.contains("ROUTE-SPARK-UNWIRED")));

    //    (c) A route row naming an unknown rule in `enforced_by` fails.
    let mut bad_rule_reg = reg.clone();
    bad_rule_reg.routes[0].enforced_by = "spark.nonexistent-rule".to_owned();
    let errs_c =
        validate_routes_against_policy(&bad_rule_reg, FORBIDDEN_CORE_PACKAGES, OWNED_RULES)
            .expect_err("unknown enforced_by rule must fail");
    assert!(errs_c.iter().any(|e| e.contains("spark.nonexistent-rule")));

    // 5. Generated ADR `docs/adr/spark-routes-not-taken.md` is current under check-generated AND linked from README.md.
    let row = BUILTIN_GENERATORS
        .iter()
        .find(|r| r.name == "spark-routes-not-taken")
        .expect("BUILTIN_GENERATORS must contain `spark-routes-not-taken`");
    let gen_out = run_check_generated(&root, std::slice::from_ref(row), false)
        .expect("check-generated spark-routes-not-taken");
    assert!(
        gen_out.findings.is_empty(),
        "docs/adr/spark-routes-not-taken.md must be current, got: {:?}",
        gen_out.findings
    );

    let readme = fs::read_to_string(root.join("README.md")).expect("read README.md");
    assert!(
        readme.contains(ROUTES_MD_REL),
        "README.md honest-status section must link `{ROUTES_MD_REL}`"
    );
}

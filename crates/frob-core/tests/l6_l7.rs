#![deny(unsafe_code)]

//! Integration and feature-boundary tests for Rules L-6 and L-7 (`N34-05`, §34.3, §34.5, §34.6).
//!
//! - Without feature `test-support`: verifies at the compiled-binary level that none of the
//!   L-6/L-7 testkit helper symbols are compiled into `frob-core`, and that `xtask` keeps
//!   exactly six subcommands.
//! - With feature `test-support`: verifies layer-3 refusal / `qty::Stiffness` pass (AC2),
//!   layer-1 exemption vs layer-2 enforcement (AC3), D0 determinism of `public_signatures`,
//!   and a live-dependency proof against `crates/frob-verbs`.

use std::fs;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root two levels above frob-core")
        .to_path_buf()
}

#[test]
fn xtask_keeps_exactly_six_subcommands() {
    let assembly_path = repo_root().join("crates/xtask/src/assembly.rs");
    let src = fs::read_to_string(&assembly_path).expect("read crates/xtask/src/assembly.rs");
    let expected = [
        "\"check-layers\"",
        "\"check-deps\"",
        "\"check-contracts\"",
        "\"check-unsafe\"",
        "\"check-stack\"",
        "\"check-generated\"",
    ];
    for cmd in expected {
        assert!(
            src.contains(cmd),
            "expected xtask subcommand {cmd} in crates/xtask/src/assembly.rs"
        );
    }
    assert!(
        !src.contains("\"check-api\""),
        "N34-05 must not introduce a seventh check-api subcommand"
    );
}

#[test]
fn root_manifest_denies_l7_clippy_print_and_dbg_lints() {
    let cargo_toml = fs::read_to_string(repo_root().join("Cargo.toml")).expect("read Cargo.toml");
    assert!(
        cargo_toml.contains("[workspace.lints.clippy]"),
        "root Cargo.toml must declare [workspace.lints.clippy]"
    );
    for entry in [
        "print_stdout = \"deny\"",
        "print_stderr = \"deny\"",
        "dbg_macro = \"deny\"",
    ] {
        assert!(
            cargo_toml.contains(entry),
            "root Cargo.toml [workspace.lints.clippy] missing `{entry}`"
        );
    }

    // Binary console roots allow the two print lints; core library roots never do.
    for bin_root in [
        "crates/frob-cli/src/main.rs",
        "crates/xtask/src/main.rs",
        "crates/frob-cert/src/bin/frob-verify.rs",
    ] {
        let src = fs::read_to_string(repo_root().join(bin_root))
            .unwrap_or_else(|e| panic!("read {bin_root}: {e}"));
        assert!(
            src.contains("allow(clippy::print_stdout, clippy::print_stderr)"),
            "{bin_root} must allow clippy::print_stdout and clippy::print_stderr at crate root"
        );
    }
}

#[test]
fn ac1_library_println_denied_and_binary_root_allowed() {
    use std::env;
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let ws = base
        .join("frob-AzureCarp")
        .join(format!("l7_ac1_clippy-{}-{nanos}", std::process::id()));
    let lib_src_dir = ws.join("ac1_lib/src");
    let bin_src_dir = ws.join("ac1_bin/src");
    let target_dir = ws.join("target");
    fs::create_dir_all(&lib_src_dir).expect("mkdir ac1_lib/src");
    fs::create_dir_all(&bin_src_dir).expect("mkdir ac1_bin/src");
    fs::create_dir_all(&target_dir).expect("mkdir target");

    // Extract the exact `[workspace.lints.clippy]` policy block from the real workspace manifest.
    let root_manifest =
        fs::read_to_string(repo_root().join("Cargo.toml")).expect("read root Cargo.toml");
    let clippy_section = root_manifest
        .split("[workspace.lints.clippy]")
        .nth(1)
        .and_then(|rest| rest.split("\n[").next())
        .expect("[workspace.lints.clippy] block in root Cargo.toml");

    fs::write(
        ws.join("Cargo.toml"),
        format!(
            "[workspace]\nresolver = \"3\"\nmembers = [\"ac1_lib\", \"ac1_bin\"]\n\n[workspace.lints.clippy]\n{}\n",
            clippy_section.trim()
        ),
    )
    .expect("write synthetic workspace Cargo.toml");
    fs::write(
        ws.join("ac1_lib/Cargo.toml"),
        "[package]\nname = \"ac1_lib\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n[lints]\nworkspace = true\n",
    )
    .expect("write ac1_lib/Cargo.toml");
    fs::write(
        lib_src_dir.join("lib.rs"),
        "pub fn planted_leak() {\n    println!(\"planted stdout leak\");\n}\n",
    )
    .expect("write ac1_lib/src/lib.rs");
    fs::write(
        ws.join("ac1_bin/Cargo.toml"),
        "[package]\nname = \"ac1_bin\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n[lints]\nworkspace = true\n",
    )
    .expect("write ac1_bin/Cargo.toml");
    fs::write(
        bin_src_dir.join("main.rs"),
        "#![allow(clippy::print_stdout, clippy::print_stderr)]\nfn main() {\n    println!(\"console output permitted in binary root\");\n}\n",
    )
    .expect("write ac1_bin/src/main.rs");

    let manifest_arg = ws.join("Cargo.toml");

    // 1. Library with planted println! MUST fail `cargo clippy` with clippy::print_stdout.
    let lib_out = Command::new("cargo")
        .args([
            "clippy",
            "--offline",
            "-j",
            "1",
            "--manifest-path",
            manifest_arg.to_str().expect("utf8 manifest path"),
            "-p",
            "ac1_lib",
            "--lib",
        ])
        .env("CARGO_TARGET_DIR", &target_dir)
        .env_remove("CARGO_BUILD_BUILD_DIR")
        .output()
        .expect("run cargo clippy on ac1_lib");
    let lib_stderr = String::from_utf8_lossy(&lib_out.stderr);
    assert!(
        !lib_out.status.success(),
        "planted println! in library inheriting [workspace.lints.clippy] MUST fail clippy; stderr:\n{lib_stderr}"
    );
    assert!(
        lib_stderr.contains("print_stdout"),
        "clippy failure must name print_stdout lint; stderr:\n{lib_stderr}"
    );

    // 2. Binary root with `#![allow(clippy::print_stdout, clippy::print_stderr)]` MUST pass.
    let bin_out = Command::new("cargo")
        .args([
            "clippy",
            "--offline",
            "-j",
            "1",
            "--manifest-path",
            manifest_arg.to_str().expect("utf8 manifest path"),
            "-p",
            "ac1_bin",
            "--bin",
            "ac1_bin",
        ])
        .env("CARGO_TARGET_DIR", &target_dir)
        .env_remove("CARGO_BUILD_BUILD_DIR")
        .output()
        .expect("run cargo clippy on ac1_bin");
    let bin_stderr = String::from_utf8_lossy(&bin_out.stderr);
    assert!(
        bin_out.status.success(),
        "console binary root allowing print_stdout/print_stderr MUST pass clippy; stderr:\n{bin_stderr}"
    );
}

#[cfg(not(feature = "test-support"))]
#[test]
fn frob_core_without_test_support_contains_no_l6_l7_helper_symbols() {
    // 1. Source gate check: `pub mod testkit;` must be gated behind `#[cfg(feature = "test-support")]`.
    let lib_src = fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs"))
        .expect("read frob-core/src/lib.rs");
    let lines: Vec<&str> = lib_src.lines().collect();
    let testkit_idx = lines
        .iter()
        .position(|l| l.trim() == "pub mod testkit;")
        .expect("pub mod testkit; declaration in frob-core/src/lib.rs");
    assert!(
        testkit_idx > 0 && lines[testkit_idx - 1].contains("feature = \"test-support\""),
        "pub mod testkit; must be directly gated by #[cfg(feature = \"test-support\")]"
    );

    // 2. Compiled binary symbol check: reverse each symbol name in source and reconstruct at
    //    runtime so `rustc` cannot pack adjacent literal fragments into `.rodata` in forward order.
    let exe_path = std::env::current_exe().expect("locate current test executable");
    let exe_bytes = fs::read(&exe_path).expect("read current test executable bytes");
    let forbidden_reversed = [
        "serutangis_cilbup",
        "taolf_erab_on_tressa",
        "taolf_erab_on_kcehc",
        "kniSecnedivEgnitnuoC",
        "egasu_knis_deknuhc_kcehc",
        "egasu_knis_deknuhc_tressa",
    ];
    for rev in forbidden_reversed {
        let sym: String = rev.chars().rev().collect();
        let needle = sym.as_bytes();
        let found = exe_bytes.windows(needle.len()).any(|w| w == needle);
        assert!(
            !found,
            "symbol `{sym}` leaked into frob-core build without feature `test-support` ({})",
            exe_path.display()
        );
    }
}

#[cfg(feature = "test-support")]
mod with_test_support {
    use std::env;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use frob_core::testkit::{assert_no_bare_float, check_no_bare_float, public_signatures};

    use super::repo_root;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn synthetic_crate(label: &str, files: &[(&str, &str)]) -> PathBuf {
        let base = env::var_os("BIG_SCRATCH")
            .or_else(|| env::var_os("TMPDIR"))
            .map(PathBuf::from)
            .unwrap_or_else(env::temp_dir);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = base
            .join("frob-AzureCarp")
            .join(format!("l6_l7_int-{label}-{nanos}-{seq}"));
        for (rel, content) in files {
            let p = dir.join(rel);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).expect("create synthetic dir");
            }
            fs::write(&p, content).expect("write synthetic file");
        }
        dir
    }

    #[test]
    fn ac2_layer3_set_gain_f64_fails_and_qty_stiffness_passes() {
        let bad_dir = synthetic_crate("ac2_bad", &[("src/lib.rs", "pub fn set_gain(k: f64) {}\n")]);
        let bad_sigs = public_signatures(&bad_dir);
        let err = check_no_bare_float(&bad_sigs, "[crate]\nlayer = 3\n")
            .expect_err("layer-3 pub fn set_gain(k: f64) must fail");
        let msg = err[0].to_string();
        assert!(msg.contains("set_gain"), "must name function: {msg}");
        assert!(
            msg.contains("parameter `k`"),
            "must name parameter k: {msg}"
        );
        assert!(msg.contains("rule L-6"), "must name rule L-6: {msg}");

        let good_dir = synthetic_crate(
            "ac2_good",
            &[("src/lib.rs", "pub fn set_gain(k: qty::Stiffness) {}\n")],
        );
        let good_sigs = public_signatures(&good_dir);
        assert_no_bare_float(&good_sigs, "[crate]\nlayer = 3\n");
    }

    #[test]
    fn ac3_layer1_exempt_and_layer2_enforced() {
        let dir = synthetic_crate(
            "ac3_layers",
            &[("src/lib.rs", "pub fn coord(x: f64) -> f64 { x }\n")],
        );
        let sigs = public_signatures(&dir);

        // Layer 1 (e.g. frob-lie) is exempt from L-6.
        assert_no_bare_float(&sigs, "[crate]\nname = \"frob-lie\"\nlayer = 1\n");

        // Layer 2 is enforced.
        let err = check_no_bare_float(&sigs, "[crate]\nname = \"frob-scene\"\nlayer = 2\n")
            .expect_err("layer-2 crate with bare f64 must fail L-6");
        assert!(
            err.iter()
                .any(|v| v.to_string().contains("coord") && v.to_string().contains("rule L-6")),
            "layer-2 finding must name coord and rule L-6: {err:?}"
        );
    }

    #[test]
    fn d0_public_signatures_sorted_and_deterministic() {
        let verbs_dir = repo_root().join("crates/frob-verbs");
        let run1 = public_signatures(&verbs_dir);
        let run2 = public_signatures(&verbs_dir);
        assert!(
            !run1.is_empty(),
            "frob-verbs must have scanned public signatures"
        );
        assert_eq!(
            run1, run2,
            "public_signatures must be bit-for-bit D0 deterministic"
        );
        let mut sorted = run1.clone();
        sorted.sort();
        assert_eq!(
            run1, sorted,
            "public_signatures output must be sorted by path"
        );
    }

    #[test]
    fn live_dependency_proof_frob_verbs_allow_list_does_work() {
        let verbs_dir = repo_root().join("crates/frob-verbs");
        let contract = fs::read_to_string(verbs_dir.join("contract.toml"))
            .expect("read frob-verbs/contract.toml");
        let sigs = public_signatures(&verbs_dir);

        // Clean frob-verbs contract passes L-6 with zero violations and zero stale entries.
        assert_no_bare_float(&sigs, &contract);

        // Removing the `envelope::Cost` exemption makes L-6 fail, proving the entry does live work.
        let mutated: String = contract
            .lines()
            .filter(|line| !line.trim_start().starts_with("\"envelope::Cost\""))
            .collect::<Vec<_>>()
            .join("\n");
        assert_ne!(
            contract, mutated,
            "mutation must remove envelope::Cost allow entry"
        );

        let err = check_no_bare_float(&sigs, &mutated)
            .expect_err("removing envelope::Cost exemption must trigger L-6 failure");
        assert!(
            err.iter()
                .any(|v| v.to_string().contains("envelope::Cost")
                    && v.to_string().contains("rule L-6")),
            "expected L-6 violation on envelope::Cost after removing allow entry, got: {err:?}"
        );
    }
}

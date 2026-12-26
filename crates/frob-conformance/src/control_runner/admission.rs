//! Real admission predicates and prebuilt admission tests. No recursive build
//! or gate recording is permitted from the tier runner.
mod frames_and_arm;
mod fsim_first_use;
#[cfg(any(test, feature = "gauntlet-mutations"))]
pub(super) mod hand;
mod planar;
mod sibling;

use std::{
    collections::BTreeSet,
    env,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use super::{Control, ControlEval, ControlLine, ControlStatus};
use crate::admission::decode_stack_snapshot;
use crate::tiers::{Budget, Entry, Milestone, Outcome, Site, TableError, Tier, TierTable};
use frob_core::registry::toml;

pub(super) const FIXTURE: &str = "crates/frob-conformance/fixtures/gauntlet/admission.toml";
const TOOLCHAIN: &str = "INT-TOOLCHAIN-01";
const ASUP: &str = "INT-ASUP-01";
const FSIM: &str = "INT-FSIM-01";
const FSQL: &str = "INT-FSQL-01";
const FSYM: &str = "INT-FSYM-01";
const FMCP: &str = "INT-FMCP-01";
const CLEAN: &str = r#"{"duplicates":[],"repo_dirty":false,"siblings":[{"dirty":false,"fd":"FD-FSIM","rev":"abababababababababababababababababababab"}],"toolchain":"nightly-2026-08-31"}"#;

// An absent annex build cannot discharge an obligation. Once a caller
// supplies a path, a bad path, failure or empty test run is a real error.
fn awaiting(ctrl: &Control, gate: &str, key: &str) -> ControlEval {
    ControlEval::DriverLine(ControlLine::new(
        ctrl,
        gate,
        ControlStatus::Obligation,
        format!("missing {key}"),
        "prebuilt admission executable required",
    ))
}

// Each runner can only select its own prebuilt artifact. Check the resolved
// name too, so a symlink cannot silently select a different test program.
fn cargo_hash(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn artifact_name(key: &str, artifact: &Path) -> bool {
    let Some(name) = artifact.file_name().and_then(|v| v.to_str()) else {
        return false;
    };
    let stem = match key {
        "FROB_XTASK_TEST_BIN" => "xtask",
        "FROB_FSIM_TEST_BIN" => "admission_int_fsim_01",
        "FROB_ADMISSION_TEST_BIN" => "admission",
        "FROB_REFEREE_TEST_BIN" => "referee",
        "FROB_LEDGER_TEST_BIN" => "ledger_forced_kill",
        "FROB_DEPS_SUITE_TEST_BIN" => "deps_suite",
        "FROB_INV_SUITE_TEST_BIN" => "check_deps_inv_suite",
        "FROB_PUBLIC_API_TEST_BIN" => "public_api",
        "FROB_GENERATED_TEST_BIN" => "check_generated",
        "FROB_DERIVE_CODEGEN_TEST_BIN" => "codegen",
        "FROB_MCP_CLUSTER_TEST_BIN" => "cluster_parity",
        "FROB_MCP_LIVE_TEST_BIN" => "live_rpc_and_dispatch",
        "FROB_FS_LA_BUILD_SCRIPT" => {
            if name == "fs-la-build-script-build" {
                return true;
            }
            let Some(parent) = artifact.parent() else {
                return false;
            };
            // Cargo's split build directory emits the executable at
            // build/fs-la/<hash>/out/build_script_build. Keep the package
            // and hash checks on both the supplied and resolved paths.
            if parent.ends_with("out") {
                return name == "build_script_build"
                    && parent.parent().is_some_and(|hashed| {
                        hashed
                            .file_name()
                            .and_then(|v| v.to_str())
                            .is_some_and(cargo_hash)
                            && hashed.parent().is_some_and(|d| d.ends_with("fs-la"))
                    });
            }
            let dir = parent
                .file_name()
                .and_then(|v| v.to_str())
                .unwrap_or_default();
            let package = dir.strip_prefix("fs-la-").is_some_and(cargo_hash)
                || (cargo_hash(dir) && parent.parent().is_some_and(|d| d.ends_with("fs-la")));
            if !package {
                return false;
            }
            if name == "build-script-build" {
                return true;
            }
            "build_script_build"
        }
        _ => return false,
    };
    name == stem
        || name
            .rsplit_once('-')
            .is_some_and(|(base, hash)| base == stem && cargo_hash(hash))
}

fn prebuilt(key: &str) -> Result<Command, String> {
    let specified = env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && artifact_name(key, p))
        .ok_or_else(|| {
            format!("{key} must name an absolute path to the expected Cargo artifact")
        })?;
    let executable = specified
        .canonicalize()
        .map_err(|e| format!("{key}: {e}"))?;
    if !executable.is_file() || !artifact_name(key, &executable) {
        return Err(format!("{key} resolves to an unexpected artifact"));
    }
    // A parent running with nocapture would interleave test output with
    // libtest's verdict lines. The report reader uses --show-output instead.
    let mut cmd = Command::new(executable);
    cmd.env_remove("RUST_TEST_NOCAPTURE");
    Ok(cmd)
}

// A zero exit when libtest selected no case would otherwise mask a rename.
fn confirm_test(key: &str, name: &str) -> Result<(), String> {
    run_test(key, name, &[]).map(drop)
}

/// What the passing test printed.
fn test_output(key: &str, name: &str) -> Result<String, String> {
    run_test(key, name, &["--show-output"])
}

fn run_test(key: &str, name: &str, extra: &[&str]) -> Result<String, String> {
    let out = run_named_case(key, name, extra)?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || !single_pass(&stdout, name) {
        return Err(diagnostic(name, &out));
    }
    Ok(stdout.into_owned())
}

fn run_named_case(key: &str, name: &str, extra: &[&str]) -> Result<Output, String> {
    prebuilt(key)?
        .args([
            "--format=pretty",
            "--color=never",
            "--exact",
            name,
            "--test-threads=1",
        ])
        .args(extra)
        .output()
        .map_err(|e| format!("{key}: {e}"))
}

fn diagnostic(name: &str, out: &Output) -> String {
    format!(
        "{name}: {}, {} {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn single_pass(stdout: &str, name: &str) -> bool {
    single_case(stdout, name, false)
}

fn single_case(stdout: &str, name: &str, failed: bool) -> bool {
    pretty_cases(stdout, failed).is_some_and(|cases| cases.len() == 1 && cases.contains(name))
}

// Read only the harness's initial verdicts and terminal summary. In between,
// --show-output and panic reports can contain complete, nested test runs.
fn pretty_cases(stdout: &str, failed: bool) -> Option<BTreeSet<&str>> {
    let mut lines = stdout.lines().filter(|line| !line.is_empty());
    let running = lines.next()?;
    let result = lines.next_back()?;
    let (suffix, section) = if failed {
        (" ... FAILED", "failures:")
    } else {
        (" ... ok", "successes:")
    };
    let mut cases = BTreeSet::new();
    let mut reported = false;
    while let Some(line) = lines.next() {
        if line == section {
            // libtest ends the section with a sorted list of its tests.
            for name in cases.iter().rev() {
                if lines.next_back()?.strip_prefix("    ")? != *name {
                    return None;
                }
            }
            if lines.next_back()? != section {
                return None;
            }
            // Each case has at most one captured stream. In particular, a
            // second copy of a whole failed run isn't one giant panic log.
            let mut captures = BTreeSet::new();
            for (index, text) in lines.enumerate() {
                if let Some(name) = text
                    .strip_prefix("---- ")
                    .and_then(|s| s.strip_suffix(" stdout ----"))
                    && cases.contains(name)
                    && !captures.insert(name)
                {
                    return None;
                }
                if index == 0 && captures.is_empty() {
                    return None;
                }
            }
            reported = true;
            break;
        }
        let test = line.strip_prefix("test ")?;
        if test.contains(" has been running for over ") && test.ends_with(" seconds") {
            continue;
        }
        let name = test.strip_suffix(suffix)?;
        if name.is_empty() || !cases.insert(name) {
            return None;
        }
    }
    let count = cases.len();
    let noun = if count == 1 { "test" } else { "tests" };
    if count == 0 || (failed && !reported) || running != format!("running {count} {noun}") {
        return None;
    }
    let totals = if failed {
        format!("test result: FAILED. 0 passed; {count} failed;")
    } else {
        format!("test result: ok. {count} passed; 0 failed;")
    };
    let (filtered, tail) = result
        .strip_prefix(&totals)?
        .strip_prefix(" 0 ignored; 0 measured; ")?
        .split_once(" filtered out")?;
    filtered.parse::<usize>().ok()?;
    if !tail.is_empty() {
        let seconds = tail.strip_prefix("; finished in ")?.strip_suffix('s')?;
        let elapsed = seconds.parse::<f64>().ok()?;
        if !elapsed.is_finite() || elapsed < 0.0 {
            return None;
        }
    }
    Some(cases)
}

// A passing probe asserts that it caught the plant. A named failure means
// it ran but could not demonstrate the catch. Missing or inconsistent
// results are still stale, including a successful zero-test invocation.
fn plant_result(name: &str, out: &Output) -> ControlEval {
    let stdout = String::from_utf8_lossy(&out.stdout);
    if out.status.success() && single_pass(&stdout, name) {
        ControlEval::Failed {
            observed: format!("admission {name} caught its planted defect"),
        }
    } else if out.status.code() == Some(101) && single_case(&stdout, name, true) {
        ControlEval::DidNotFail {
            detail: diagnostic(name, out),
        }
    } else {
        ControlEval::Stale {
            detail: diagnostic(name, out),
        }
    }
}

fn check_identity() -> Result<ControlEval, String> {
    // The pinned fs-la build script asks for depgraph evidence before
    // touching OUT_DIR or launching tools. Keep both mechanisms unset.
    let output = prebuilt("FROB_FS_LA_BUILD_SCRIPT")?
        .env_remove("FRANKENSIM_DEPGRAPH_SALT")
        .env_remove("FRANKENSIM_DEPGRAPH_RECEIPT")
        .env_remove("OUT_DIR")
        .output()
        .map_err(|e| e.to_string())?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let reason = "GEMM build identity requires dependency-graph evidence";
    if output.status.code() == Some(101)
        && stderr.contains(reason)
        && stderr.contains("FRANKENSIM_DEPGRAPH_SALT")
        && stderr.contains("FRANKENSIM_DEPGRAPH_RECEIPT")
    {
        Ok(ControlEval::Failed {
            observed: format!("admission rejects unset identity: {reason}"),
        })
    } else {
        Ok(ControlEval::DidNotFail {
            detail: format!("build identity: {}, {stderr}", output.status),
        })
    }
}

fn check_stack(text: &str) -> Result<(), crate::admission::AdmissionError> {
    decode_stack_snapshot(text.as_bytes())?.require_clean()
}

fn run(ctrl: &Control, text: &str) -> Result<ControlEval, String> {
    if ctrl.target != "frob-conformance::control_runner::admission::evaluate" {
        return Err("wrong admission control target".into());
    }
    let gate = match ctrl.id.as_str() {
        "NC-2790" => TOOLCHAIN,
        "NC-2791" | "NC-2805" | "NC-2888" | "NC-2889" | "NC-2890" | "NC-2891" | "NC-2892" => ASUP,
        "NC-2792" | "NC-2793" | "NC-2796" | "NC-2797" | "NC-2798" => FSIM,
        "NC-2794" | "NC-2795" => FSQL,
        "NC-2846" => FSYM,
        "NC-2851" => FMCP,
        _ => return Err("unknown admission probe".into()),
    };
    if ctrl.gate != [gate] {
        return Err(format!("{} belongs to {gate}", ctrl.id));
    }
    let table = toml::parse(text.as_bytes()).map_err(|e| e.to_string())?;
    let get = |key: &str| {
        table
            .get(key)
            .and_then(toml::Value::as_str)
            .ok_or_else(|| format!("bad admission fixture key {key}"))
    };
    let require = |key: &str, expected: &str| {
        if get(key)? == expected {
            Ok(())
        } else {
            Err(format!("unexpected {key} plant"))
        }
    };
    let exact = |env: &str, key: &str, test: &str| {
        require(key, test)?;
        if std::env::var_os(env).is_none() {
            return Ok(awaiting(ctrl, gate, env));
        }
        Ok(plant_result(test, &run_named_case(env, test, &[])?))
    };
    match (ctrl.seed.as_str(), ctrl.id.as_str()) {
        ("INV-SUITE-03", "NC-2790") | ("INV-SUITE-02", "NC-2791") => {
            let key = if ctrl.id == "NC-2790" {
                "dirty"
            } else {
                "duplicate"
            };
            if let Err(e) = check_stack(CLEAN) {
                return Ok(ControlEval::BaselineFailed {
                    detail: e.to_string(),
                });
            }
            Ok(match check_stack(get(key)?) {
                Ok(()) => ControlEval::DidNotFail {
                    detail: format!("writer accepted {key}"),
                },
                Err(e) if e.kind == "pass-on-dirty" => ControlEval::Failed {
                    observed: format!("admission {e}"),
                },
                Err(e) => ControlEval::Stale {
                    detail: e.to_string(),
                },
            })
        }
        ("INV-SUITE-03", "NC-2792") => {
            require("salt", "FRANKENSIM_DEPGRAPH_SALT")?;
            require("receipt", "FRANKENSIM_DEPGRAPH_RECEIPT")?;
            if env::var_os("FROB_FS_LA_BUILD_SCRIPT").is_none() {
                return Ok(awaiting(ctrl, gate, "FROB_FS_LA_BUILD_SCRIPT"));
            }
            check_identity()
        }
        ("INV-SUITE-03", "NC-2793") => exact(
            "FROB_XTASK_TEST_BIN",
            "lockfile",
            "stack::admission::tests::rule1_lockfile_lacks_foundation",
        ),
        ("INV-SUITE-03", "NC-2794") => exact(
            "FROB_LEDGER_TEST_BIN",
            "split_writer",
            "ledger::control_split_writer_caught",
        ),
        ("INV-SUITE-03", "NC-2795") => exact(
            "FROB_LEDGER_TEST_BIN",
            "row_swap",
            "ledger::control_row_swap_caught",
        ),
        ("INV-SUITE-03", "NC-2796") => exact(
            "FROB_REFEREE_TEST_BIN",
            "ulp",
            "g1_fd_digest_changes_on_ulp_perturbation",
        ),
        ("INV-SUITE-03", "NC-2797") => exact(
            "FROB_REFEREE_TEST_BIN",
            "torque",
            "g1_fd_digest_changes_on_torque_perturbation",
        ),
        ("INV-SUITE-03", "NC-2798") => exact(
            "FROB_REFEREE_TEST_BIN",
            "copied",
            "fixture_capture_record_consistent",
        ),
        ("INV-SUITE-02", "NC-2805") => exact(
            "FROB_DEPS_SUITE_TEST_BIN",
            "same_version",
            "same_version_two_sources_fails",
        ),
        ("INV-SUITE-02", "NC-2888") => exact(
            "FROB_INV_SUITE_TEST_BIN",
            "volatile_edge",
            "check_deps_inv_suite::inv_suite_01_planted_volatile_edge",
        ),
        ("INV-SUITE-02", "NC-2889") => exact(
            "FROB_PUBLIC_API_TEST_BIN",
            "volatile_reexport",
            "scanner_finds_every_kind_of_leak",
        ),
        ("INV-SUITE-02", "NC-2890") => exact(
            "FROB_DEPS_SUITE_TEST_BIN",
            "second_runtime",
            "second_asupersync_by_path_fails",
        ),
        ("INV-SUITE-02", "NC-2891") => exact(
            "FROB_DEPS_SUITE_TEST_BIN",
            "unlisted_group",
            "airlock_fixture_frob_dyn_structure_refused",
        ),
        ("INV-SUITE-02", "NC-2892") => exact(
            "FROB_INV_SUITE_TEST_BIN",
            "standalone_edge",
            "check_deps_inv_suite::inv_suite_01_standalone_edge_fails",
        ),
        ("INV-SUITE-03", "NC-2846") => exact(
            "FROB_GENERATED_TEST_BIN",
            "kernel_edit",
            "check_generated_detects_edit",
        ),
        ("INV-SUITE-02", "NC-2851") => exact(
            "FROB_MCP_CLUSTER_TEST_BIN",
            "mcp_extra",
            "mcp_clusters_obey_cap_7_match_verbs_registry_and_reject_8th_tool",
        ),
        _ => Err("unknown admission control or invariant".into()),
    }
}

pub(super) fn evaluate(ctrl: &Control, text: &str) -> ControlEval {
    run(ctrl, text).unwrap_or_else(|detail| ControlEval::Stale { detail })
}

fn open(check: Result<(), String>, owner: &str) -> Outcome {
    match check {
        Ok(()) => Outcome::Obligation {
            reason: owner.into(),
        },
        Err(detail) => Outcome::fail(detail),
    }
}

fn baseline(key: &str, test: &str, remaining: &str) -> Outcome {
    if env::var_os(key).is_none() {
        return Outcome::Obligation {
            reason: format!("Need {key}. {remaining}"),
        };
    }
    open(confirm_test(key, test), remaining)
}

/// Admission probes expose only the clauses they can actually run. Passing
/// a probe supplies neither a measured admission nor a stack receipt.
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let cell = Entry {
        id: "admission:toolchain@host",
        tier: base.tier(),
        site: Site::Host,
        gates: &[TOOLCHAIN],
        controls: &["NC-2790"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: |_| {
            open(
                check_stack(CLEAN).map_err(|e| e.to_string()),
                "BD-031 requires the complete matrix and the channel decision on the pinned stack",
            )
        },
    };
    match base.tier() {
        Tier::G0Laws => entries.push(cell),
        Tier::G1KnownAnswers => entries.extend([
            Entry {
                id: "admission:asupersync@host", gates: &[ASUP], controls: &["NC-2791","NC-2805","NC-2806","NC-2807","NC-2888","NC-2889","NC-2890","NC-2891","NC-2892"],
                run: |_| match check_stack(CLEAN) {
                    Err(e) => Outcome::fail(e.to_string()),
                    Ok(()) => baseline("FROB_DEPS_SUITE_TEST_BIN","one_asupersync_per_binary",
                        "BD-008 needs one version in every workspace and a matching report"),
                },
                ..cell
            },
            Entry {
                id: "admission:fsim-identity@host", gates: &[FSIM], controls: &["NC-2792", "NC-2793"],
                run: |_| baseline("FROB_FSIM_TEST_BIN", "build_identity_is_set",
                    "BD-006 and BD-007 need the cold build, closure and reference dynamics digest"),
                ..cell
            },
            Entry {
                id: "admission:g1-dynamics@referee", gates: &[FSIM], site: Site::Referee,
                controls: &["NC-2796", "NC-2797", "NC-2798"],
                run: |_| baseline("FROB_REFEREE_TEST_BIN", "g1_fd_digest_matches_oracle",
                    "BD-007 requires both the independent digest provenance and the admission measurements"),
                ..cell
            },
            Entry {
                id: "admission:ledger-recovery@host", gates: &[FSQL], controls: &["NC-2794", "NC-2795"],
                run: |_| baseline("FROB_LEDGER_TEST_BIN", "ledger::uninterrupted_reference_digest",
                    "BD-009 requires all 100 forced kills, including recovery, on both hosts"),
                ..cell
            },
            Entry {
                id: "admission:symbolic-codegen@host", gates: &[FSYM],
                controls: &["NC-2841","NC-2842","NC-2843","NC-2844","NC-2845","NC-2846"],
                run: |_| baseline("FROB_DERIVE_CODEGEN_TEST_BIN","derive_k_cay_step_is_deterministic_generated_and_lint_clean",
                    "BD-019 needs K-normalize and the full symbolic proof-kernel comparison"),
                ..cell
            },
            Entry {
                id: "admission:symbolic-codegen@auditor", gates: &[FSYM], site: Site::Auditor,
                controls: &[],
                run: |_| Outcome::Obligation { reason: "BD-019 and BD-021 require independent replay of the exported certificate".into() },
                ..cell
            },
            Entry {
                id: "admission:mcp-tools@host", gates: &[FMCP], controls: &["NC-2850","NC-2851","NC-2852"],
                run: |_| baseline("FROB_MCP_LIVE_TEST_BIN","stdio_live_tools_list_in_process_dispatch_unknown_tool_and_clusters_resource",
                    "BD-023 still needs the single runtime and the HTTP smoke test, BD-137 the M1 verb list"),
                ..cell
            },
        ]),
        _ => return Ok(base),
    }
    if base.tier() == Tier::G1KnownAnswers {
        planar::known_answers(&mut entries);
        frames_and_arm::extend(&mut entries);
        fsim_first_use::extend(&mut entries);
        #[cfg(any(test, feature = "gauntlet-mutations"))]
        hand::extend(&mut entries);
    }
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_runner::{
        ControlRunnerConfig, ControlStatus, Controls, run_controls_for_gate_default,
    };
    use std::path::Path;

    #[test]
    fn prebuilt_admissions_only_accept_their_own_artifacts() {
        let key = "FROB_DEPS_SUITE_TEST_BIN";
        for valid in ["deps_suite", "deps/deps_suite-38cb95f6d47a25ea"] {
            assert!(artifact_name(key, Path::new(valid)));
        }
        for wrong in [
            "sh",
            "referee",
            "deps_suite-x",
            "deps_suite-000000000000000g",
            "deps_suite-38cb95f6d47a25ea.bak",
        ] {
            assert!(!artifact_name(key, Path::new(wrong)));
        }
        assert!(!artifact_name("UNKNOWN", Path::new("deps_suite")));
        let script = "FROB_FS_LA_BUILD_SCRIPT";
        assert!(artifact_name(
            script,
            Path::new("fs-la-38cb95f6d47a25ea/build-script-build")
        ));
        assert!(artifact_name(
            script,
            Path::new("fs-la/38cb95f6d47a25ea/build-script-build")
        ));
        let split = "debug/build/fs-la/d8a631f94c19da94/out/build_script_build";
        assert!(artifact_name(script, Path::new(split)));
        for wrong in [
            split.replace("fs-la", "fs-law"),
            split.replace("d8a631f94c19da94", "bogus"),
            split.replace("/out/", "/other/"),
            split.replace("build_script_build", "other"),
        ] {
            assert!(!artifact_name(script, Path::new(&wrong)), "{wrong}");
        }
        assert!(!artifact_name(
            script,
            Path::new("other-38cb95f6d47a25ea/build-script-build")
        ));
    }

    #[test]
    fn a_prebuilt_test_must_run_one_named_case_and_report_success() {
        let summary = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out";
        let success = format!("running 1 test\ntest target ... ok\n\n{summary}\n");
        assert!(single_pass(&success, "target"));
        assert!(!single_pass(&success, "absent"));
        for text in [
            "running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored;",
            "test target ... ignored\ntest result: ok. 0 passed; 0 failed; 1 ignored;",
            "test target ... ok",
            "test target ... ok\ntest other ... ok\ntest result: ok. 2 passed; 0 failed; 0 ignored;",
        ] {
            assert!(!single_pass(text, "target"), "{text}");
        }
        assert!(!single_pass(&format!("{success}{success}"), "target"));
        let nested = format!(
            "running 1 test\ntest target ... ok\n\nsuccesses:\n\n---- target stdout ----\n\
             {success}\nsuccesses:\n    target\n\n{summary}; finished in 0.03s\n"
        );
        assert!(single_pass(&nested, "target"));
        for invalid in [
            success.replace("running 1 test", "running 2 tests"),
            success.replace("0 measured", "1 measured"),
            success.replace("3 filtered out", "bad"),
            format!("{summary}\nrunning 1 test\ntest target ... ok\n"),
            nested.replace("    target", "    wrong"),
            nested.replace("test target ... ok", "test other ... ok"),
        ] {
            assert!(!single_pass(&invalid, "target"), "{invalid}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_executed_admission_failure_is_missed_instead_of_stale() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::ExitStatus;

        let name = "ledger::control_split_writer_caught";
        let failed = format!(
            "running 1 test\ntest {name} ... FAILED\n\nfailures:\n\n---- {name} stdout ----\n\
             test seed 0 did not catch split-writer\n\
             test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n\
             \nfailures:\n    {name}\n\n\
             test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 9 filtered out\n"
        );
        let result = |exit, transcript: &str| {
            let out = Output {
                status: ExitStatus::from_raw(exit << 8),
                stdout: transcript.as_bytes().to_vec(),
                stderr: b"split persisted without detection".to_vec(),
            };
            plant_result(name, &out)
        };
        assert!(matches!(
            result(101, &failed),
            ControlEval::DidNotFail { detail }
                if detail.contains(name) && detail.contains("split persisted without detection")
        ));
        let passed = format!(
            "running 1 test\ntest {name} ... ok\n\n\
             test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out\n"
        );
        let silent = format!(
            "running 1 test\ntest {name} ... FAILED\n\nfailures:\n\nfailures:\n    {name}\n\n\
             test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 9 filtered out\n"
        );
        assert!(matches!(
            result(101, &silent),
            ControlEval::DidNotFail { .. }
        ));
        assert!(matches!(result(0, &passed), ControlEval::Failed { .. }));
        for (exit, text) in [
            (0, failed.clone()),
            (101, passed),
            (101, failed.replace(name, "ledger::control_row_swap_caught")),
            (101, failed.replace("1 failed", "2 failed")),
            (101, format!("{failed}{failed}")),
            (101, silent.repeat(2)),
            (101, format!("test {name} ... FAILED\n")),
            (
                0,
                "running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored;".into(),
            ),
        ] {
            assert!(
                matches!(result(exit, &text), ControlEval::Stale { .. }),
                "{text}"
            );
        }
    }

    #[test]
    fn assigned_probes_keep_their_sites_and_unbuilt_comparisons_open() {
        use crate::tiers::{RunOptions, builtins, select_entries};
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (controls, _) = Controls::load(&root).expect("controls");
        let g1 = builtins::g1_table().and_then(extend).expect("G1 table");
        for (gate, site, ids) in [
            (
                ASUP,
                Site::Host,
                &[
                    "NC-2791", "NC-2805", "NC-2806", "NC-2807", "NC-2888", "NC-2889", "NC-2890",
                    "NC-2891", "NC-2892",
                ][..],
            ),
            (FSIM, Site::Host, &["NC-2792", "NC-2793"][..]),
            (FSIM, Site::Referee, &["NC-2796", "NC-2797", "NC-2798"][..]),
            (FSQL, Site::Host, &["NC-2794", "NC-2795"][..]),
            (
                FSYM,
                Site::Host,
                &[
                    "NC-2841", "NC-2842", "NC-2843", "NC-2844", "NC-2845", "NC-2846",
                ][..],
            ),
            (FSYM, Site::Auditor, &[][..]),
            (FMCP, Site::Host, &["NC-2850", "NC-2851", "NC-2852"][..]),
        ] {
            let opts = RunOptions {
                filter: Some(gate.into()),
                milestone: Milestone::M0,
                ..RunOptions::from_env()
            };
            let selected = select_entries(&g1, &opts).expect("gate filter");
            let e = selected
                .entries
                .iter()
                .find(|e| e.site == site && e.id.starts_with("admission:"))
                .expect("admission site");
            assert_eq!(e.controls, ids, "{gate}");
            for id in ids {
                let ctrl = controls.get(id).expect("registered");
                assert_eq!(ctrl.gate, [gate]);
                if matches!(
                    *id,
                    "NC-2806"
                        | "NC-2807"
                        | "NC-2841"
                        | "NC-2842"
                        | "NC-2843"
                        | "NC-2844"
                        | "NC-2845"
                        | "NC-2850"
                        | "NC-2852"
                ) {
                    assert_eq!(
                        ctrl.state,
                        frob_core::testkit::registry::ControlState::Obligation,
                        "{id}"
                    );
                }
            }
        }
    }

    #[test]
    fn admission_receipt_probes_cannot_confuse_dirty_duplicate_and_clean() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (controls, _) = Controls::load(&root).expect("controls");
        let mut cfg = ControlRunnerConfig::new(root.clone(), Milestone::M0);
        cfg.evidence_dir = None;
        let fixture = std::fs::read_to_string(root.join(FIXTURE)).expect("fixture");
        let plants = toml::parse(fixture.as_bytes()).expect("admission plants");
        for (gate, id, key) in [
            (TOOLCHAIN, "NC-2790", "dirty"),
            (ASUP, "NC-2791", "duplicate"),
        ] {
            let ctrl = controls.get(id).expect("control");
            let lines = run_controls_for_gate_default(gate, true, &controls, &cfg).lines;
            let line = lines
                .iter()
                .find(|line| line.id == id)
                .expect("control line");
            assert_eq!(line.status, ControlStatus::Caught, "{line:?}");
            assert_eq!(line.expected, line.observed);
            let planted = plants
                .get(key)
                .and_then(toml::Value::as_str)
                .expect("receipt");
            let clean = format!("{key} = {CLEAN:?}");
            // The only difference must be the single defect this row names.
            let restored = if key == "dirty" {
                planted.replacen(r#""dirty":true"#, r#""dirty":false"#, 1)
            } else {
                planted.replacen(r#"["asupersync 0.5.0","asupersync 0.6.2"]"#, "[]", 1)
            };
            assert_ne!(planted, CLEAN);
            assert_eq!(restored, CLEAN);
            let other = if key == "dirty" { "duplicate" } else { "dirty" };
            let misplaced = plants
                .get(other)
                .and_then(toml::Value::as_str)
                .expect("other receipt");
            let swapped = format!("{key} = {misplaced:?}");
            // Both writer refusals carry pass-on-dirty. Only the right detail counts.
            let ControlEval::Failed { observed } = evaluate(ctrl, &swapped) else {
                panic!("writer accepted the wrong {other} fault");
            };
            assert!(observed.starts_with("admission pass-on-dirty:"));
            assert!(!crate::control_runner::expect_matches(
                &ctrl.expect,
                &observed
            ));
            let incomplete = format!("{key} = \"{{}}\"");
            assert!(matches!(
                evaluate(ctrl, &incomplete),
                ControlEval::Stale { .. }
            ));
            assert!(matches!(
                evaluate(ctrl, &clean),
                ControlEval::DidNotFail { .. }
            ));
            assert!(matches!(
                evaluate(ctrl, "# synthetic\n"),
                ControlEval::Stale { .. }
            ));
        }
    }
}

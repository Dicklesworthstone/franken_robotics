//! Runs the end-to-end harness self-test, `scripts/e2e/selftest.sh`, against the `frob-e2e`
//! binary Cargo built for this package (STD-E2E).
//!
//! Run through Cargo, the self-test is bound to the exact sources Cargo compiled, on any machine
//! or remote worker, instead of to whatever `frob-e2e` the scripts find on disk or build on their
//! own. It takes minutes and writes its logs and scratch under this test's own directory in
//! `CARGO_TARGET_TMPDIR`, so it is opt-in:
//!
//! ```text
//! cargo test -p frob-conformance --test e2e_selftest -- --ignored
//! ```
//!
//! Green requires all three: the script exits 0, its final `summary` event (the script-wide
//! totals; per-step `end` events carry only that step's counts) reports at least one passed
//! assertion, and it reports zero failed assertions. Exit 0 alone could hide a run that asserted
//! nothing.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::e2e::json::parse_strict;
#[cfg(unix)]
use frob_conformance::e2e::lint::lint_log_file;
#[cfg(unix)]
use frob_conformance::e2e::report::generate_gate_report;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// The unsigned integer that follows `"key":` in one NDJSON line, if present.
fn field_u64(line: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\":");
    let start = line.find(&needle)? + needle.len();
    let digits: String = line[start..]
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// Whether the string field `key` of one NDJSON line equals `value`.
fn field_is(line: &str, key: &str, value: &str) -> bool {
    let needle = format!("\"{key}\":");
    line.find(&needle).is_some_and(|i| {
        line[i + needle.len()..]
            .trim_start()
            .starts_with(&format!("\"{value}\""))
    })
}

/// `(asserts_passed, asserts_failed)` from the last `summary` event in `log`.
fn assertion_counts(log: &str) -> Option<(u64, u64)> {
    log.lines()
        .rev()
        .filter(|line| field_is(line, "event", "summary"))
        .find_map(|line| {
            Some((
                field_u64(line, "asserts_passed")?,
                field_u64(line, "asserts_failed")?,
            ))
        })
}

#[test]
fn summary_counts_read_and_reject_absent_keys_and_step_ends() {
    let line = r#"{"event":"summary","asserts_passed": 412,"asserts_failed":0,"wall_ms":9}"#;
    assert_eq!(field_u64(line, "asserts_passed"), Some(412));
    assert_eq!(field_u64(line, "asserts_failed"), Some(0));
    assert_eq!(field_u64(line, "asserts_skipped"), None);
    assert_eq!(
        assertion_counts(&format!("{{\"event\":\"step\"}}\n{line}\n")),
        Some((412, 0))
    );
    assert_eq!(assertion_counts("{\"event\":\"step\"}\n"), None);
    // A per-step `end` line after the summary must not stand in for the script-wide totals.
    let step_end = r#"{"event":"end","asserts_passed":0,"asserts_failed":0}"#;
    assert_eq!(
        assertion_counts(&format!("{line}\n{step_end}\n")),
        Some((412, 0))
    );
    assert_eq!(assertion_counts(&format!("{step_end}\n")), None);
}

fn scratch_dir(label: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after 1970")
        .as_nanos();
    Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("e2e_{label}-{}-{stamp}", std::process::id()))
}

#[test]
#[cfg(unix)]
fn interrupted_tier_cannot_claim_earlier_controls() {
    // Use the same EXIT trap and real emitter as gates_recordable.sh. A signal
    // arriving right after a successful step used to produce a green summary.
    let script = r#"
        set -euo pipefail
        source scripts/e2e/lib.sh
        e2e_init tier_interrupt RC2-52
        e2e_step registration "Check registration"
        _e2e_emit_assert registration negative-control pass --caught true \
            --gate GATE-GAUNT-01 --observed matched --expected matched
        e2e_step tier "Run the next tier"
        case "$1" in
            complete) exit 0 ;;
            failed) exit 1 ;;
            skipped) exit 77 ;;
            timeout) exit 124 ;;
            guard-term) exit 143 ;;
            child-signal) e2e_expect_caught interrupted -- sh -c 'kill -TERM "$$"' ;;
            child-status) e2e_expect_caught rejected -- sh -c 'exit 137' ;;
            child-missing) e2e_expect_caught unavailable -- sh -c 'exit 127' ;;
            failed-tool|empty-tool)
                # Exercise both failure of the envelope command and absent
                # output on success. Neither may reuse a previous result.
                E2E_LAST_EXIT=0
                E2E_LAST_RECEIPT=earlier
                export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_SCRATCH_DIR/receipts"
                (
                    if [[ "$1" == failed-tool ]]; then
                        FROB_E2E_TOOL="$(type -P false)"
                    else
                        FROB_E2E_TOOL="$(type -P true)"
                    fi
                    e2e_tier g0_laws GATE-GAUNT-01
                )
                ;;
            *)
                FROB_ENVELOPE_LOG_FILE="$E2E_META_DIR/guard.ndjson" \
                    frob_envelope_run --class E0 --wall-s 20 --cores 1 -- true
                kill -s "$1" "$$"
                ;;
        esac
    "#;
    for (action, code) in [
        ("complete", 0),
        ("failed", 1),
        ("skipped", 77),
        ("timeout", 2),
        ("guard-term", 2),
        ("child-signal", 1),
        ("child-status", 0),
        ("child-missing", 2),
        ("failed-tool", 2),
        ("empty-tool", 2),
        ("TERM", 2),
        ("HUP", 2),
        ("INT", 2),
    ] {
        let dir = scratch_dir(action);
        let status = Command::new("bash")
            .args(["-c", script, "tier_interrupt", action])
            .current_dir(repo_root())
            .env("FROB_E2E_TOOL", env!("CARGO_BIN_EXE_frob-e2e"))
            .env("E2E_LOGS_ROOT", dir.join("logs"))
            .env("E2E_SCRATCH_ROOT", dir.join("scratch"))
            .env("FROB_E2E_SEED", "0")
            .env("E2E_SMALL", "0")
            .env("E2E_QUICK", "0")
            .env("E2E_DRY_RUN", "0")
            .env_remove("E2E_PLANT_FAILURE")
            .status()
            .expect("run tier harness");
        assert_eq!(status.code(), Some(code), "{action}");
        let logs = dir.join("logs/tier_interrupt");
        let stamp = fs::read_to_string(logs.join("LATEST")).unwrap();
        let path = logs.join(format!("{}.ndjson", stamp.trim()));
        let text = fs::read_to_string(&path).unwrap();
        let summary = parse_strict(text.lines().last().unwrap()).unwrap();
        assert_eq!(summary.get("event").unwrap().as_str(), Some("summary"));
        assert_eq!(
            summary.get("controls_caught").unwrap().as_i64(),
            Some(if action == "child-status" { 2 } else { 1 }),
            "{action}"
        );
        assert_eq!(
            summary.get("controls_missed").unwrap().as_i64(),
            Some(i64::from(matches!(
                action,
                "child-signal" | "child-missing"
            ))),
            "{action}"
        );
        assert_eq!(summary.get("exit").unwrap().as_i64(), Some(i64::from(code)));
        assert_eq!(
            summary.pointer("/gates/0/measured_ok").unwrap().as_bool(),
            Some(code == 0),
            "{action}"
        );
        assert_eq!(
            summary.get("gates_claimable").unwrap().as_bool(),
            Some(code == 0),
            "{action}"
        );
        if action == "complete" {
            check_latest_gate_report(&dir, &path, &stamp, &text);
        }
        if action == "TERM" {
            assert!(lint_log_file(&path, &[], None).unwrap().is_empty());
            for key in ["gates_claimable", "measured_ok"] {
                let altered =
                    text.replacen(&format!(r#""{key}":false"#), &format!(r#""{key}":true"#), 1);
                assert_ne!(altered, text);
                let forged = dir.join(format!("{key}.ndjson"));
                fs::write(&forged, altered).unwrap();
                let findings = lint_log_file(&forged, &[], None).unwrap();
                assert!(
                    findings.iter().any(|f| f.rule == "incomplete-measurement"),
                    "{key}: {findings:?}"
                );
            }
        }
    }
}

/// Exercise the report against the actual control and summary from the tier
/// harness. Preserve the older successful log when testing a newer attempt.
#[cfg(unix)]
fn check_latest_gate_report(dir: &Path, log: &Path, stamp: &str, good: &str) {
    let scripts = dir.join("drivers");
    let logs = dir.join("logs");
    let latest = logs.join("tier_interrupt/LATEST");
    fs::create_dir_all(&scripts).unwrap();
    fs::write(
        scripts.join("tier_interrupt.sh"),
        "#!/usr/bin/env bash\n# e2e: bead=RC2-52 milestone=M0 gates=GATE-GAUNT-01\n",
    )
    .unwrap();
    let check = |expected: &str| {
        let report = generate_gate_report(&scripts, &logs, &dir.join("report")).unwrap();
        let row = report.pointer("/gates/0").unwrap();
        assert_eq!(row.get("id").unwrap().as_str(), Some("GATE-GAUNT-01"));
        assert_eq!(row.get("result").unwrap().as_str(), Some(expected));
    };
    check("pass");
    for stale in [
        "",
        "20991231T235959Z",
        &format!("../tier_interrupt/{stamp}"),
    ] {
        fs::write(&latest, stale).unwrap();
        check("not-run");
    }
    fs::write(&latest, stamp).unwrap();
    check("pass");
    for invalid in [
        good.replace(r#""gates_claimable":true"#, r#""gates_claimable":false"#),
        good.replace(r#""controls_caught":1}"#, r#""controls_caught":2}"#),
        good.replace("Check registration", "Changed registration"),
        format!("{good}{}\n", good.lines().next().unwrap()),
    ] {
        assert_ne!(invalid, good);
        fs::write(log, invalid).unwrap();
        check("fail");
    }
    fs::write(log, good).unwrap();
}

#[test]
#[cfg(unix)]
fn runner_requires_a_fresh_summary_matching_the_process_exit() {
    use std::os::unix::fs::PermissionsExt;

    // First exercise the real boundary plant. Then stop its wrapper before
    // initialization, leaving a perfectly valid but stale LATEST behind.
    let work = scratch_dir("runner");
    let drivers = work.join("drivers");
    fs::create_dir_all(&drivers).unwrap();
    let driver = drivers.join("st_plant.sh");
    fs::write(
        &driver,
        r#"#!/usr/bin/env bash
# e2e: bead=STD-E2E milestone=M0 labels=selftest-fixture seed=1 needs=cpu plants=boundary
set -euo pipefail
case "$SCENARIO" in
    stale) exit 1 ;;
    no-log) exit 0 ;;
    mismatch)
        E2E_PLANT_FAILURE=boundary bash "$DRIVER" || exit 0
        exit 2 ;;
    run) exec bash "$DRIVER" ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&driver, fs::Permissions::from_mode(0o700)).unwrap();
    for (case, plant, exit) in [
        ("run", false, 0),
        ("run", true, 0),
        ("stale", true, 1),
        ("no-log", false, 1),
        ("mismatch", false, 1),
    ] {
        let mut cmd = Command::new("bash");
        cmd.current_dir(repo_root())
            .args(["scripts/e2e/run-all.sh", "--scripts-dir"])
            .arg(&drivers)
            .args(["--script", "st_plant"])
            .env("SCENARIO", case)
            .env(
                "DRIVER",
                repo_root().join("scripts/e2e/selftest/st_plant.sh"),
            )
            .env("FROB_E2E_TOOL", env!("CARGO_BIN_EXE_frob-e2e"))
            .env("E2E_LOGS_ROOT", work.join("logs"))
            .env("E2E_SCRATCH_ROOT", work.join("scratch"))
            .env("E2E_DRY_RUN", "0")
            .env_remove("E2E_PLANT_FAILURE");
        if plant {
            cmd.arg("--verify-plants");
        }
        let output = cmd.output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(exit),
            "{case} plant={plant}: {output:?}"
        );
        if matches!(case, "stale" | "no-log") {
            let stdout = String::from_utf8(output.stdout).unwrap();
            assert!(
                stdout.lines().any(|line| line.ends_with("log=")),
                "{stdout}"
            );
        }
        if case == "mismatch" {
            assert!(
                String::from_utf8_lossy(&output.stderr)
                    .contains("summary exit=1 disagrees with process exit=0")
            );
        }
    }
}

#[test]
#[ignore = "full e2e harness self-test, minutes long; run with `-- --ignored`"]
fn selftest_passes_with_the_cargo_built_tool() {
    let root = repo_root();
    let work = scratch_dir("selftest");
    let logs = work.join("logs");
    let scratch = work.join("scratch");
    fs::create_dir_all(&logs).expect("create logs dir");
    fs::create_dir_all(&scratch).expect("create scratch dir");

    let out = Command::new("bash")
        .arg(root.join("scripts/e2e/selftest.sh"))
        .current_dir(&root)
        .env("FROB_E2E_TOOL", env!("CARGO_BIN_EXE_frob-e2e"))
        .env("E2E_LOGS_ROOT", &logs)
        .env("E2E_SCRATCH_ROOT", &scratch)
        .output()
        .expect("run scripts/e2e/selftest.sh");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let context = format!(
        "exit {:?}\n--- stdout (tail)\n{}\n--- stderr (tail)\n{}",
        out.status.code(),
        tail(&stdout, 40),
        tail(&stderr, 40)
    );
    assert!(out.status.success(), "selftest.sh failed: {context}");

    let dir = logs.join("selftest");
    let latest = fs::read_to_string(dir.join("LATEST")).unwrap_or_else(|e| {
        panic!(
            "selftest wrote no LATEST under {}: {e}\n{context}",
            dir.display()
        )
    });
    let log_path = dir.join(format!("{}.ndjson", latest.trim()));
    let log = fs::read_to_string(&log_path)
        .unwrap_or_else(|e| panic!("read {}: {e}\n{context}", log_path.display()));
    let (passed, failed) = assertion_counts(&log).unwrap_or_else(|| {
        panic!(
            "{} has no line with asserts_passed and asserts_failed\n{context}",
            log_path.display()
        )
    });
    assert_eq!(
        failed, 0,
        "selftest reported {failed} failed assertions: {context}"
    );
    assert!(
        passed > 0,
        "selftest exited 0 but asserted nothing: {context}"
    );
}

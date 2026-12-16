//! Runs the whole end-to-end suite, `scripts/e2e/run-all.sh`, against the `frob-e2e` binary Cargo
//! built for this package (STD-E2E).
//!
//! The suite's scripts are the end-to-end evidence that many Beads name in their acceptance
//! criteria. Run by hand, `run-all.sh` uses whatever `frob-e2e` it finds or builds, on the host it
//! runs on. Run through Cargo, it is bound to the exact sources Cargo compiled, on any machine or
//! remote worker, so the verifier can cite one revision for every script's result. Each run takes
//! many minutes and writes logs, scratch and a private target directory (for the scripts' own
//! nested `cargo` calls, which must not wait on this test's build lock) under this test's
//! directory in `CARGO_TARGET_TMPDIR`, so both tests are opt-in:
//!
//! ```text
//! cargo test -p frob-conformance --test e2e_suite -- --ignored
//! ```
//!
//! Green requires: the runner exits 0, it prints one `PASS` line per selected script (the count
//! `run-all.sh --list` reports, which must be non-zero), and no `FAIL` line. Exit 0 alone could
//! hide a run that selected nothing or skipped a script.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// `(pass_lines, fail_lines)` in the runner's stdout. Each selected script, or each plant under
/// `--verify-plants`, prints exactly one line that starts with `PASS ` or `FAIL `.
fn verdict_counts(stdout: &str) -> (usize, usize) {
    let pass = stdout.lines().filter(|l| l.starts_with("PASS ")).count();
    let fail = stdout.lines().filter(|l| l.starts_with("FAIL ")).count();
    (pass, fail)
}

/// Number of non-empty lines `run-all.sh --list` prints: one per selected script.
fn listed_scripts(listing: &str) -> usize {
    listing.lines().filter(|l| !l.trim().is_empty()).count()
}

/// Optional `--script <name>` filter batches from `FROB_E2E_SUITE_SCRIPT` (single script name or
/// comma-separated list) so targeted scripts can be verified against the Cargo-built `frob-e2e`
/// binary on remote workers without running the full suite. When unset or empty, a single empty
/// batch is returned so every script is selected (the default).
fn script_filter_batches(raw: Option<&str>) -> Vec<Vec<String>> {
    let names: Vec<String> = raw
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if names.is_empty() {
        vec![Vec::new()]
    } else {
        names
            .into_iter()
            .map(|name| vec!["--script".to_owned(), name])
            .collect()
    }
}

#[test]
fn verdict_and_listing_counts() {
    let out = "PASS  envelope                         exit=0 lint=ok log=a\n\
               FAIL  toml_reader                      exit=1 lint=ok log=b\n\
               PASS  status_table                     exit=0 lint=ok log=c\n\
               run-all.sh: 2 passed, 1 failed\n";
    assert_eq!(verdict_counts(out), (2, 1));
    assert_eq!(verdict_counts("PASSED nothing\n FAIL indented\n"), (0, 0));
    assert_eq!(listed_scripts("a.sh\tN1\nb.sh\tN2\n\n"), 2);
    assert_eq!(listed_scripts(""), 0);
    assert_eq!(script_filter_batches(None), vec![Vec::<String>::new()]);
    assert_eq!(
        script_filter_batches(Some("  , ")),
        vec![Vec::<String>::new()]
    );
    assert_eq!(
        script_filter_batches(Some("pilot_clearance")),
        vec![vec!["--script".to_owned(), "pilot_clearance".to_owned()]]
    );
    assert_eq!(
        script_filter_batches(Some("pilot_free_period, mission_boundaries")),
        vec![
            vec!["--script".to_owned(), "pilot_free_period".to_owned()],
            vec!["--script".to_owned(), "mission_boundaries".to_owned()],
        ]
    );
}

fn parse_u64_field(line: &str, key: &str) -> Option<u64> {
    let start = line.find(key)? + key.len();
    let digits: String = line[start..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

fn failed_log_details(logs_dir: &Path) -> String {
    let mut details = Vec::new();
    let Ok(read_dir) = fs::read_dir(logs_dir) else {
        return String::new();
    };
    let mut entries: Vec<_> = read_dir.flatten().collect();
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let dir = entry.path();
        let latest = dir.join("LATEST");
        let Ok(stem) = fs::read_to_string(&latest) else {
            continue;
        };
        let log_path = dir.join(format!("{}.ndjson", stem.trim()));
        let Ok(text) = fs::read_to_string(&log_path) else {
            continue;
        };
        let lines: Vec<&str> = text.lines().collect();
        let mut failed_cmd_seqs = std::collections::BTreeSet::new();
        let mut passed_cmd_seqs = std::collections::BTreeSet::new();
        for &line in &lines {
            if line.contains("\"status\":\"fail\"") {
                details.push(format!("  FAIL-ASSERT: {line}"));
                if let Some(seq) = parse_u64_field(line, "\"cmd_seq\":") {
                    failed_cmd_seqs.insert(seq);
                }
            } else if line.contains("\"status\":\"pass\"")
                && let Some(seq) = parse_u64_field(line, "\"cmd_seq\":")
            {
                passed_cmd_seqs.insert(seq);
            }
        }
        let fallback_any_nonzero = failed_cmd_seqs.is_empty();
        for &line in &lines {
            if !line.contains("\"event\":\"cmd\"") {
                continue;
            }
            let seq_opt = parse_u64_field(line, "\"seq\":");
            let seq_matches = seq_opt.is_some_and(|seq| failed_cmd_seqs.contains(&seq));
            let seq_passed = seq_opt.is_some_and(|seq| passed_cmd_seqs.contains(&seq));
            let is_zero_exit = line.contains("\"exit\":0,") || line.contains("\"exit\":0}");
            if !seq_matches && !(fallback_any_nonzero && !is_zero_exit && !seq_passed) {
                continue;
            }
            details.push(format!("  FAIL-CMD: {line}"));
            for (field, label) in [
                ("\"stdout_path\":\"", "STDOUT"),
                ("\"stderr_path\":\"", "STDERR"),
            ] {
                if let Some(start) = line.find(field) {
                    let rest = &line[start + field.len()..];
                    if let Some(end) = rest.find('"') {
                        let path_str = &rest[..end];
                        if !path_str.is_empty()
                            && let Ok(txt) = fs::read_to_string(path_str)
                            && !txt.trim().is_empty()
                        {
                            details.push(format!("  {label}({path_str}):\n{}", tail(&txt, 15)));
                        }
                    }
                }
            }
        }
    }
    if details.is_empty() {
        String::new()
    } else {
        format!("\n--- failed log entries\n{}", details.join("\n"))
    }
}

#[test]
fn failed_log_details_skips_passing_nonzero_controls() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after 1970")
        .as_nanos();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("e2e_suite-diag-{}-{stamp}", std::process::id()));
    let script_dir = root.join("demo_script");
    fs::create_dir_all(&script_dir).expect("create diag dir");
    let fail_stdout = root.join("fail.stdout");
    let fail_stderr = root.join("fail.stderr");
    let ctrl_stdout = root.join("ctrl.stdout");
    let uncaught_stderr = root.join("uncaught.stderr");
    fs::write(&fail_stdout, "real failure output\n").expect("write fail stdout");
    fs::write(&fail_stderr, "real failure stderr\n").expect("write fail stderr");
    fs::write(&ctrl_stdout, "expected caught control\n").expect("write ctrl stdout");
    fs::write(&uncaught_stderr, "CONTROL_CRASH: boom\n").expect("write uncaught stderr");

    let ndjson = format!(
        "{{\"seq\":10,\"event\":\"cmd\",\"exit\":2,\"stdout_path\":\"{}\",\"stderr_path\":\"{}\"}}\n\
         {{\"seq\":11,\"event\":\"assert\",\"status\":\"fail\",\"name\":\"bad_exit\",\"repro\":{{\"cmd_seq\":10}}}}\n\
         {{\"seq\":20,\"event\":\"cmd\",\"exit\":2,\"stdout_path\":\"{}\",\"stderr_path\":\"\"}}\n\
         {{\"seq\":21,\"event\":\"assert\",\"status\":\"pass\",\"name\":\"caught_control\",\"repro\":{{\"cmd_seq\":20}}}}\n\
         {{\"seq\":30,\"event\":\"cmd\",\"exit\":0,\"stdout_path\":\"\",\"stderr_path\":\"{}\"}}\n\
         {{\"seq\":31,\"event\":\"assert\",\"status\":\"fail\",\"name\":\"uncaught_control\",\"repro\":{{\"cmd_seq\":30}}}}\n",
        fail_stdout.display(),
        fail_stderr.display(),
        ctrl_stdout.display(),
        uncaught_stderr.display(),
    );
    fs::write(script_dir.join("LATEST"), "run1\n").expect("write LATEST");
    fs::write(script_dir.join("run1.ndjson"), ndjson).expect("write ndjson");

    let out = failed_log_details(&root);
    assert!(out.contains("FAIL-ASSERT:"), "missing failed assert: {out}");
    assert!(
        out.contains("\"seq\":10"),
        "missing failing cmd seq 10: {out}"
    );
    assert!(
        out.contains("real failure output") && out.contains("real failure stderr"),
        "missing stdout/stderr tail for failing cmd: {out}"
    );
    assert!(
        out.contains("\"seq\":30") && out.contains("CONTROL_CRASH: boom"),
        "failing zero-exit control cmd seq 30 should appear with stderr tail: {out}"
    );
    assert!(
        !out.contains("\"seq\":20") && !out.contains("expected caught control"),
        "passing non-zero control cmd should not appear as FAIL-CMD: {out}"
    );
}

#[test]
fn failed_log_details_fallback_still_skips_passing_controls() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after 1970")
        .as_nanos();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("e2e_suite-fb-{}-{stamp}", std::process::id()));
    let script_dir = root.join("fallback_script");
    fs::create_dir_all(&script_dir).expect("create fallback dir");
    let ctrl_stdout = root.join("ctrl.stdout");
    let crash_stderr = root.join("crash.stderr");
    fs::write(&ctrl_stdout, "expected passing control output\n").expect("write ctrl stdout");
    fs::write(&crash_stderr, "unasserted crash stderr\n").expect("write crash stderr");

    // No failed assert carries cmd_seq (e.g. script aborted via set -e after a passing control
    // or failed an e2e_assert_file without cmd_seq): fallback must report the unasserted crash
    // (seq 30) while still skipping the passing non-zero control (seq 20).
    let ndjson = format!(
        "{{\"seq\":20,\"event\":\"cmd\",\"exit\":2,\"stdout_path\":\"{}\",\"stderr_path\":\"\"}}\n\
         {{\"seq\":21,\"event\":\"assert\",\"status\":\"pass\",\"name\":\"caught_control\",\"repro\":{{\"cmd_seq\":20}}}}\n\
         {{\"seq\":30,\"event\":\"cmd\",\"exit\":1,\"stdout_path\":\"\",\"stderr_path\":\"{}\"}}\n\
         {{\"seq\":31,\"event\":\"assert\",\"status\":\"fail\",\"name\":\"missing_file\"}}\n",
        ctrl_stdout.display(),
        crash_stderr.display(),
    );
    fs::write(script_dir.join("LATEST"), "run1\n").expect("write LATEST");
    fs::write(script_dir.join("run1.ndjson"), ndjson).expect("write ndjson");

    let out = failed_log_details(&root);
    assert!(
        out.contains("\"seq\":30") && out.contains("unasserted crash stderr"),
        "fallback should include unasserted non-zero crash cmd seq 30: {out}"
    );
    assert!(
        !out.contains("\"seq\":20") && !out.contains("expected passing control output"),
        "fallback must still skip passing non-zero control cmd seq 20: {out}"
    );
}

/// Runs `run-all.sh` with `args` in a fresh work directory; returns the output and a context
/// string (exit code and output tails) for assertion messages.
fn run_all(label: &str, args: &[&str]) -> (Output, String) {
    let root = repo_root();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after 1970")
        .as_nanos();
    let work = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("e2e_suite-{label}-{}-{stamp}", std::process::id()));
    let logs = work.join("logs");
    let scratch = work.join("scratch");
    let target = work.join("target");
    for dir in [&logs, &scratch, &target] {
        fs::create_dir_all(dir).expect("create work dir");
    }
    let out = Command::new("bash")
        .arg(root.join("scripts/e2e/run-all.sh"))
        .args(args)
        .arg("--logs-dir")
        .arg(&logs)
        .current_dir(&root)
        .env("FROB_E2E_TOOL", env!("CARGO_BIN_EXE_frob-e2e"))
        .env("E2E_LOGS_ROOT", &logs)
        .env("E2E_SCRATCH_ROOT", &scratch)
        .env("CARGO_TARGET_DIR", &target)
        .output()
        .expect("run scripts/e2e/run-all.sh");
    let log_extra = if out.status.success() {
        String::new()
    } else {
        failed_log_details(&logs)
    };
    let context = format!(
        "exit {:?}\n--- stdout (tail)\n{}\n--- stderr (tail)\n{}{log_extra}",
        out.status.code(),
        tail(&String::from_utf8_lossy(&out.stdout), 60),
        tail(&String::from_utf8_lossy(&out.stderr), 40)
    );
    (out, context)
}

#[test]
#[ignore = "full e2e suite, many minutes; run with `-- --ignored`"]
#[allow(clippy::print_stdout)]
fn suite_passes_with_the_cargo_built_tool() {
    let filter_env = std::env::var("FROB_E2E_SUITE_SCRIPT").ok();
    for filter in script_filter_batches(filter_env.as_deref()) {
        let mut list_args: Vec<&str> = filter.iter().map(String::as_str).collect();
        list_args.push("--list");
        let (listing, list_context) = run_all("list", &list_args);
        assert!(
            listing.status.success(),
            "run-all.sh --list failed: {list_context}"
        );
        let listed = listed_scripts(&String::from_utf8_lossy(&listing.stdout));
        assert!(
            listed > 0,
            "run-all.sh --list selected no script: {list_context}"
        );

        let run_args: Vec<&str> = filter.iter().map(String::as_str).collect();
        let (out, context) = run_all("run", &run_args);
        let stdout = String::from_utf8_lossy(&out.stdout);
        print!("{stdout}");
        let (passed, failed) = verdict_counts(&stdout);
        assert_eq!(failed, 0, "{failed} e2e scripts failed: {context}");
        assert!(out.status.success(), "run-all.sh failed: {context}");
        assert_eq!(
            passed, listed,
            "{listed} scripts listed but {passed} passed: {context}"
        );
    }
}

#[test]
#[ignore = "every declared plant of the e2e suite, many minutes; run with `-- --ignored`"]
#[allow(clippy::print_stdout)]
fn suite_catches_every_declared_plant() {
    let filter_env = std::env::var("FROB_E2E_SUITE_SCRIPT").ok();
    for filter in script_filter_batches(filter_env.as_deref()) {
        let mut plant_args: Vec<&str> = filter.iter().map(String::as_str).collect();
        plant_args.push("--verify-plants");
        let (out, context) = run_all("plants", &plant_args);
        let stdout = String::from_utf8_lossy(&out.stdout);
        print!("{stdout}");
        let (caught, missed) = verdict_counts(&stdout);
        assert_eq!(missed, 0, "{missed} plants were not caught: {context}");
        assert!(
            out.status.success(),
            "run-all.sh --verify-plants failed: {context}"
        );
        assert!(
            caught > 0,
            "run-all.sh --verify-plants checked no plant: {context}"
        );
    }
}

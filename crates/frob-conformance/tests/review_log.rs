#![deny(unsafe_code)]

//! Unit and conformance tests for the specification provenance record and append-only
//! review log (`N00-05`, §0.6, Appendix K).
//!
//! Run as `cargo test -p frob-conformance --test review_log`.
//! Supports `FROB_REVIEW_LOG_ROOT=<dir>` for scratch clones in `scripts/e2e/review_log.sh`.
//! Never deletes files or directories (COMMON.md 9b).

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::review_log::{
    DischargeRecord, GitBase, REVIEW_LOG_MD_PATH, REVIEW_LOG_SCHEMA, REVIEW_LOG_TOML_PATH,
    RULE_COUNTS_INCONSISTENT, RULE_DISCHARGE_INVALID, RULE_ITEM_REMOVED, RULE_ROUND_EDITED,
    RULE_ROUND_ORDER, RULE_STANDING_DISCHARGED, ReviewLog, ReviewLogError,
    STANDING_MITIGATION_REASON, check_append_only, load_base_from_git, load_bead_statuses,
    validate_initial_inventory, validate_round_counts,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_REVIEW_LOG_ROOT") {
        return PathBuf::from(ov);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/frob-conformance sits two levels below repo root")
        .to_path_buf()
}

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base.join(format!(
        "frob-n00-05-review-log-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch directory");
    dir
}

fn committed_toml_bytes() -> Vec<u8> {
    let root = repo_root();
    fs::read(root.join(REVIEW_LOG_TOML_PATH)).expect("read docs/provenance/review_log.toml")
}

#[test]
fn thirteen_rounds_loaded() {
    let log = ReviewLog::from_bytes(&committed_toml_bytes()).expect("review_log.toml must load");
    assert_eq!(log.schema, REVIEW_LOG_SCHEMA);
    assert!(
        log.rounds.len() >= 13,
        "expected at least 13 rounds, found {}",
        log.rounds.len()
    );
    for n in 1..=13u32 {
        let r = log
            .round(n)
            .unwrap_or_else(|| panic!("missing round {n} in review_log.toml"));
        assert!(!r.date.is_empty());
        assert!(!r.examined.is_empty());
        assert!(!r.by.is_empty());
        assert!(!r.findings.is_empty());
        assert!(!r.changed.is_empty());
        assert!(
            log.raw_rounds.contains_key(&n),
            "raw TOML block for round {n} must be captured"
        );
    }
}

#[test]
fn edit_of_round_9_rejected() {
    let raw_bytes = committed_toml_bytes();
    let base = ReviewLog::from_bytes(&raw_bytes).expect("load base");
    let raw_str = std::str::from_utf8(&raw_bytes).expect("utf-8");

    let edited_str = raw_str.replacen(
        "2 critical, 7 major, 17 minor, each with an exact replacement",
        "1 critical, 7 major, 17 minor, each with an exact replacement",
        1,
    );
    assert_ne!(edited_str, raw_str, "mutation must change round 9");
    let current = ReviewLog::from_bytes(edited_str.as_bytes()).expect("parse edited log");

    let violations = check_append_only(&base, &current, &repo_root(), &BTreeMap::new());
    assert!(
        violations
            .iter()
            .any(|v| v.rule == RULE_ROUND_EDITED && v.subject == "round:9"),
        "editing round 9 must fail with {RULE_ROUND_EDITED}, got {violations:?}"
    );
}

#[test]
fn append_round_14_accepted() {
    let raw_bytes = committed_toml_bytes();
    let base = ReviewLog::from_bytes(&raw_bytes).expect("load base");
    let mut extended = String::from_utf8(raw_bytes).expect("utf-8");
    let marker = "\n[[not_happened]]";
    let pos = extended
        .find(marker)
        .expect("review_log.toml must contain [[not_happened]]");
    let round_14 = "\n[[round]]\n\
n = 14\n\
date = \"2026-11-28\"\n\
examined = \"External review pass (N00-30)\"\n\
by = \"External reviewer\"\n\
findings = \"0 critical, 1 major, 2 minor\"\n\
changed = \"Three clarifications applied\"\n";
    extended.insert_str(pos, round_14);

    let current = ReviewLog::from_bytes(extended.as_bytes()).expect("round 14 must parse");
    assert_eq!(current.rounds.len(), base.rounds.len() + 1);
    assert_eq!(current.round(14).expect("round 14").n, 14);

    let violations = check_append_only(&base, &current, &repo_root(), &BTreeMap::new());
    assert!(
        violations.is_empty(),
        "appending round 14 must pass append-only check, got {violations:?}"
    );

    // Non-increasing new round number must be rejected.
    let mut bad_order = base.clone();
    bad_order.rounds.push(frob_conformance::review_log::Round {
        n: 13,
        date: "2026-11-28".to_owned(),
        examined: "duplicate".to_owned(),
        by: "test".to_owned(),
        findings: "none".to_owned(),
        changed: "none".to_owned(),
    });
    let order_v = check_append_only(&base, &bad_order, &repo_root(), &BTreeMap::new());
    assert!(
        order_v.iter().any(|v| v.rule == RULE_ROUND_ORDER),
        "non-increasing round number must fail with {RULE_ROUND_ORDER}, got {order_v:?}"
    );
}

#[test]
fn discharge_requires_closed_bead_and_artifact() {
    let base = ReviewLog::from_bytes(&committed_toml_bytes()).expect("load base");
    let work = scratch_dir("discharge");
    let artifact_rel = "docs/delivery/n00_31_claim_audit.md";
    let artifact_abs = work.join(artifact_rel);
    fs::create_dir_all(artifact_abs.parent().expect("parent")).expect("mkdir artifact dir");
    fs::write(&artifact_abs, "# N00-31 claim audit\n").expect("write artifact");

    // 1. Removing a `not_happened` or `limits` item outright without a discharge record fails.
    let mut removed_nh = base.clone();
    removed_nh.not_happened.retain(|i| i.id != "NH-04");
    let v_rm_nh = check_append_only(&base, &removed_nh, &work, &BTreeMap::new());
    assert!(
        v_rm_nh
            .iter()
            .any(|v| v.rule == RULE_ITEM_REMOVED && v.subject == "NH-04"),
        "removing not_happened item must fail with {RULE_ITEM_REMOVED}, got {v_rm_nh:?}"
    );

    let mut removed_lim = base.clone();
    removed_lim.limits.retain(|i| i.id != "LIM-01");
    let v_rm_lim = check_append_only(&base, &removed_lim, &work, &BTreeMap::new());
    assert!(
        v_rm_lim
            .iter()
            .any(|v| v.rule == RULE_ITEM_REMOVED && v.subject == "LIM-01"),
        "removing limits item must fail with {RULE_ITEM_REMOVED}, got {v_rm_lim:?}"
    );

    // 2. Discharging with an open bead fails.
    let mut open_map = BTreeMap::new();
    open_map.insert("N00-31".to_owned(), "open".to_owned());
    let mut discharged = base.clone();
    discharged
        .limits
        .iter_mut()
        .find(|i| i.id == "LIM-01")
        .expect("LIM-01")
        .discharged_by = Some(DischargeRecord {
        bead: "N00-31".to_owned(),
        artifact: artifact_rel.to_owned(),
        date: "2026-11-28".to_owned(),
    });
    let v_open = check_append_only(&base, &discharged, &work, &open_map);
    assert!(
        v_open
            .iter()
            .any(|v| v.rule == RULE_DISCHARGE_INVALID && v.subject == "LIM-01"),
        "open discharging bead must fail with {RULE_DISCHARGE_INVALID}, got {v_open:?}"
    );

    // 3. Discharging with a closed bead but missing artifact fails.
    let mut closed_map = BTreeMap::new();
    closed_map.insert("N00-31".to_owned(), "closed".to_owned());
    let mut missing_art = base.clone();
    missing_art
        .limits
        .iter_mut()
        .find(|i| i.id == "LIM-01")
        .expect("LIM-01")
        .discharged_by = Some(DischargeRecord {
        bead: "N00-31".to_owned(),
        artifact: "docs/delivery/does_not_exist.md".to_owned(),
        date: "2026-11-28".to_owned(),
    });
    let v_miss = check_append_only(&base, &missing_art, &work, &closed_map);
    assert!(
        v_miss
            .iter()
            .any(|v| v.rule == RULE_DISCHARGE_INVALID && v.subject == "LIM-01"),
        "missing artifact must fail with {RULE_DISCHARGE_INVALID}, got {v_miss:?}"
    );

    // 4. Discharging a `standing` limit is always rejected.
    let mut standing_bad = base.clone();
    standing_bad
        .limits
        .iter_mut()
        .find(|i| i.id == "LIM-04")
        .expect("LIM-04")
        .discharged_by = Some(DischargeRecord {
        bead: "N00-30".to_owned(),
        artifact: artifact_rel.to_owned(),
        date: "2026-11-28".to_owned(),
    });
    let v_stand = check_append_only(&base, &standing_bad, &work, &closed_map);
    assert!(
        v_stand
            .iter()
            .any(|v| v.rule == RULE_STANDING_DISCHARGED && v.subject == "LIM-04"),
        "discharging standing limit must fail with {RULE_STANDING_DISCHARGED}, got {v_stand:?}"
    );

    // 5. Discharging with closed matching bead AND existing artifact passes.
    let v_ok = check_append_only(&base, &discharged, &work, &closed_map);
    assert!(
        v_ok.is_empty(),
        "valid discharge (closed bead + existing artifact) must pass, got {v_ok:?}"
    );
    let md = discharged.render_markdown();
    assert!(
        md.contains("### Discharged"),
        "rendered markdown lists discharged item"
    );
    assert!(md.contains("limits: 4 active (1 discharged)"));
}

#[test]
fn generated_markdown_matches_data() {
    let root = repo_root();
    let log = ReviewLog::load(&root).expect("load review_log.toml");
    let expected = log.render_markdown();
    let actual = fs::read_to_string(root.join(REVIEW_LOG_MD_PATH))
        .expect("read docs/provenance/REVIEW_LOG.md");
    assert_eq!(
        actual, expected,
        "docs/provenance/REVIEW_LOG.md must match ReviewLog::render_markdown() byte-for-byte; \
         run `cargo xtask check-generated --generator provenance-review-log --write`"
    );
    // D0 determinism: second render produces identical bytes.
    assert_eq!(expected, log.render_markdown());
}

#[test]
fn five_and_five_items_with_keys() {
    let log = ReviewLog::from_bytes(&committed_toml_bytes()).expect("load review_log.toml");
    let violations = validate_initial_inventory(&log);
    assert!(
        violations.is_empty(),
        "baseline 5+5 inventory check failed: {violations:?}"
    );

    assert_eq!(log.not_happened.len(), 5);
    let nh_keys: Vec<&str> = log
        .not_happened
        .iter()
        .map(|i| i.discharging_bead.as_str())
        .collect();
    assert_eq!(nh_keys, ["BD-044", "BD-044", "N00-14", "N00-30", "N38a-10"]);

    assert_eq!(log.limits.len(), 5);
    let lim_keys: Vec<&str> = log
        .limits
        .iter()
        .map(|i| i.discharging_bead.as_str())
        .collect();
    assert_eq!(
        lim_keys,
        ["N00-31", "N00-34", "N00-32", "standing", "standing"]
    );
    for lim in &log.limits[3..] {
        assert_eq!(lim.discharging_bead, "standing");
        assert_eq!(lim.reason.as_deref(), Some(STANDING_MITIGATION_REASON));
    }
}

#[test]
fn round_counts_consistent() {
    let raw_bytes = committed_toml_bytes();
    let log = ReviewLog::from_bytes(&raw_bytes).expect("load review_log.toml");
    let ok_v = validate_round_counts(&log);
    assert!(
        ok_v.is_empty(),
        "committed review_log.toml counts must be consistent, got {ok_v:?}"
    );

    // Negative control (N00-05 Known answers and negative controls):
    // a log in which round 3 reads "all 94 audited" must fail consistency (76 + 18 = 94).
    let raw_str = std::str::from_utf8(&raw_bytes).expect("utf-8");
    let bad_r3 = raw_str.replacen("76 of those claims", "all 94 audited", 1);
    assert_ne!(
        bad_r3, raw_str,
        "negative control mutation must change round 3"
    );
    let bad_log = ReviewLog::from_bytes(bad_r3.as_bytes()).expect("parse mutated log");
    let bad_v = validate_round_counts(&bad_log);
    assert!(
        bad_v
            .iter()
            .any(|v| v.rule == RULE_COUNTS_INCONSISTENT && v.subject == "round:3"),
        "round 3 reading `all 94 audited` must fail consistency check, got {bad_v:?}"
    );
}

#[test]
fn foreign_record_kind_rejected() {
    let mut with_pilot = String::from_utf8(committed_toml_bytes()).expect("utf-8");
    with_pilot.push_str("\n[[pilot]]\nid = \"PILOT-99\"\nprotocol = \"foreign\"\n");
    let err = ReviewLog::from_bytes(with_pilot.as_bytes())
        .expect_err("[[pilot]] record in review_log.toml must be rejected");
    assert!(
        matches!(err, ReviewLogError::ForeignRecordKind { ref key, .. } if key == "pilot"),
        "expected ForeignRecordKind(pilot), got {err:?}"
    );

    let mut with_gate = String::from_utf8(committed_toml_bytes()).expect("utf-8");
    with_gate.push_str("\n[[gate]]\nid = \"GATE-GAUNT-99\"\nstatus = \"pass\"\n");
    let err_gate = ReviewLog::from_bytes(with_gate.as_bytes())
        .expect_err("[[gate]] record in review_log.toml must be rejected");
    assert!(
        matches!(err_gate, ReviewLogError::ForeignRecordKind { ref key, .. } if key == "gate"),
        "expected ForeignRecordKind(gate), got {err_gate:?}"
    );
}

fn run_git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("spawn git in scratch repo");
    assert!(
        out.status.success(),
        "git {args:?} failed in {}:\nstdout: {}\nstderr: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
}

#[test]
fn git_base_distinguishes_unavailable_absent_and_present() {
    // 1. Non-git directory MUST return Err(GitUnavailable), never Ok(AbsentAtBase).
    let non_git = scratch_dir("non_git_dir");
    let err = load_base_from_git(&non_git, REVIEW_LOG_TOML_PATH)
        .expect_err("non-git directory must return Err(GitUnavailable)");
    assert!(
        matches!(err, ReviewLogError::GitUnavailable(_)),
        "expected GitUnavailable for non-git dir, got {err:?}"
    );

    // 2. Scratch git repo where commit 1 does not contain review_log.toml and commit 2 adds it
    //    must return Ok(GitBase::AbsentAtBase { base_rev: "HEAD~1" }).
    let repo = scratch_dir("scratch_git_repo");
    run_git(&repo, &["init", "-q"]);
    run_git(&repo, &["config", "user.name", "frob-test"]);
    run_git(
        &repo,
        &["config", "user.email", "test@franken-robotics.local"],
    );
    fs::write(repo.join("README.md"), "# synthetic scratch repo\n").expect("write README");
    run_git(&repo, &["add", "README.md"]);
    run_git(
        &repo,
        &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "init"],
    );

    let real_repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/frob-conformance sits two levels below repo root")
        .to_path_buf();
    let toml_bytes = fs::read(real_repo_root.join(REVIEW_LOG_TOML_PATH))
        .expect("read docs/provenance/review_log.toml from checkout");
    let dst_toml = repo.join(REVIEW_LOG_TOML_PATH);
    fs::create_dir_all(dst_toml.parent().expect("parent")).expect("mkdir provenance");
    fs::write(&dst_toml, &toml_bytes).expect("write review_log.toml");
    run_git(&repo, &["add", REVIEW_LOG_TOML_PATH]);
    run_git(
        &repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "add review log",
        ],
    );

    let absent = load_base_from_git(&repo, REVIEW_LOG_TOML_PATH)
        .expect("initial introduction commit must return Ok(AbsentAtBase)");
    assert!(
        matches!(absent, GitBase::AbsentAtBase { ref base_rev } if base_rev == "HEAD~1"),
        "expected AbsentAtBase(HEAD~1), got {absent:?}"
    );

    // 3. Uncommitted edit to round 3 must return Ok(GitBase::Present { base_rev: "HEAD", .. })
    //    and check_append_only must catch revlog.round-edited on round:3.
    let raw = String::from_utf8(toml_bytes).expect("utf-8");
    let edited = raw.replacen(
        "31 confirmed, 39 partially supported",
        "32 confirmed, 38 partially supported",
        1,
    );
    assert_ne!(edited, raw);
    fs::write(&dst_toml, edited.as_bytes()).expect("write edited review_log.toml");

    let present = load_base_from_git(&repo, REVIEW_LOG_TOML_PATH)
        .expect("dirty working tree must load base from HEAD");
    let base = match present {
        GitBase::Present { base_rev, log } => {
            assert_eq!(base_rev, "HEAD");
            log
        }
        other => panic!("expected GitBase::Present(HEAD), got {other:?}"),
    };
    let current = ReviewLog::load(&repo).expect("load edited review_log.toml");
    let violations = check_append_only(&base, &current, &repo, &BTreeMap::new());
    assert!(
        violations
            .iter()
            .any(|v| v.rule == RULE_ROUND_EDITED && v.subject == "round:3"),
        "dirty edit to round 3 must trigger {RULE_ROUND_EDITED} on round:3, got {violations:?}"
    );
}

#[test]
fn review_log_clean_tree() {
    let root = repo_root();
    let current = ReviewLog::load(&root).expect("load docs/provenance/review_log.toml");
    let require_git = env::var("FROB_REVIEW_LOG_REQUIRE_GIT").as_deref() == Ok("1");

    let mut errors: Vec<String> = Vec::new();

    match load_base_from_git(&root, REVIEW_LOG_TOML_PATH) {
        Ok(GitBase::Present { log: base, .. }) => {
            let bead_statuses = load_bead_statuses(&root).expect("load .beads/issues.jsonl");
            for v in check_append_only(&base, &current, &root, &bead_statuses) {
                errors.push(v.to_string());
            }
        }
        Ok(GitBase::AbsentAtBase { base_rev }) => {
            if require_git {
                errors.push(format!(
                    "FROB_REVIEW_LOG_REQUIRE_GIT=1 but {REVIEW_LOG_TOML_PATH} was absent at {base_rev}"
                ));
            } else {
                eprintln!(
                    "review_log_clean_tree: {REVIEW_LOG_TOML_PATH} absent at {base_rev} (initial introduction)"
                );
            }
        }
        Err(ReviewLogError::GitUnavailable(msg)) => {
            if require_git {
                errors.push(format!(
                    "FROB_REVIEW_LOG_REQUIRE_GIT=1 but git is unavailable: {msg}"
                ));
            } else {
                eprintln!(
                    "review_log_clean_tree: SKIP append-only git check (archive/snapshot checkout without .git): {msg}"
                );
            }
        }
        Err(err) => {
            errors.push(format!(
                "failed to load git base for {REVIEW_LOG_TOML_PATH}: {err}"
            ));
        }
    }

    for v in validate_round_counts(&current) {
        errors.push(v.to_string());
    }
    for v in validate_initial_inventory(&current) {
        errors.push(v.to_string());
    }

    let expected_md = current.render_markdown();
    let actual_md = fs::read_to_string(root.join(REVIEW_LOG_MD_PATH))
        .expect("read docs/provenance/REVIEW_LOG.md");
    if actual_md != expected_md {
        errors.push(
            "docs/provenance/REVIEW_LOG.md out of sync with docs/provenance/review_log.toml"
                .to_owned(),
        );
    }

    assert!(
        errors.is_empty(),
        "review_log clean-tree check failed:\n{}",
        errors.join("\n")
    );
}

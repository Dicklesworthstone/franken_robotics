#![deny(unsafe_code)]

//! Unit and conformance tests for the specification provenance record and append-only
//! review log (`N00-05`, §0.6, Appendix K).
//!
//! Run as `cargo test -p frob-conformance --test review_log`.
//! Supports `FROB_REVIEW_LOG_ROOT=<dir>` for scratch clones in `scripts/e2e/review_log.sh`.
//! Never deletes files or directories (COMMON.md 9b).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::external_review::{
    EXTERNAL_REVIEW_SCHEMA, ExternalDisposition, ExternalFinding, ExternalFindingStatus,
    ExternalReview, ExternalSeverity, RULE_APPLIED_REF_MISSING, RULE_DISPOSITION_MISSING,
    RULE_INDEPENDENCE_MISSING, RULE_MATERIAL_DIGEST_INVALID, RULE_MATERIAL_DIGEST_MISSING,
    RULE_ROUND_LINK_INVALID, RULE_STOP_RULE_MISMATCH, review_complete,
    validate_against_review_log as validate_external_against_review_log,
    validate_counts_and_control, validate_dispositions, validate_external_review,
    validate_independence, validate_material_digests,
};
use frob_conformance::late_review::{
    BLOCKED_BY_REVIEW_LABEL, BeadState, EXPECTED_MECHANISM_COUNT, FindingDisposition,
    FindingStatus, LATE_REVIEW_SCHEMA, LATE_REVIEW_TOML_PATH, LateFinding, LateReview,
    RULE_CRITICAL_ON_READY_BEAD, RULE_MECHANISM_MISSING, RULE_RECOMPUTE_MISMATCH_UNRECORDED,
    RULE_RECOMPUTE_MISSING, RULE_VERDICT_INCONSISTENT, RecomputeCounts, ReviewPass, Severity,
    Verdict, load_bead_states, validate_against_review_log, validate_critical_findings_block_ready,
    validate_recompute_counts, validate_sixty_six_mechanisms,
};
use frob_conformance::review_log::{
    ASTRA_PLAN_DOC, DeltaClassification, DeltaDisposition, DeltaFinding, DeltaHunkKind,
    DischargeRecord, GitBase, NEON_PLAN_DOC, REVIEW_LOG_MD_PATH, REVIEW_LOG_SCHEMA,
    REVIEW_LOG_TOML_PATH, RULE_COUNTS_INCONSISTENT, RULE_DELTA_COUNTS_MISMATCH,
    RULE_DELTA_DISPOSITION_INVALID, RULE_DELTA_RANGE_INVALID, RULE_DELTA_RECOMPUTE_MISSING,
    RULE_DISCHARGE_INVALID, RULE_INTEGRATED_REV_MISMATCH, RULE_ITEM_REMOVED, RULE_ROUND_EDITED,
    RULE_ROUND_ORDER, RULE_STANDING_DISCHARGED, ReviewLog, ReviewLogError,
    STANDING_MITIGATION_REASON, check_append_only, load_base_from_git, load_bead_statuses,
    validate_delta_rounds, validate_initial_inventory, validate_round_counts,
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
    let max_n = base.rounds.iter().map(|r| r.n).max().unwrap_or(0);
    let next_n = max_n + 1;
    let mut extended = String::from_utf8(raw_bytes).expect("utf-8");
    let marker = "\n[[not_happened]]";
    let pos = extended
        .find(marker)
        .expect("review_log.toml must contain [[not_happened]]");
    let appended_round = format!(
        "\n[[round]]\n\
n = {next_n}\n\
date = \"2026-12-01\"\n\
examined = \"External review pass (N00-30)\"\n\
by = \"External reviewer\"\n\
findings = \"0 critical, 1 major, 2 minor\"\n\
changed = \"Three clarifications applied\"\n"
    );
    extended.insert_str(pos, &appended_round);

    let current = ReviewLog::from_bytes(extended.as_bytes()).expect("appended round must parse");
    assert_eq!(current.rounds.len(), base.rounds.len() + 1);
    assert_eq!(current.round(next_n).expect("appended round").n, next_n);

    let violations = check_append_only(&base, &current, &repo_root(), &BTreeMap::new());
    assert!(
        violations.is_empty(),
        "appending round {next_n} must pass append-only check, got {violations:?}"
    );

    // Also verify appending round 14 onto the 13-round baseline directly.
    let mut base_13 = base.clone();
    base_13.rounds.retain(|r| r.n <= 13);
    base_13.raw_rounds.retain(|&n, _| n <= 13);
    base_13.delta_rounds.clear();
    let v14 = check_append_only(&base_13, &base, &repo_root(), &BTreeMap::new());
    assert!(
        v14.is_empty(),
        "appending round 14 onto the 13-round baseline must pass, got {v14:?}"
    );

    // Non-increasing new round number must be rejected.
    let mut bad_order = base.clone();
    bad_order.rounds.push(frob_conformance::review_log::Round {
        n: max_n,
        date: "2026-12-01".to_owned(),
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
#[allow(clippy::print_stderr)]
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
    for v in validate_delta_rounds(&current) {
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

#[test]
fn delta_round_names_commit_ranges() {
    let log = ReviewLog::from_bytes(&committed_toml_bytes()).expect("review_log.toml loads");
    assert!(
        !log.delta_rounds.is_empty(),
        "review_log.toml must carry at least one N00-36 [[delta_round]] record"
    );
    let ok_v = validate_delta_rounds(&log);
    assert!(
        ok_v.is_empty(),
        "committed N00-36 delta round must pass validation, got {ok_v:?}"
    );

    let last = log.delta_rounds.last().expect("delta_round present");
    let astra = last
        .documents
        .iter()
        .find(|d| d.document == ASTRA_PLAN_DOC)
        .expect("ASTRA document range present");
    let neon = last
        .documents
        .iter()
        .find(|d| d.document == NEON_PLAN_DOC)
        .expect("NEON document range present");
    assert_eq!(astra.integrated_rev, "47e8e89");
    assert_eq!(neon.integrated_rev, "1f5703d");
    assert_eq!(astra.range, format!("47e8e89..{}", last.head));
    assert_eq!(neon.range, format!("1f5703d..{}", last.head));

    // Negative control 1: wrong range format is rejected.
    let mut bad_range = log.clone();
    bad_range.delta_rounds[0].documents[0].range = "47e8e89..deadbeef".to_owned();
    let v_range = validate_delta_rounds(&bad_range);
    assert!(
        v_range.iter().any(|v| v.rule == RULE_DELTA_RANGE_INVALID),
        "mismatched commit range must fail with {RULE_DELTA_RANGE_INVALID}, got {v_range:?}"
    );

    // Negative control 2: omitting a plan document is rejected.
    let mut missing_doc = log.clone();
    missing_doc.delta_rounds[0]
        .documents
        .retain(|d| d.document != NEON_PLAN_DOC);
    let v_missing = validate_delta_rounds(&missing_doc);
    assert!(
        v_missing.iter().any(|v| v.rule == RULE_DELTA_RANGE_INVALID),
        "omitting NEON plan doc must fail with {RULE_DELTA_RANGE_INVALID}, got {v_missing:?}"
    );
}

#[test]
fn hunk_counts_sum_by_kind_and_classification() {
    let mut log = ReviewLog::from_bytes(&committed_toml_bytes()).expect("review_log.toml loads");
    assert!(validate_delta_rounds(&log).is_empty());

    // Build a valid non-empty delta round with 1 editorial hunk + 1 non-editorial finding.
    let dr = log.delta_rounds.last_mut().expect("delta_round");
    dr.documents[0].commits_found = 1;
    dr.documents[0].doc_head = dr.head.clone();
    dr.hunks_total = 2;
    dr.by_kind.editorial = 1;
    dr.by_kind.correction_to_statement = 1;
    dr.by_classification.weaker_here = 1;
    dr.findings.push(DeltaFinding {
        document: ASTRA_PLAN_DOC.to_owned(),
        section: "§12.4".to_owned(),
        summary: "Narrowed finite-tolerance claim to bounded gain interval.".to_owned(),
        kind: DeltaHunkKind::CorrectionToStatement,
        classification: DeltaClassification::WeakerHere,
        disposition: Some(DeltaDisposition::Applied),
        disposition_ref: Some("planning/fable/beads/defs/U12/N12-41.md".to_owned()),
        recompute_record: None,
    });
    log.integrated_revisions
        .iter_mut()
        .find(|r| r.document == ASTRA_PLAN_DOC)
        .expect("ASTRA row")
        .last_revision_integrated = dr.head.clone();
    assert!(
        validate_delta_rounds(&log).is_empty(),
        "balanced 2-hunk delta round must pass, got {:?}",
        validate_delta_rounds(&log)
    );

    // Negative control 1: by_kind sum != hunks_total.
    let mut bad_kind_sum = log.clone();
    bad_kind_sum.delta_rounds.last_mut().unwrap().hunks_total = 3;
    let v1 = validate_delta_rounds(&bad_kind_sum);
    assert!(
        v1.iter().any(|v| v.rule == RULE_DELTA_COUNTS_MISMATCH),
        "hunks_total != sum(by_kind) must fail with {RULE_DELTA_COUNTS_MISMATCH}, got {v1:?}"
    );

    // Negative control 2: by_classification sum != non-editorial hunks.
    let mut bad_cls_sum = log.clone();
    bad_cls_sum
        .delta_rounds
        .last_mut()
        .unwrap()
        .by_classification
        .missing = 1;
    let v2 = validate_delta_rounds(&bad_cls_sum);
    assert!(
        v2.iter().any(|v| v.rule == RULE_DELTA_COUNTS_MISMATCH),
        "sum(by_classification) != non-editorial must fail with {RULE_DELTA_COUNTS_MISMATCH}, got {v2:?}"
    );

    // Negative control 3: weaker-here finding missing disposition is rejected.
    let mut missing_disp = log.clone();
    missing_disp.delta_rounds.last_mut().unwrap().findings[0].disposition = None;
    let v3 = validate_delta_rounds(&missing_disp);
    assert!(
        v3.iter().any(|v| v.rule == RULE_DELTA_DISPOSITION_INVALID),
        "missing disposition on weaker-here finding must fail with {RULE_DELTA_DISPOSITION_INVALID}, got {v3:?}"
    );
}

#[test]
fn number_correction_requires_recompute_record() {
    let mut log = ReviewLog::from_bytes(&committed_toml_bytes()).expect("review_log.toml loads");
    let dr = log.delta_rounds.last_mut().expect("delta_round");
    dr.documents[1].commits_found = 1;
    dr.documents[1].doc_head = dr.head.clone();
    dr.hunks_total = 1;
    dr.by_kind.correction_to_number = 1;
    dr.by_classification.weaker_here = 1;
    dr.findings.push(DeltaFinding {
        document: NEON_PLAN_DOC.to_owned(),
        section: "§19.2".to_owned(),
        summary: "Planted change to known-answer tolerance threshold.".to_owned(),
        kind: DeltaHunkKind::CorrectionToNumber,
        classification: DeltaClassification::WeakerHere,
        disposition: Some(DeltaDisposition::Applied),
        disposition_ref: Some("planning/fable/beads/defs/U19/N19-01.md".to_owned()),
        recompute_record: None,
    });
    log.integrated_revisions
        .iter_mut()
        .find(|r| r.document == NEON_PLAN_DOC)
        .expect("NEON row")
        .last_revision_integrated = dr.head.clone();

    // Negative control: carrying a correction-to-number without recompute_record must fail.
    let v_no_recomp = validate_delta_rounds(&log);
    assert!(
        v_no_recomp
            .iter()
            .any(|v| v.rule == RULE_DELTA_RECOMPUTE_MISSING),
        "correction-to-number without recompute_record must fail with {RULE_DELTA_RECOMPUTE_MISSING}, got {v_no_recomp:?}"
    );

    // Supplying an independent recomputation record satisfies AC3.
    log.delta_rounds.last_mut().unwrap().findings[0].recompute_record =
        Some("tools/oracle/recompute/n00_36_neon_19_2.py: exact rational check PASS".to_owned());
    let v_ok = validate_delta_rounds(&log);
    assert!(
        v_ok.is_empty(),
        "correction-to-number with recompute_record must pass, got {v_ok:?}"
    );
}

#[test]
fn integrated_revision_table_matches_last_delta_round() {
    let log = ReviewLog::from_bytes(&committed_toml_bytes()).expect("review_log.toml loads");
    let last = log.delta_rounds.last().expect("delta_round present");
    assert_eq!(log.integrated_revisions.len(), 2);
    for doc in &last.documents {
        let row = log
            .integrated_revisions
            .iter()
            .find(|r| r.document == doc.document)
            .expect("matching integrated_revision row");
        assert_eq!(row.last_revision_integrated, doc.doc_head);
        assert_eq!(row.examined_head, last.head);
        assert_eq!(row.examined_date, last.date);
        assert_eq!(row.round, last.round);
    }

    // Negative control: stale integrated_revision head is rejected.
    let mut stale = log.clone();
    stale.integrated_revisions[0].examined_head = "0000000".to_owned();
    let v_stale = validate_delta_rounds(&stale);
    assert!(
        v_stale
            .iter()
            .any(|v| v.rule == RULE_INTEGRATED_REV_MISMATCH),
        "stale integrated_revision table must fail with {RULE_INTEGRATED_REV_MISMATCH}, got {v_stale:?}"
    );
}

fn late_review_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_LATE_REVIEW_ROOT") {
        return PathBuf::from(ov);
    }
    if let Some(ov) = env::var_os("FROB_REVIEW_LOG_ROOT") {
        let p = PathBuf::from(ov);
        if p.join(LATE_REVIEW_TOML_PATH).is_file() {
            return p;
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/frob-conformance sits two levels below repo root")
        .to_path_buf()
}

#[test]
fn sixty_six_mechanisms_have_records() {
    let root = late_review_root();
    let lr = LateReview::load(&root).expect("docs/provenance/late_review.toml must load");
    assert_eq!(lr.schema, LATE_REVIEW_SCHEMA);
    assert_eq!(
        lr.records.len(),
        EXPECTED_MECHANISM_COUNT * 2,
        "expected 66 math + 66 coherence records = 132, found {}",
        lr.records.len()
    );
    let math_count = lr
        .records
        .iter()
        .filter(|r| r.pass == ReviewPass::Math)
        .count();
    let coh_count = lr
        .records
        .iter()
        .filter(|r| r.pass == ReviewPass::Coherence)
        .count();
    assert_eq!(math_count, EXPECTED_MECHANISM_COUNT);
    assert_eq!(coh_count, EXPECTED_MECHANISM_COUNT);

    let v_mechs = validate_sixty_six_mechanisms(&lr);
    assert!(
        v_mechs.is_empty(),
        "committed late_review.toml failed 66-mechanism completeness check: {v_mechs:?}"
    );

    let log = ReviewLog::load(&root).expect("load docs/provenance/review_log.toml");
    let v_rounds = validate_against_review_log(&lr, &log);
    assert!(
        v_rounds.is_empty(),
        "review_log.toml N00-32 rounds out of sync with late_review.toml: {v_rounds:?}"
    );

    // Negative control: omitting one mechanism from a pass fails with RULE_MECHANISM_MISSING.
    let mut dropped = lr.clone();
    dropped.records.pop();
    let v_drop = validate_sixty_six_mechanisms(&dropped);
    assert!(
        v_drop.iter().any(|v| v.rule == RULE_MECHANISM_MISSING),
        "omitting a mechanism must fail with {RULE_MECHANISM_MISSING}, got {v_drop:?}"
    );

    // Verify LIM-03 discharge succeeds cleanly once N00-32 closes in .beads/issues.jsonl.
    let mut discharged_log = log.clone();
    discharged_log
        .limits
        .iter_mut()
        .find(|i| i.id == "LIM-03")
        .expect("LIM-03 must exist in review_log.toml")
        .discharged_by = Some(DischargeRecord {
        bead: "N00-32".to_owned(),
        artifact: LATE_REVIEW_TOML_PATH.to_owned(),
        date: "2026-12-19".to_owned(),
    });
    let mut closed_map = BTreeMap::new();
    closed_map.insert("N00-32".to_owned(), "closed".to_owned());
    let v_dis = check_append_only(&log, &discharged_log, &root, &closed_map);
    assert!(
        v_dis.is_empty(),
        "discharging LIM-03 with closed N00-32 and docs/provenance/late_review.toml must pass, got {v_dis:?}"
    );
    let md = discharged_log.render_markdown();
    assert!(
        md.contains("### Discharged") && md.contains("LIM-03"),
        "rendered REVIEW_LOG.md must show LIM-03 under Discharged"
    );
}

#[test]
fn record_has_recompute_counts() {
    let root = late_review_root();
    let lr = LateReview::load(&root).expect("load docs/provenance/late_review.toml");

    let v_ok = validate_recompute_counts(&lr);
    assert!(
        v_ok.is_empty(),
        "committed late_review.toml failed recompute-count invariants: {v_ok:?}"
    );

    // Negative control 1: omitting values_recomputed fails with RULE_RECOMPUTE_MISSING.
    let mut missing = lr.clone();
    missing.records[0].values_recomputed = None;
    let v_miss = validate_recompute_counts(&missing);
    assert!(
        v_miss.iter().any(|v| v.rule == RULE_RECOMPUTE_MISSING),
        "omitting values_recomputed must fail with {RULE_RECOMPUTE_MISSING}, got {v_miss:?}"
    );

    // Negative control 2: mismatch > recorded findings and clean verdict both fail.
    let mut unrecorded = lr.clone();
    unrecorded.records[0].findings.clear();
    unrecorded.records[0].verdict = Verdict::Clean;
    unrecorded.records[0].values_recomputed = Some(RecomputeCounts {
        count: 5,
        mismatches: 1,
    });
    let v_unrec = validate_recompute_counts(&unrecorded);
    assert!(
        v_unrec
            .iter()
            .any(|v| v.rule == RULE_RECOMPUTE_MISMATCH_UNRECORDED),
        "unrecorded mismatch must fail with {RULE_RECOMPUTE_MISMATCH_UNRECORDED}, got {v_unrec:?}"
    );
    assert!(
        v_unrec.iter().any(|v| v.rule == RULE_VERDICT_INCONSISTENT),
        "clean verdict with mismatch must fail with {RULE_VERDICT_INCONSISTENT}, got {v_unrec:?}"
    );
}

#[test]
fn critical_finding_blocks_ready_label() {
    let root = late_review_root();
    let lr = LateReview::load(&root).expect("load docs/provenance/late_review.toml");
    let bead_states = load_bead_states(&root).expect("load .beads/issues.jsonl");

    // Committed tree must have zero open critical findings on any ready bead.
    let v_clean = validate_critical_findings_block_ready(&lr, &bead_states);
    assert!(
        v_clean.is_empty(),
        "open critical finding found on a ready bead lacking `{BLOCKED_BY_REVIEW_LABEL}`: {v_clean:?}"
    );

    // Negative control: an open critical finding on an open bead lacking `blocked-by-review` fails.
    // The controls below judge the planted finding alone against a one-bead synthetic state, so the
    // committed log's own open critical findings (already checked above against the real bead
    // states) are left out of the planted copy.
    let mut planted = lr.clone();
    for rec in &mut planted.records {
        rec.findings
            .retain(|f| f.severity != Severity::Critical || f.status != FindingStatus::Open);
    }
    let target_bead = planted.records[0].beads[0].clone();
    planted.records[0].verdict = Verdict::Findings;
    planted.records[0].findings.push(LateFinding {
        id: "LR-PLANT-CRIT-01".to_owned(),
        severity: Severity::Critical,
        location: format!("{target_bead} formula"),
        bead: target_bead.clone(),
        statement: "Planted critical sign error for negative control".to_owned(),
        evidence: "Independent recomputation produced opposite sign".to_owned(),
        replacement: "Restore positive sign in governing equation".to_owned(),
        disposition: FindingDisposition::Deferred,
        disposition_ref: target_bead.clone(),
        status: FindingStatus::Open,
    });

    let mut synth_beads = BTreeMap::new();
    synth_beads.insert(
        target_bead.clone(),
        BeadState {
            key: target_bead.clone(),
            status: "open".to_owned(),
            labels: BTreeSet::from(["m3".to_owned(), "solid".to_owned()]),
            unmet_blockers: 0,
        },
    );

    let v_blocked = validate_critical_findings_block_ready(&planted, &synth_beads);
    assert!(
        v_blocked
            .iter()
            .any(|v| v.rule == RULE_CRITICAL_ON_READY_BEAD && v.subject.contains(&target_bead)),
        "open critical finding on ready bead must fail with {RULE_CRITICAL_ON_READY_BEAD}, got {v_blocked:?}"
    );

    // Positive control 1: adding `blocked-by-review` clears the violation.
    synth_beads
        .get_mut(&target_bead)
        .expect("target bead")
        .labels
        .insert(BLOCKED_BY_REVIEW_LABEL.to_owned());
    let v_labeled = validate_critical_findings_block_ready(&planted, &synth_beads);
    assert!(
        v_labeled.is_empty(),
        "bead carrying `{BLOCKED_BY_REVIEW_LABEL}` must pass critical-finding check, got {v_labeled:?}"
    );

    // Positive control 2: closing the finding clears the violation even when bead is ready.
    synth_beads
        .get_mut(&target_bead)
        .expect("target bead")
        .labels
        .remove(BLOCKED_BY_REVIEW_LABEL);
    planted.records[0]
        .findings
        .last_mut()
        .expect("planted finding")
        .status = FindingStatus::Closed;
    let v_closed = validate_critical_findings_block_ready(&planted, &synth_beads);
    assert!(
        v_closed.is_empty(),
        "closed critical finding must not block ready bead, got {v_closed:?}"
    );
}

fn synthetic_clean_external_review(base: &ExternalReview) -> ExternalReview {
    let mut clean = base.clone();
    clean
        .rounds
        .retain(|r| matches!(r.code.as_str(), "A" | "B" | "C"));
    for round in &mut clean.rounds {
        round.findings.clear();
        round.counts.critical = 0;
        round.counts.major = 0;
        round.counts.minor = 0;
        round.stop_rule_met = true;
    }
    clean
}

#[test]
fn round_has_material_digests() {
    let root = repo_root();
    let ext = ExternalReview::load(&root).expect("docs/provenance/external_review.toml must load");
    assert_eq!(ext.schema, EXTERNAL_REVIEW_SCHEMA);
    assert!(
        validate_material_digests(&ext).is_empty(),
        "committed external_review.toml failed material digest check: {:?}",
        validate_material_digests(&ext)
    );
    assert!(
        validate_external_review(&ext).is_empty(),
        "committed external_review.toml failed structural checks: {:?}",
        validate_external_review(&ext)
    );
    let log = ReviewLog::load(&root).expect("load docs/provenance/review_log.toml");
    let link_v = validate_external_against_review_log(&ext, &log);
    assert!(
        link_v.is_empty(),
        "review_log.toml Rounds 25..28 out of sync with external_review.toml: {link_v:?}"
    );

    // Negative control 1: empty material list fails with RULE_MATERIAL_DIGEST_MISSING.
    let mut empty_mats = ext.clone();
    empty_mats.rounds[0].materials.clear();
    let v_empty = validate_material_digests(&empty_mats);
    assert!(
        v_empty
            .iter()
            .any(|v| v.rule == RULE_MATERIAL_DIGEST_MISSING),
        "empty material list must fail with {RULE_MATERIAL_DIGEST_MISSING}, got {v_empty:?}"
    );

    // Negative control 2: malformed digest fails with RULE_MATERIAL_DIGEST_INVALID.
    let mut bad_hex = ext;
    bad_hex.rounds[0].materials[0].sha256 = "not-a-sha256".to_owned();
    let v_bad = validate_material_digests(&bad_hex);
    assert!(
        v_bad.iter().any(|v| v.rule == RULE_MATERIAL_DIGEST_INVALID),
        "malformed sha256 must fail with {RULE_MATERIAL_DIGEST_INVALID}, got {v_bad:?}"
    );
}

#[test]
fn finding_without_disposition_fails() {
    let ext = ExternalReview::load(&repo_root()).expect("load external_review.toml");
    assert!(
        validate_dispositions(&ext).is_empty(),
        "committed external_review.toml has undispositioned findings: {:?}",
        validate_dispositions(&ext)
    );

    let mut missing = ext;
    missing.rounds[0].findings[0].disposition = None;
    let violations = validate_dispositions(&missing);
    assert!(
        violations
            .iter()
            .any(|v| v.rule == RULE_DISPOSITION_MISSING),
        "finding without disposition must fail with {RULE_DISPOSITION_MISSING}, got {violations:?}"
    );
    assert!(
        !review_complete(&missing),
        "finding without disposition must keep review_complete() false"
    );
}

#[test]
fn critical_finding_open_blocks() {
    let ext = ExternalReview::load(&repo_root()).expect("load external_review.toml");
    // All 51 critical findings from Rounds A-C have been applied and closed with tracker/commit
    // references (br comments 6760 & 6891 on frob-n00-30-71en, ADR-TENFOLD-01, dfadf054).
    assert_eq!(
        ext.open_critical_count(),
        0,
        "all 51 critical findings in committed external_review.toml must be closed"
    );
    // Reopening a single critical finding on the committed log must increment open_critical_count
    // and keep review_complete() false.
    let mut reopened = ext.clone();
    reopened.rounds[0].findings[0].status = ExternalFindingStatus::Open;
    assert_eq!(reopened.open_critical_count(), 1);
    assert!(
        !review_complete(&reopened),
        "reopened critical finding must keep review_complete() false"
    );

    // Positive control: synthetic clean Rounds A, B, C meeting the stop rule complete cleanly.
    let clean = synthetic_clean_external_review(&ext);
    assert!(
        review_complete(&clean),
        "synthetic clean external review must report review_complete() == true"
    );

    // Negative control (N00-30 test plan): a synthetic log with one open critical finding
    // makes review_complete() false.
    let mut one_crit = clean;
    one_crit.rounds[0].counts.critical = 1;
    one_crit.rounds[0].stop_rule_met = false;
    one_crit.rounds[0].findings.push(ExternalFinding {
        id: "SYNTH-CRIT-01".to_owned(),
        severity: ExternalSeverity::Critical,
        location: "BET-14 Technical approach".to_owned(),
        bead: "BET-14".to_owned(),
        bead_status_at_review: "open".to_owned(),
        statement: "Planted open critical finding for N00-30 negative control".to_owned(),
        evidence: "Recomputation witness".to_owned(),
        replacement: "Fix formula".to_owned(),
        disposition: Some(ExternalDisposition::Deferred),
        disposition_ref: "lead-staging:BET-14 (M0)".to_owned(),
        status: ExternalFindingStatus::Open,
    });
    assert!(
        !review_complete(&one_crit),
        "synthetic log with one open critical finding must make review_complete() false"
    );
}

#[test]
fn applied_finding_needs_change_reference() {
    let ext = ExternalReview::load(&repo_root()).expect("load external_review.toml");
    let mut clean = synthetic_clean_external_review(&ext);
    clean.rounds[0].counts.minor = 1;
    clean.rounds[0].findings.push(ExternalFinding {
        id: "SYNTH-APP-01".to_owned(),
        severity: ExternalSeverity::Minor,
        location: "N00-17".to_owned(),
        bead: "N00-17".to_owned(),
        bead_status_at_review: "closed".to_owned(),
        statement: "Applied clarification".to_owned(),
        evidence: "Verified wording".to_owned(),
        replacement: "Updated wording".to_owned(),
        disposition: Some(ExternalDisposition::Applied),
        disposition_ref: String::new(),
        status: ExternalFindingStatus::Closed,
    });

    let v_missing = validate_dispositions(&clean);
    assert!(
        v_missing
            .iter()
            .any(|v| v.rule == RULE_APPLIED_REF_MISSING && v.subject == "SYNTH-APP-01"),
        "applied finding without change reference must fail with {RULE_APPLIED_REF_MISSING}, got {v_missing:?}"
    );
    assert!(!review_complete(&clean));

    clean.rounds[0].findings[0].disposition_ref = "commit:154015c7".to_owned();
    assert!(
        validate_dispositions(&clean).is_empty(),
        "applied finding with non-empty change reference must pass"
    );
    assert!(review_complete(&clean));
}

#[test]
fn independence_statement_present() {
    let ext = ExternalReview::load(&repo_root()).expect("load external_review.toml");
    assert!(
        validate_independence(&ext).is_empty(),
        "committed external_review.toml failed independence checks: {:?}",
        validate_independence(&ext)
    );

    let mut missing = ext.clone();
    missing.rounds[1].independence_statement = "Independent reviewer checked math.".to_owned();
    let v = validate_independence(&missing);
    assert!(
        v.iter()
            .any(|x| x.rule == RULE_INDEPENDENCE_MISSING && x.subject == "round:B"),
        "independence statement omitting author or non-authorship must fail with {RULE_INDEPENDENCE_MISSING}, got {v:?}"
    );
    assert!(!review_complete(&missing));
}

#[test]
fn stop_rule_flag_cannot_contradict_round_counts() {
    let ext = ExternalReview::load(&repo_root()).expect("load external_review.toml");

    // Forging stop_rule_met = true on initial Rounds A..C (which have critical > 0 and major > 3)
    // must fail with RULE_STOP_RULE_MISMATCH and keep review_complete() false.
    let mut forged = ext.clone();
    for round in &mut forged.rounds {
        round.stop_rule_met = true;
    }
    let v_forged = validate_counts_and_control(&forged);
    assert!(
        v_forged.iter().any(|v| v.rule == RULE_STOP_RULE_MISMATCH),
        "forged stop_rule_met=true must fail with {RULE_STOP_RULE_MISMATCH}, got {v_forged:?}"
    );
    assert!(
        !review_complete(&forged),
        "forged stop_rule_met=true must never satisfy review_complete()"
    );

    // Closing every finding does not change what the rounds found, and so neither their flags.
    let mut all_closed = ext.clone();
    for finding in all_closed.rounds.iter_mut().flat_map(|r| &mut r.findings) {
        finding.status = ExternalFindingStatus::Closed;
    }
    assert!(
        !validate_counts_and_control(&all_closed)
            .iter()
            .any(|v| v.rule == RULE_STOP_RULE_MISMATCH)
    );
    assert!(!review_complete(&all_closed));

    // Conversely, marking stop_rule_met = false on a clean round also fails RULE_STOP_RULE_MISMATCH.
    let mut clean = synthetic_clean_external_review(&ext);
    clean.rounds[0].stop_rule_met = false;
    let v_false = validate_counts_and_control(&clean);
    assert!(
        v_false.iter().any(|v| v.rule == RULE_STOP_RULE_MISMATCH),
        "stop_rule_met=false on clean round must fail with {RULE_STOP_RULE_MISMATCH}, got {v_false:?}"
    );
    assert!(!review_complete(&clean));
}

#[test]
fn repeated_round_stands_in_for_initial_run_without_hiding_open_criticals() {
    let ext = ExternalReview::load(&repo_root()).expect("load external_review.toml");
    assert!(
        !review_complete(&ext),
        "committed log without repeat rounds or owner decision must remain incomplete"
    );

    // Append clean repeated runs of Rounds A, B, and C with strictly higher review_log_round.
    let mut with_repeats = ext.clone();
    let base_next = with_repeats
        .rounds
        .iter()
        .map(|r| r.review_log_round)
        .max()
        .unwrap_or(0)
        + 1;
    for (offset, code) in ["A", "B", "C"].iter().enumerate() {
        let mut repeat = ext
            .rounds
            .iter()
            .find(|r| r.code == *code)
            .expect("initial required round")
            .clone();
        repeat.review_log_round = base_next + offset as u32;
        repeat.findings.clear();
        repeat.counts.critical = 0;
        repeat.counts.major = 0;
        repeat.counts.minor = 0;
        repeat.stop_rule_met = true;
        with_repeats.rounds.push(repeat);
    }
    // The same text read once more is no repeat.
    let same_text = validate_counts_and_control(&with_repeats);
    assert_eq!(same_text.len(), 3, "{same_text:?}");
    assert!(same_text.iter().all(|v| v.rule == RULE_ROUND_LINK_INVALID));
    assert!(!review_complete(&with_repeats));
    for repeat in with_repeats.rounds.iter_mut().rev().take(3) {
        repeat.materials[0].sha256 = "5".repeat(64);
    }
    assert!(
        validate_external_review(&with_repeats).is_empty(),
        "valid repeated rounds failed validation: {:?}",
        validate_external_review(&with_repeats)
    );
    assert!(
        review_complete(&with_repeats),
        "clean repeated rounds A/B/C with zero open criticals must complete review"
    );

    // Reopening a single critical finding in the initial Round A must STILL block review_complete().
    let mut reopened = with_repeats.clone();
    reopened.rounds[0].findings[0].status = ExternalFindingStatus::Open;
    assert_eq!(reopened.open_critical_count(), 1);
    assert!(
        !review_complete(&reopened),
        "open critical in initial run must still block review_complete() even after a clean repeat"
    );

    // A repeated round whose review_log_round does not exceed its predecessor fails RULE_ROUND_LINK_INVALID.
    let mut bad_order = with_repeats;
    if let Some(last) = bad_order.rounds.last_mut() {
        last.review_log_round = 1;
    }
    let v_order = validate_counts_and_control(&bad_order);
    assert!(
        v_order.iter().any(|v| v.rule == RULE_ROUND_LINK_INVALID),
        "non-monotonic repeated round must fail with {RULE_ROUND_LINK_INVALID}, got {v_order:?}"
    );
    assert!(!review_complete(&bad_order));
}

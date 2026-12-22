#![deny(unsafe_code)]

//! Unit, history, crate-map, and citation-resolution tests for `N00-03`
//! (`registries/identifiers.toml`, `registries/subsystems.toml`, §0.3, §0.5, `INV-GAUNT-07`).
//!
//! Run as `cargo test -p frob-conformance --test identifiers`.
//! Supports:
//! - `FROB_IDS_ROOT=<dir>`: inspect an alternate repository root (used by `scripts/e2e/identifiers.sh`).
//! - `FROB_IDS_SINCE=<rev>`: inspect every consecutive commit pair from `<rev>` to `HEAD`.
//! - `FROB_IDS_REQUIRE_GIT=1`: fail if `.git` history is unavailable instead of snapshot mode.
//! - `FROB_IDS_STRICT_CITATIONS=1`: require all citation series (including `GATE-`, `FROB-REF-`, `KA-`, `CX-`) to resolve strictly.
//!
//! Never deletes files or directories (COMMON.md 9b).

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::identifiers::{
    CitationStrictness, HistoryMode, IDENTIFIERS_PATH, IDENTIFIERS_SCHEMA, IdentifiersRegistry,
    SUBSYSTEMS_PATH, SUBSYSTEMS_SCHEMA, SubsystemsRegistry, TombstoneRow, ViolationKind,
    check_repo_history, check_workspace_crate_map, diff_records, extract_registry_records,
    scan_citations, validate_identifier,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn checkout_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/frob-conformance sits two levels below repo root")
        .to_path_buf()
}

fn subject_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_IDS_ROOT") {
        return PathBuf::from(ov);
    }
    checkout_root()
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
        "frob-n00-03-identifiers-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch directory");
    dir
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .arg("--no-optional-locks")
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
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn init_scratch_git_repo(label: &str) -> PathBuf {
    let repo = scratch_dir(label);
    let src = checkout_root();
    fs::create_dir_all(repo.join("registries")).expect("mkdir registries");
    fs::create_dir_all(repo.join("crates/frob-conformance/registry"))
        .expect("mkdir conformance registry");
    fs::copy(src.join(IDENTIFIERS_PATH), repo.join(IDENTIFIERS_PATH)).expect("copy identifiers");
    fs::copy(src.join(SUBSYSTEMS_PATH), repo.join(SUBSYSTEMS_PATH)).expect("copy subsystems");
    fs::copy(
        src.join("registries/gates.toml"),
        repo.join("registries/gates.toml"),
    )
    .expect("copy gates");
    fs::copy(
        src.join("registries/refusals.toml"),
        repo.join("registries/refusals.toml"),
    )
    .expect("copy refusals");
    fs::copy(
        src.join("crates/frob-conformance/registry/controls.toml"),
        repo.join("crates/frob-conformance/registry/controls.toml"),
    )
    .expect("copy controls");
    fs::write(
        repo.join("crates/frob-conformance/registry/known_answers.toml"),
        "# synthetic\nschema = \"frob.gauntlet.known-answers/1\"\n\n\
         [[known_answer]]\nid = \"KA-001\"\ncase = \"unit mass\"\ntruth = \"1.0\"\n\n\
         [[known_answer]]\nid = \"KA-002\"\ncase = \"double mass\"\ntruth = \"2.0\"\n",
    )
    .expect("write known_answers");

    run_git(&repo, &["init", "-q"]);
    run_git(&repo, &["config", "user.name", "frob-test"]);
    run_git(
        &repo,
        &["config", "user.email", "test@franken-robotics.local"],
    );
    run_git(&repo, &["add", "."]);
    run_git(
        &repo,
        &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "base"],
    );
    repo
}

#[test]
fn registries_valid_and_exact_counts() {
    let root = checkout_root();
    let ids = IdentifiersRegistry::load(&root).expect("registries/identifiers.toml must load");
    let subs = SubsystemsRegistry::load(&root).expect("registries/subsystems.toml must load");

    assert_eq!(ids.schema, IDENTIFIERS_SCHEMA);
    assert_eq!(subs.schema, SUBSYSTEMS_SCHEMA);
    assert_eq!(
        ids.series.len(),
        30,
        "prefix table must contain all 30 series from N00-03"
    );
    assert_eq!(
        subs.subsystems.len(),
        23,
        "subsystem table must contain all 23 subsystems from N00-03"
    );
    assert_eq!(subs.chapter_codes.len(), 6);
    assert_eq!(subs.admission_codes.len(), 15);
}

#[test]
fn removed_without_tombstone() {
    let subs = SubsystemsRegistry::load(&checkout_root()).expect("load subsystems");
    let base_toml = b"# synthetic\nschema = \"frob.gates/1\"\n\n\
        [[gate]]\nid = \"GATE-GAUNT-01\"\nclaim = \"known-answer\"\nclaim_id = \"INV-GAUNT-02\"\nsection = \"38.15\"\nthreshold = \"t1\"\nmilestone = \"M0\"\n\n\
        [[gate]]\nid = \"GATE-GAUNT-05\"\nclaim = \"known-answer\"\nclaim_id = \"INV-GAUNT-01\"\nsection = \"38.15\"\nthreshold = \"t5\"\nmilestone = \"M0\"\n";
    let cur_toml = b"# synthetic\nschema = \"frob.gates/1\"\n\n\
        [[gate]]\nid = \"GATE-GAUNT-01\"\nclaim = \"known-answer\"\nclaim_id = \"INV-GAUNT-02\"\nsection = \"38.15\"\nthreshold = \"t1\"\nmilestone = \"M0\"\n";

    let base = extract_registry_records("registries/gates.toml", base_toml).expect("parse base");
    let cur = extract_registry_records("registries/gates.toml", cur_toml).expect("parse cur");
    let v = diff_records(
        "registries/gates.toml",
        &base,
        &cur,
        &BTreeMap::new(),
        &subs,
        true,
    );
    assert!(
        v.iter()
            .any(|x| x.kind == ViolationKind::Removed && x.id == "GATE-GAUNT-05"),
        "removing GATE-GAUNT-05 without tombstone must fail with removed, got {v:?}"
    );
}

#[test]
fn tombstoned_removal_passes() {
    let subs = SubsystemsRegistry::load(&checkout_root()).expect("load subsystems");
    let base_toml = b"# synthetic\nschema = \"frob.gates/1\"\n\n\
        [[gate]]\nid = \"GATE-GAUNT-01\"\nclaim = \"known-answer\"\nclaim_id = \"INV-GAUNT-02\"\nsection = \"38.15\"\nthreshold = \"t1\"\nmilestone = \"M0\"\n\n\
        [[gate]]\nid = \"GATE-GAUNT-05\"\nclaim = \"known-answer\"\nclaim_id = \"INV-GAUNT-01\"\nsection = \"38.15\"\nthreshold = \"t5\"\nmilestone = \"M0\"\n";
    let cur_toml = b"# synthetic\nschema = \"frob.gates/1\"\n\n\
        [[gate]]\nid = \"GATE-GAUNT-01\"\nclaim = \"known-answer\"\nclaim_id = \"INV-GAUNT-02\"\nsection = \"38.15\"\nthreshold = \"t1\"\nmilestone = \"M0\"\n";

    let base = extract_registry_records("registries/gates.toml", base_toml).expect("parse base");
    let cur = extract_registry_records("registries/gates.toml", cur_toml).expect("parse cur");
    let mut tombs = BTreeMap::new();
    tombs.insert(
        "GATE-GAUNT-05".to_owned(),
        TombstoneRow {
            id: "GATE-GAUNT-05".to_owned(),
            retired: "2026-11-28".to_owned(),
            reason: "superseded in synthetic test".to_owned(),
            replaced_by: "GATE-GAUNT-10".to_owned(),
        },
    );
    let v = diff_records("registries/gates.toml", &base, &cur, &tombs, &subs, true);
    assert!(v.is_empty(), "tombstoned removal must pass, got {v:?}");
}

#[test]
fn redefinition_needs_amendment() {
    let subs = SubsystemsRegistry::load(&checkout_root()).expect("load subsystems");
    let base_toml = b"# synthetic\nschema = \"frob.refusals/1\"\n\n\
        [[refusal]]\ncode = \"FROB-REF-802\"\nmeaning = \"Original refusal meaning\"\nexit = 3\nretry = \"after-change\"\n";
    let edited_unamended = b"# synthetic\nschema = \"frob.refusals/1\"\n\n\
        [[refusal]]\ncode = \"FROB-REF-802\"\nmeaning = \"Silently altered meaning\"\nexit = 3\nretry = \"after-change\"\n";
    let edited_amended = b"# synthetic\nschema = \"frob.refusals/1\"\n\n\
        [[refusal]]\ncode = \"FROB-REF-802\"\nmeaning = \"Clarified meaning\"\nexit = 3\nretry = \"after-change\"\namendment = \"2026-11-28: clarified scope before M1 measurement\"\n";

    let base = extract_registry_records("registries/refusals.toml", base_toml).expect("parse base");
    let unam = extract_registry_records("registries/refusals.toml", edited_unamended)
        .expect("parse unamended");
    let amen = extract_registry_records("registries/refusals.toml", edited_amended)
        .expect("parse amended");

    let v_bad = diff_records(
        "registries/refusals.toml",
        &base,
        &unam,
        &BTreeMap::new(),
        &subs,
        true,
    );
    assert!(
        v_bad
            .iter()
            .any(|x| x.kind == ViolationKind::Redefined && x.id == "FROB-REF-802"),
        "redefinition without amendment must fail with redefined, got {v_bad:?}"
    );

    let v_ok = diff_records(
        "registries/refusals.toml",
        &base,
        &amen,
        &BTreeMap::new(),
        &subs,
        true,
    );
    assert!(
        v_ok.is_empty(),
        "redefinition with dated amendment must pass, got {v_ok:?}"
    );
}

#[test]
fn control_links_do_not_redefine_a_row() {
    let subs = SubsystemsRegistry::load(&checkout_root()).expect("load subsystems");
    let path = "crates/frob-conformance/registry/known_answers.toml";
    let row = |text: &str, nc: &str| {
        format!(
            "schema = \"frob.gauntlet.known-answers/1\"\n\n[[ka]]\nid = \"KA-014\"\n\
             truth = \"42\"\ncontrol = {{ text = \"{text}\", nc = [{nc}] }}\n"
        )
    };
    let records = |toml: String| extract_registry_records(path, toml.as_bytes()).expect("parse");
    let base = records(row("A pruned speedup", ""));

    let seeded = records(row("A pruned speedup", "\"NC-2131\""));
    let v = diff_records(path, &base, &seeded, &BTreeMap::new(), &subs, true);
    assert!(
        v.is_empty(),
        "registering a control in control.nc must not redefine the row, got {v:?}"
    );

    let reworded = records(row("A speedup measured after pruning", "\"NC-2131\""));
    let v = diff_records(path, &base, &reworded, &BTreeMap::new(), &subs, true);
    assert!(
        v.iter()
            .any(|x| x.kind == ViolationKind::Redefined && x.id == "KA-014"),
        "changing the stated control's text still redefines the row, got {v:?}"
    );
}

#[test]
fn reuse_of_tombstoned_id_rejected() {
    let subs = SubsystemsRegistry::load(&checkout_root()).expect("load subsystems");
    let base_toml = b"# synthetic\nschema = \"frob.gauntlet.known-answers/1\"\n";
    let cur_toml = b"# synthetic\nschema = \"frob.gauntlet.known-answers/1\"\n\n\
        [[known_answer]]\nid = \"KA-007\"\ncase = \"reused case\"\ntruth = \"42\"\n";
    let path = "crates/frob-conformance/registry/known_answers.toml";

    let base = extract_registry_records(path, base_toml).expect("parse base");
    let cur = extract_registry_records(path, cur_toml).expect("parse cur");
    let mut tombs = BTreeMap::new();
    tombs.insert(
        "KA-007".to_owned(),
        TombstoneRow {
            id: "KA-007".to_owned(),
            retired: "2026-11-28".to_owned(),
            reason: "retired known answer".to_owned(),
            replaced_by: "KA-008".to_owned(),
        },
    );
    let v = diff_records(path, &base, &cur, &tombs, &subs, true);
    assert!(
        v.iter()
            .any(|x| x.kind == ViolationKind::Reused && x.id == "KA-007"),
        "reintroducing tombstoned KA-007 must fail with reused, got {v:?}"
    );
}

#[test]
fn gate_code_not_in_subsystem_table() {
    let subs = SubsystemsRegistry::load(&checkout_root()).expect("load subsystems");
    let err = validate_identifier("GATE-FOO-01", &subs)
        .expect_err("GATE-FOO-01 must be rejected as unregistered gate code");
    assert!(err.contains("FOO"), "error should name FOO: {err}");
}

#[test]
fn second_gate_code_of_a_subsystem_accepted() {
    let subs = SubsystemsRegistry::load(&checkout_root()).expect("load subsystems");
    validate_identifier("GATE-FID-03", &subs).expect("GATE-FID-03 under Kinesis must pass");
    validate_identifier("GATE-SHIELD-06", &subs).expect("GATE-SHIELD-06 under Reflex must pass");
    validate_identifier("GATE-GAIT-01", &subs).expect("GATE-GAIT-01 under Reflex must pass");
    validate_identifier("GATE-QUAL-01", &subs).expect("GATE-QUAL-01 under Arena must pass");
    validate_identifier("GATE-TENFOLD-01", &subs)
        .expect("GATE-TENFOLD-01 under Gauntlet must pass");
}

#[test]
fn chapter_codes_accepted() {
    let subs = SubsystemsRegistry::load(&checkout_root()).expect("load subsystems");
    validate_identifier("GATE-WS-01", &subs).expect("GATE-WS-01 accepted");
    validate_identifier("GATE-SAFE-01", &subs).expect("GATE-SAFE-01 accepted");
    validate_identifier("OPEN-NUM-2", &subs).expect("OPEN-NUM-2 accepted");
    validate_identifier("OPEN-PROG-2", &subs).expect("OPEN-PROG-2 accepted");
    validate_identifier("GATE-PROG-SCHEDULE", &subs).expect("GATE-PROG-SCHEDULE accepted");

    assert!(
        validate_identifier("GATE-NUM-01", &subs).is_err(),
        "GATE-NUM-01 must be rejected (NUM is open-only)"
    );
    assert!(
        validate_identifier("GATE-SKEL-SCHEDULE", &subs).is_err(),
        "GATE-SKEL-SCHEDULE must be rejected (only GATE-PROG-SCHEDULE admits a name)"
    );
}

#[test]
fn gate_and_open_code_counts() {
    let subs = SubsystemsRegistry::load(&checkout_root()).expect("load subsystems");
    let gate_codes = subs.gate_codes();
    let open_codes = subs.open_question_codes();

    // 29 plan gate codes + PROG (GATE-PROG-SCHEDULE) + WSP + WM (ADR-WS-09) = 32.
    assert_eq!(
        gate_codes.len(),
        32,
        "expected 32 gate codes (29 plan + PROG + WSP + WM), got {}: {gate_codes:?}",
        gate_codes.len()
    );
    assert!(gate_codes.contains("PROG"));
    assert!(gate_codes.contains("WSP"));
    assert!(gate_codes.contains("WM"));
    assert_eq!(gate_codes.len() - 1, 31);

    // 31 plan open-question codes + WSP + WM (ADR-WS-09) = 33.
    assert_eq!(
        open_codes.len(),
        33,
        "expected 33 open-question codes (31 plan + WSP + WM), got {}: {open_codes:?}",
        open_codes.len()
    );
    for expected in ["WS", "SAFE", "NUM", "PERF", "SUITE", "PROG", "WSP", "WM"] {
        assert!(
            open_codes.contains(expected),
            "open codes must contain chapter code {expected}"
        );
    }
    assert!(!open_codes.contains("FID"));
    assert!(!open_codes.contains("QUAL"));
}

#[test]
fn control_and_core_series_patterns() {
    let subs = SubsystemsRegistry::load(&checkout_root()).expect("load subsystems");
    validate_identifier("NC-0412", &subs).expect("NC-0412 must match four-digit NC-nnnn");
    validate_identifier("DC-05", &subs).expect("DC-05 must match two-digit DC-NN");
    assert!(
        validate_identifier("NC-412", &subs).is_err(),
        "NC-412 must fail the four-digit NC-nnnn pattern"
    );

    let path = "crates/frob-conformance/registry/controls.toml";
    let base_bytes = fs::read(checkout_root().join(path)).expect("read controls.toml");
    let base = extract_registry_records(path, &base_bytes).expect("parse base controls");
    assert!(base.contains_key("NC-0412"));
    let mut cur = base.clone();
    cur.remove("NC-0412");
    let v = diff_records(path, &base, &cur, &BTreeMap::new(), &subs, true);
    assert!(
        v.iter()
            .any(|x| x.kind == ViolationKind::Removed && x.id == "NC-0412"),
        "removing NC-0412 from controls.toml without tombstone must fail with removed, got {v:?}"
    );
}

#[test]
fn crate_in_two_subsystems_rejected() {
    let root = checkout_root();
    let raw = fs::read_to_string(root.join(SUBSYSTEMS_PATH)).expect("read subsystems.toml");
    let dup = raw.replacen(
        "crates = [\"frob-actuate\"]",
        "crates = [\"frob-actuate\", \"frob-lie\"]",
        1,
    );
    assert_ne!(dup, raw);
    let dup_subs = SubsystemsRegistry::from_bytes(dup.as_bytes()).expect("parse dup subsystems");
    let errs = dup_subs
        .crate_ownership_map()
        .expect_err("frob-lie in both Marrow and Sinew must fail");
    assert!(
        errs.iter()
            .any(|v| v.kind == ViolationKind::CrateDuplicate && v.id == "frob-lie"),
        "expected CrateDuplicate for frob-lie, got {errs:?}"
    );

    // Also verify a workspace crate missing from subsystems.toml fails check_workspace_crate_map.
    let work = scratch_dir("unmapped_crate");
    fs::create_dir_all(work.join("crates/frob-orphan")).expect("mkdir orphan crate");
    fs::write(
        work.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\"]\n",
    )
    .expect("write root Cargo.toml");
    fs::write(
        work.join("crates/frob-orphan/Cargo.toml"),
        "[package]\nname = \"frob-orphan\"\nversion = \"0.0.1\"\n",
    )
    .expect("write orphan Cargo.toml");

    let real_subs = SubsystemsRegistry::load(&root).expect("load subsystems");
    let unmapped = check_workspace_crate_map(&work, &real_subs).expect("check crate map");
    assert!(
        unmapped
            .iter()
            .any(|v| v.kind == ViolationKind::CrateUnmapped && v.id == "frob-orphan"),
        "missing workspace crate frob-orphan must fail with crate-unmapped, got {unmapped:?}"
    );
}

#[test]
fn unresolved_citation_reported() {
    let src = checkout_root();
    let work = scratch_dir("unresolved_citation");
    fs::create_dir_all(work.join("registries")).expect("mkdir registries");
    fs::create_dir_all(work.join("docs")).expect("mkdir docs");

    let mut ids_text =
        fs::read_to_string(src.join(IDENTIFIERS_PATH)).expect("read identifiers.toml");
    ids_text.push_str(
        "\n[[tombstone]]\nid = \"GATE-GAUNT-98\"\nretired = \"2026-11-28\"\n\
         reason = \"retired synthetic gate\"\nreplaced_by = \"GATE-GAUNT-01\"\n",
    );
    fs::write(work.join(IDENTIFIERS_PATH), ids_text.as_bytes()).expect("write identifiers");
    fs::copy(src.join(SUBSYSTEMS_PATH), work.join(SUBSYSTEMS_PATH)).expect("copy subsystems");
    fs::copy(
        src.join("registries/gates.toml"),
        work.join("registries/gates.toml"),
    )
    .expect("copy gates");
    fs::write(
        work.join("docs/sample_note.md"),
        "# Sample note\nValid: GATE-GAUNT-01\nUnregistered: GATE-SPARK-99\nRetired: GATE-GAUNT-98\n",
    )
    .expect("write sample_note.md");

    let ids = IdentifiersRegistry::load(&work).expect("load ids");
    let subs = SubsystemsRegistry::load(&work).expect("load subs");
    let rep =
        scan_citations(&work, &ids, &subs, CitationStrictness::AllSeries).expect("scan citations");

    assert!(
        rep.violations.iter().any(|v| {
            v.kind == ViolationKind::UnresolvedCitation
                && v.id == "GATE-SPARK-99"
                && v.location == "docs/sample_note.md:3"
        }),
        "expected unresolved citation for GATE-SPARK-99 at docs/sample_note.md:3, got {:?}",
        rep.violations
    );
    assert!(
        rep.warnings.iter().any(|w| {
            w.file == "docs/sample_note.md"
                && w.line == 4
                && w.id == "GATE-GAUNT-98"
                && w.replaced_by == "GATE-GAUNT-01"
        }),
        "expected tombstone warning with replaced_by for GATE-GAUNT-98, got {:?}",
        rep.warnings
    );
}

#[test]
fn series_numbers_may_have_gaps_but_not_swaps() {
    let subs = SubsystemsRegistry::load(&checkout_root()).expect("load subsystems");
    let path = "crates/frob-conformance/registry/known_answers.toml";

    // Gaps in series numbers (KA-001, KA-005) are allowed.
    let base_toml = b"# synthetic\nschema = \"frob.gauntlet.known-answers/1\"\n\n\
        [[known_answer]]\nid = \"KA-001\"\ncase = \"free fall\"\ntruth = \"9.81\"\n\n\
        [[known_answer]]\nid = \"KA-005\"\ncase = \"harmonic\"\ntruth = \"1.00\"\n";
    let swapped_toml = b"# synthetic\nschema = \"frob.gauntlet.known-answers/1\"\n\n\
        [[known_answer]]\nid = \"KA-001\"\ncase = \"harmonic\"\ntruth = \"1.00\"\n\n\
        [[known_answer]]\nid = \"KA-005\"\ncase = \"free fall\"\ntruth = \"9.81\"\n";

    let base = extract_registry_records(path, base_toml).expect("parse base");
    let swapped = extract_registry_records(path, swapped_toml).expect("parse swapped");

    let clean = diff_records(path, &base, &base, &BTreeMap::new(), &subs, true);
    assert!(
        clean.is_empty(),
        "gaps (KA-001, KA-005) must pass: {clean:?}"
    );

    // Real lint catches the swap as `redefined` TWICE (both KA-001 and KA-005).
    let real_v = diff_records(path, &base, &swapped, &BTreeMap::new(), &subs, true);
    let redefined_ids: Vec<&str> = real_v
        .iter()
        .filter(|v| v.kind == ViolationKind::Redefined)
        .map(|v| v.id.as_str())
        .collect();
    assert_eq!(
        redefined_ids,
        vec!["KA-001", "KA-005"],
        "exchanging two KA rows must fail with redefined twice, got {real_v:?}"
    );

    // Negative control (N00-03): mutant lint comparing only identifier sets (compare_digests=false)
    // misses the swap completely — proving digest comparison is load-bearing.
    let mutant_v = diff_records(path, &base, &swapped, &BTreeMap::new(), &subs, false);
    assert!(
        mutant_v.is_empty(),
        "set-only mutant must miss the swap (negative control), got {mutant_v:?}"
    );
}

#[test]
fn base_selection() {
    let subs = SubsystemsRegistry::load(&checkout_root()).expect("load subsystems");
    let repo = init_scratch_git_repo("base_selection");
    let c1 = run_git(&repo, &["rev-parse", "HEAD"]);

    // Commit 2: remove GATE-GAUNT-05 without tombstone AND retire KA-002 with a tombstone.
    let gates_p = repo.join("registries/gates.toml");
    let gates_raw = fs::read_to_string(&gates_p).expect("read gates");
    let gates_removed = remove_toml_block(&gates_raw, "[[gate]]", "id = \"GATE-GAUNT-05\"");
    fs::write(&gates_p, gates_removed.as_bytes()).expect("write gates c2");

    let ka_p = repo.join("crates/frob-conformance/registry/known_answers.toml");
    let ka_c2 = "# synthetic\nschema = \"frob.gauntlet.known-answers/1\"\n\n\
        [[known_answer]]\nid = \"KA-001\"\ncase = \"unit mass\"\ntruth = \"1.0\"\n";
    fs::write(&ka_p, ka_c2.as_bytes()).expect("write ka c2");

    let ids_p = repo.join(IDENTIFIERS_PATH);
    let mut ids_c2 = fs::read_to_string(&ids_p).expect("read ids");
    ids_c2.push_str(
        "\n[[tombstone]]\nid = \"KA-002\"\nretired = \"2026-11-28\"\n\
         reason = \"retired in commit 2\"\nreplaced_by = \"KA-003\"\n",
    );
    fs::write(&ids_p, ids_c2.as_bytes()).expect("write ids c2");

    run_git(&repo, &["add", "."]);
    run_git(
        &repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "commit 2: remove gate, tombstone KA-002",
        ],
    );

    // (a) Clean tree at commit 2: HEAD~1 -> HEAD reports GATE-GAUNT-05 removed (KA-002 allowed).
    let rep_c2 = check_repo_history(&repo, None, &subs).expect("check c2");
    assert!(
        matches!(rep_c2.mode, HistoryMode::Checked { ref pairs } if pairs == &[("HEAD~1".to_owned(), "HEAD".to_owned())]),
        "clean tree must compare HEAD~1 -> HEAD, got {:?}",
        rep_c2.mode
    );
    assert!(
        rep_c2
            .violations
            .iter()
            .any(|v| v.kind == ViolationKind::Removed && v.id == "GATE-GAUNT-05"),
        "commit 2 removal must be reported against commit 1, got {:?}",
        rep_c2.violations
    );
    assert!(
        !rep_c2.violations.iter().any(|v| v.id == "KA-002"),
        "tombstoned KA-002 removal must pass in commit 2, got {:?}",
        rep_c2.violations
    );

    // (b) Uncommitted removal of GATE-GAUNT-08 in working tree: compares HEAD -> WORKTREE.
    let gates_uncommitted = remove_toml_block(&gates_removed, "[[gate]]", "id = \"GATE-GAUNT-08\"");
    fs::write(&gates_p, gates_uncommitted.as_bytes()).expect("write uncommitted removal");
    let rep_dirty = check_repo_history(&repo, None, &subs).expect("check dirty");
    assert!(
        matches!(rep_dirty.mode, HistoryMode::Checked { ref pairs } if pairs == &[("HEAD".to_owned(), "WORKTREE".to_owned())]),
        "dirty tree must compare HEAD -> WORKTREE, got {:?}",
        rep_dirty.mode
    );
    assert!(
        rep_dirty
            .violations
            .iter()
            .any(|v| v.kind == ViolationKind::Removed && v.id == "GATE-GAUNT-08"),
        "uncommitted removal must be reported against HEAD, got {:?}",
        rep_dirty.violations
    );

    // Restore gates to commit 2 state, then Commit 3: reintroduce tombstoned KA-002!
    fs::write(&gates_p, gates_removed.as_bytes()).expect("restore gates c2");
    let ka_c3 = "# synthetic\nschema = \"frob.gauntlet.known-answers/1\"\n\n\
        [[known_answer]]\nid = \"KA-001\"\ncase = \"unit mass\"\ntruth = \"1.0\"\n\n\
        [[known_answer]]\nid = \"KA-002\"\ncase = \"reintroduced\"\ntruth = \"9.9\"\n";
    fs::write(&ka_p, ka_c3.as_bytes()).expect("write ka c3");
    run_git(&repo, &["add", "."]);
    run_git(
        &repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "commit 3: reuse KA-002",
        ],
    );

    // (c) FROB_IDS_SINCE=c1 over all 3 commits reports BOTH commit 2 removal AND commit 3 reuse!
    let rep_since = check_repo_history(&repo, Some(&c1), &subs).expect("check since c1");
    assert!(
        rep_since
            .violations
            .iter()
            .any(|v| v.kind == ViolationKind::Removed && v.id == "GATE-GAUNT-05"),
        "FROB_IDS_SINCE must report commit 2 removal of GATE-GAUNT-05, got {:?}",
        rep_since.violations
    );
    assert!(
        rep_since
            .violations
            .iter()
            .any(|v| v.kind == ViolationKind::Reused && v.id == "KA-002"),
        "FROB_IDS_SINCE must report commit 3 reuse of tombstoned KA-002, got {:?}",
        rep_since.violations
    );
}

#[test]
#[allow(clippy::print_stderr)]
fn clean_tree_identifiers_lint() {
    let root = subject_root();
    let custom_root = env::var_os("FROB_IDS_ROOT").is_some();
    let require_git = env::var("FROB_IDS_REQUIRE_GIT").as_deref() == Ok("1");
    let strict_citations =
        custom_root || env::var("FROB_IDS_STRICT_CITATIONS").as_deref() == Ok("1");
    let since_env = env::var("FROB_IDS_SINCE").ok().filter(|s| !s.is_empty());

    let ids = IdentifiersRegistry::load(&root).expect("load registries/identifiers.toml");
    let subs = SubsystemsRegistry::load(&root).expect("load registries/subsystems.toml");

    let mut errors: Vec<String> = Vec::new();
    if ids.series.len() != 30 {
        errors.push(format!(
            "expected 30 series in {IDENTIFIERS_PATH}, found {}",
            ids.series.len()
        ));
    }
    if subs.subsystems.len() != 23 {
        errors.push(format!(
            "expected 23 subsystems in {SUBSYSTEMS_PATH}, found {}",
            subs.subsystems.len()
        ));
    }

    let hist = check_repo_history(&root, since_env.as_deref(), &subs).expect("run history check");
    if let HistoryMode::SnapshotNoGit(ref reason) = hist.mode {
        if require_git {
            errors.push(format!(
                "FROB_IDS_REQUIRE_GIT=1 but repository history is unavailable: {reason}"
            ));
        } else {
            eprintln!("clean_tree_identifiers_lint: snapshot mode (no .git history): {reason}");
        }
    }
    for v in hist.violations {
        errors.push(v.to_string());
    }

    for v in check_workspace_crate_map(&root, &subs).expect("check workspace crate map") {
        errors.push(v.to_string());
    }

    let strictness = if strict_citations {
        CitationStrictness::AllSeries
    } else {
        CitationStrictness::M0SeedRepos
    };
    let cit = scan_citations(&root, &ids, &subs, strictness).expect("scan citations");
    for w in &cit.warnings {
        eprintln!("{w}");
    }
    if cit.deferred_unregistered_count > 0 {
        eprintln!(
            "clean_tree_identifiers_lint: M0SeedRepos mode deferred {} forward M1+ citations",
            cit.deferred_unregistered_count
        );
    }
    for v in cit.violations {
        errors.push(v.to_string());
    }

    assert!(
        errors.is_empty(),
        "clean_tree_identifiers_lint failed:\n{}",
        errors.join("\n")
    );
}

fn remove_toml_block(text: &str, header: &str, needle: &str) -> String {
    let marker = format!("\n{header}\n");
    let parts: Vec<&str> = text.split(&marker).collect();
    let mut kept = Vec::with_capacity(parts.len());
    let mut removed = false;
    for (idx, part) in parts.into_iter().enumerate() {
        if idx > 0 && part.contains(needle) {
            removed = true;
            continue;
        }
        kept.push(part);
    }
    assert!(removed, "expected block with `{needle}` not found");
    kept.join(&marker)
}

/// RC2-08: filling in the derived ClaimId, over a placeholder or over the invariant link, is not
/// a redefinition. A threshold edit is still one, and so is a `claim_id` bound to any other claim.
#[test]
fn derived_gate_claim_id_is_not_a_redefinition() {
    use frob_conformance::register::claim_ids::derive;
    let subs = SubsystemsRegistry::load(&checkout_root()).expect("load subsystems");
    let row = |id: &str, claim_id: &str, threshold: &str| {
        format!(
            "\n[[gate]]\nid = \"{id}\"\nclaim = \"known-answer\"\nclaim_id = \"{claim_id}\"\nsection = \"38.15\"\nthreshold = \"{threshold}\"\nmilestone = \"M0\"\ntier = [\"G0:host\"]\n"
        )
    };
    let doc =
        |rows: &[String]| format!("# synthetic\nschema = \"frob.gates/1\"\n{}", rows.concat());
    let derived = |id: &str, threshold: &str| {
        derive(id, "known-answer", threshold, &["G0:host"]).expect("derive")
    };
    let violations = |base: &str, cur: &str| {
        let base =
            extract_registry_records("registries/gates.toml", base.as_bytes()).expect("parse base");
        let cur =
            extract_registry_records("registries/gates.toml", cur.as_bytes()).expect("parse cur");
        diff_records(
            "registries/gates.toml",
            &base,
            &cur,
            &BTreeMap::new(),
            &subs,
            true,
        )
    };
    let redefined = |v: &[frob_conformance::identifiers::IdViolation], id: &str| {
        v.iter()
            .any(|x| x.kind == ViolationKind::Redefined && x.id == id)
    };

    let before = doc(&[
        row("GATE-GAUNT-01", "INV-GAUNT-02", "t1"),
        row("GATE-GAUNT-08", "GATE-GAUNT-08", "t8"),
    ]);
    let filled = doc(&[
        row("GATE-GAUNT-01", &derived("GATE-GAUNT-01", "t1"), "t1"),
        row("GATE-GAUNT-08", &derived("GATE-GAUNT-08", "t8"), "t8"),
    ]);
    let v = violations(&before, &filled);
    assert!(
        v.is_empty(),
        "filling in derived ids is not a redefinition: {v:?}"
    );

    let edited = doc(&[
        row("GATE-GAUNT-01", &derived("GATE-GAUNT-01", "t1"), "t1"),
        row(
            "GATE-GAUNT-08",
            &derived("GATE-GAUNT-08", "t8 edited"),
            "t8 edited",
        ),
    ]);
    let v = violations(&filled, &edited);
    assert!(
        redefined(&v, "GATE-GAUNT-08"),
        "a threshold edit stays a redefinition: {v:?}"
    );
    assert!(!redefined(&v, "GATE-GAUNT-01"), "{v:?}");

    let rebound = doc(&[
        row("GATE-GAUNT-01", "INV-GAUNT-07", "t1"),
        row("GATE-GAUNT-08", &derived("GATE-GAUNT-08", "t8"), "t8"),
    ]);
    for base in [&before, &filled] {
        let v = violations(base, &rebound);
        assert!(
            redefined(&v, "GATE-GAUNT-01"),
            "a claim_id bound to another claim stays a defining field: {v:?}"
        );
        assert!(!redefined(&v, "GATE-GAUNT-08"), "{v:?}");
    }
}

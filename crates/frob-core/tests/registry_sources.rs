#![deny(unsafe_code)]

//! Unit tests for `frob_core::registry::sources` (`NAB-09`, Appendix H).
//!
//! Real files in isolated temporary directories (no mocks). Covers every named
//! unit test of the `NAB-09` test plan, all negative controls, and round-4 note #1.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_core::json::{Json, Limits, admit};
use frob_core::registry::sources::{
    EffectiveMark, FigureHow, LoadOptions, PlanCheckStatus, ReadingMark, RereadEntry, RereadResult,
    SOURCE_FIELDS, SourceErrorCode, load, load_with_options, merge_marks, reread_digest,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn write_temp_sources(tag: &str, body: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "frob-sources-test-{}-{}-{tag}",
        std::process::id(),
        n
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    let path = dir.join("sources.toml");
    fs::write(&path, body).expect("write sources fixture");
    path
}

const HEADER: &str = r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"
"#;

#[test]
fn f_is_treated_as_s() {
    let body = format!(
        r#"{HEADER}
[[source]]
id = "SRC-PUB-001"
kind = "public"
topic = "engines"
title = "Fetched planning page"
locator = "https://example.invalid/page"

  [[source.reading]]
  mark = "F"
  covers = "summary table"
"#
    );
    let reg = load(&write_temp_sources("f-as-s", &body)).expect("load F reading");
    let src = reg.get("SRC-PUB-001").expect("SRC-PUB-001");
    assert_eq!(src.readings[0].mark, ReadingMark::F);
    assert_eq!(src.readings[0].effective_mark, EffectiveMark::S);
    assert_eq!(src.weakest_mark, EffectiveMark::S);
    assert!(!src.readings[0].may_cite_without_reading);
    assert!(src.readings[0].reread_before_gate);
}

#[test]
fn p_reading_may_be_cited() {
    let body = format!(
        r#"{HEADER}
[[source]]
id = "SRC-PUB-002"
kind = "public"
topic = "engines"
title = "Primary text reading"
locator = "https://example.invalid/primary"

  [[source.reading]]
  mark = "P"
  covers = "Section 2 formulas"
"#
    );
    let reg = load(&write_temp_sources("p-citable", &body)).expect("load P reading");
    let src = reg.get("SRC-PUB-002").expect("SRC-PUB-002");
    assert_eq!(src.readings[0].effective_mark, EffectiveMark::P);
    assert!(src.readings[0].may_cite_without_reading);
    assert!(!src.readings[0].reread_before_gate);
}

#[test]
fn mixed_readings() {
    let body = format!(
        r#"{HEADER}
[[source]]
id = "SRC-PUB-003"
kind = "public"
topic = "benchmarks"
title = "Mixed primary and summary readings"
locator = "https://example.invalid/mixed"

  [[source.reading]]
  mark = "P"
  covers = "abstract and Table A.5"

  [[source.reading]]
  mark = "S"
  covers = "elsewhere"
"#
    );
    let reg = load(&write_temp_sources("mixed", &body)).expect("load mixed readings");
    let src = reg.get("SRC-PUB-003").expect("SRC-PUB-003");
    assert_eq!(src.weakest_mark, EffectiveMark::S);

    let table_a5 = src
        .reading_for_subject("Table A.5")
        .expect("Table A.5 reading");
    assert!(table_a5.may_cite_without_reading);
    assert!(!table_a5.reread_before_gate);

    let elsewhere = src
        .reading_for_subject("elsewhere")
        .expect("elsewhere reading");
    assert!(!elsewhere.may_cite_without_reading);
    assert!(elsewhere.reread_before_gate);
}

#[test]
fn merge_keeps_weaker_unless_audited() {
    assert_eq!(
        merge_marks(ReadingMark::P, ReadingMark::R, "Table A.5 throughput", &[]),
        EffectiveMark::R
    );
    assert_eq!(
        merge_marks(
            ReadingMark::P,
            ReadingMark::R,
            "Table A.5 throughput",
            &["Table A.5"]
        ),
        EffectiveMark::P
    );
    assert_eq!(
        merge_marks(ReadingMark::F, ReadingMark::M, "notes", &[]),
        EffectiveMark::M
    );
    assert_eq!(
        merge_marks(ReadingMark::S, ReadingMark::F, "notes", &[]),
        EffectiveMark::S
    );
    assert_eq!(
        merge_marks(ReadingMark::P, ReadingMark::U, "notes", &[]),
        EffectiveMark::U
    );
}

#[test]
fn confirmed_reread_lifts_flag() {
    let rr_confirmed = RereadEntry {
        date: "2026-12-01".to_owned(),
        session: "session:audit-1".to_owned(),
        at_version: "4.0.1".to_owned(),
        result: RereadResult::Confirmed,
        note: "confirmed Table A.5".to_owned(),
        record: "ledger:r1".to_owned(),
    };
    let d_conf = reread_digest("SRC-PUB-010", &rr_confirmed);
    let body_confirmed = format!(
        r#"{HEADER}
[[source]]
id = "SRC-PUB-010"
kind = "public"
topic = "engines"
title = "Re-read confirmed source"
locator = "https://example.invalid/4.0.1"

  [[source.reading]]
  mark = "S"
  covers = "Table A.5"

  [[source.reread]]
  date = "2026-12-01"
  session = "session:audit-1"
  at_version = "4.0.1"
  result = "confirmed"
  note = "confirmed Table A.5"
  record = "ledger:r1"

[history]
reread_digests = ["{d_conf}"]
"#
    );
    let reg_ok = load(&write_temp_sources("reread-confirmed", &body_confirmed))
        .expect("confirmed reread loads");
    let src_ok = reg_ok.get("SRC-PUB-010").expect("SRC-PUB-010");
    assert!(src_ok.readings[0].may_cite_without_reading);
    assert!(!src_ok.readings[0].reread_before_gate);

    let rr_corrected = RereadEntry {
        result: RereadResult::Corrected,
        ..rr_confirmed
    };
    let d_corr = reread_digest("SRC-PUB-010", &rr_corrected);
    let body_corrected = body_confirmed
        .replace("result = \"confirmed\"", "result = \"corrected\"")
        .replace(&d_conf, &d_corr);
    let reg_corr = load(&write_temp_sources("reread-corrected", &body_corrected))
        .expect("corrected reread loads");
    let src_corr = reg_corr.get("SRC-PUB-010").expect("SRC-PUB-010");
    assert!(!src_corr.readings[0].may_cite_without_reading);
    assert!(src_corr.readings[0].reread_before_gate);
}

#[test]
fn local_needs_stack_lock_commit() {
    let rr = RereadEntry {
        date: "2026-12-01".to_owned(),
        session: "session:local".to_owned(),
        at_version: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
        result: RereadResult::Confirmed,
        note: "checked at commit aaaa".to_owned(),
        record: "ledger:l1".to_owned(),
    };
    let d = reread_digest("SRC-LOC-001", &rr);
    let body = format!(
        r#"{HEADER}
[[source]]
id = "SRC-LOC-001"
kind = "local"
topic = "frankensim"
title = "FrankenSim local reading"
locator = "frankensim:crates/fs-core/src/lib.rs"
repo = "frankensim"
role = "linked-candidate"
commit = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
licence = "owner"

  [[source.reading]]
  mark = "P"
  covers = "timestep contract"

  [[source.reread]]
  date = "2026-12-01"
  session = "session:local"
  at_version = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
  result = "confirmed"
  note = "checked at commit aaaa"
  record = "ledger:l1"

[history]
reread_digests = ["{d}"]
"#
    );
    let path = write_temp_sources("local-lock", &body);

    // Different stack-lock commit -> stays flagged.
    let mut wrong_commits = BTreeMap::new();
    wrong_commits.insert(
        "frankensim".to_owned(),
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned(),
    );
    let opts_wrong = LoadOptions {
        stack_lock_commits: wrong_commits,
        ..LoadOptions::default()
    };
    let reg_wrong = load_with_options(&path, &opts_wrong).expect("load with other commit");
    assert!(reg_wrong.get("SRC-LOC-001").unwrap().readings[0].reread_before_gate);

    // Matching stack-lock commit -> citable.
    let mut right_commits = BTreeMap::new();
    right_commits.insert(
        "frankensim".to_owned(),
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
    );
    let opts_right = LoadOptions {
        stack_lock_commits: right_commits,
        ..LoadOptions::default()
    };
    let reg_right = load_with_options(&path, &opts_right).expect("load with matching commit");
    assert!(reg_right.get("SRC-LOC-001").unwrap().readings[0].may_cite_without_reading);
    assert!(!reg_right.get("SRC-LOC-001").unwrap().readings[0].reread_before_gate);
}

#[test]
fn unlocated_requires_flag() {
    let bad = format!(
        r#"{HEADER}
[[source]]
id = "SRC-PUB-020"
kind = "public"
topic = "misc"
title = "Missing URL without flag"
locator = ""
unlocated = false

  [[source.reading]]
  mark = "M"
  covers = "recalled note"
"#
    );
    let err = load(&write_temp_sources("unlocated-bad", &bad))
        .expect_err("empty locator without unlocated=true must fail");
    assert_eq!(err.code, SourceErrorCode::UnlocatedWithoutFlag);
    assert_eq!(err.code_str(), "src.unlocated-without-flag");

    let ok = bad.replace("unlocated = false", "unlocated = true");
    let reg = load(&write_temp_sources("unlocated-ok", &ok))
        .expect("empty locator with unlocated=true loads");
    assert!(reg.get("SRC-PUB-020").unwrap().unlocated);
}

#[test]
fn duplicate_id_refused() {
    let body = format!(
        r#"{HEADER}
[[source]]
id = "SRC-PUB-030"
kind = "public"
topic = "a"
title = "First"
locator = "https://example.invalid/1"

  [[source.reading]]
  mark = "P"
  covers = "one"

[[source]]
id = "SRC-PUB-030"
kind = "public"
topic = "b"
title = "Second"
locator = "https://example.invalid/2"

  [[source.reading]]
  mark = "P"
  covers = "two"
"#
    );
    let err = load(&write_temp_sources("dup-id", &body)).expect_err("duplicate id must fail");
    assert_eq!(err.code, SourceErrorCode::DuplicateId);
    assert_eq!(err.code_str(), "src.duplicate-id");
}

#[test]
fn reread_edit_refused() {
    let rr = RereadEntry {
        date: "2026-12-01".to_owned(),
        session: "session:orig".to_owned(),
        at_version: "4.0.1".to_owned(),
        result: RereadResult::Confirmed,
        note: "original note".to_owned(),
        record: "ledger:r2".to_owned(),
    };
    let orig_digest = reread_digest("SRC-PUB-040", &rr);

    // Tamper with `note` without updating `[history].reread_digests` -> `src.reread-edited`.
    let edited = format!(
        r#"{HEADER}
[[source]]
id = "SRC-PUB-040"
kind = "public"
topic = "engines"
title = "Tampered reread"
locator = "https://example.invalid/tampered"

  [[source.reading]]
  mark = "S"
  covers = "rates"

  [[source.reread]]
  date = "2026-12-01"
  session = "session:orig"
  at_version = "4.0.1"
  result = "confirmed"
  note = "silently edited note"
  record = "ledger:r2"

[history]
reread_digests = ["{orig_digest}"]
"#
    );
    let err = load(&write_temp_sources("reread-edited", &edited))
        .expect_err("edited reread entry must fail src.reread-edited");
    assert_eq!(err.code, SourceErrorCode::RereadEdited);
    assert_eq!(err.code_str(), "src.reread-edited");

    // Removing the reread entry while digest remains in `[history]` also fails `src.reread-edited`.
    let removed = format!(
        r#"{HEADER}
[[source]]
id = "SRC-PUB-040"
kind = "public"
topic = "engines"
title = "Removed reread"
locator = "https://example.invalid/tampered"

  [[source.reading]]
  mark = "S"
  covers = "rates"

[history]
reread_digests = ["{orig_digest}"]
"#
    );
    let err_rem = load(&write_temp_sources("reread-removed", &removed))
        .expect_err("removed reread entry must fail src.reread-edited");
    assert_eq!(err_rem.code, SourceErrorCode::RereadEdited);
}

fn validate_sources_toml_against_schema(
    toml_bytes: &[u8],
    schema: &Json<'_>,
) -> Result<(), String> {
    let root = frob_core::registry::toml::parse(toml_bytes).map_err(|e| e.to_string())?;
    let top_props = schema
        .get("properties")
        .and_then(|s| s.value.as_object())
        .ok_or("missing top-level properties")?;
    let allowed_top: BTreeSet<&str> = top_props.iter().map(|m| m.name.as_str()).collect();
    for (k, _) in root.iter() {
        if !allowed_top.contains(k.as_str()) {
            return Err(format!("forbidden top-level property `{k}`"));
        }
    }
    let src_item = schema
        .get("properties")
        .and_then(|s| s.value.get("source"))
        .and_then(|s| s.value.get("items"))
        .ok_or("missing source.items")?;
    let allowed_src: BTreeSet<&str> = src_item
        .value
        .get("properties")
        .and_then(|s| s.value.as_object())
        .ok_or("missing source.items.properties")?
        .iter()
        .map(|m| m.name.as_str())
        .collect();
    if let Some(arr) = root
        .get("source")
        .and_then(frob_core::registry::toml::Value::as_array)
    {
        for (i, sp) in arr.iter().enumerate() {
            let frob_core::registry::toml::Value::Table(tbl) = &sp.value else {
                return Err(format!("source[{i}] is not a table"));
            };
            for (k, _) in tbl.iter() {
                if !allowed_src.contains(k.as_str()) {
                    return Err(format!("source[{i}] has undeclared field `{k}`"));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn kind_specific_fields_load() {
    let schema_bytes =
        fs::read(repo_root().join("schemas/registries/sources.schema.json")).expect("read schema");
    let admitted = admit(&schema_bytes, &Limits::default()).expect("parse sources.schema.json");
    let schema = admitted.value();

    // Schema properties of [[source]] match loader SOURCE_FIELDS exactly.
    let src_props: BTreeSet<&str> = schema
        .get("properties")
        .and_then(|s| s.value.get("source"))
        .and_then(|s| s.value.get("items"))
        .and_then(|s| s.value.get("properties"))
        .and_then(|s| s.value.as_object())
        .expect("source.items.properties")
        .iter()
        .map(|m| m.name.as_str())
        .collect();
    let loader_fields: BTreeSet<&str> = SOURCE_FIELDS.iter().copied().collect();
    assert_eq!(src_props, loader_fields);

    let fixture = format!(
        r#"{HEADER}
[[source]]
id = "SRC-CHK-01"
kind = "plan-check"
topic = "pilots"
title = "Plan-time Newton-Euler check"
locator = "tools/pilots/ne_check.py"
cited_in = ["§3.4", "§21.2"]
scripts_retained = false

  [[source.reading]]
  mark = "P"
  covers = "256-step conservation residual"
  figures = [
    {{ name = "energy_residual", value = "1.2e-6", unit = "J", hardware = "M5 Ultra", how = "executed", uncertainty = "0" }}
  ]

[[source]]
id = "SRC-REC-05"
kind = "planning-record"
topic = "reproduction-archive"
title = "Plan-time check archive"
locator = "archive/plan_checks.tar.zst"
revisions = [
  {{ commit = "1111111111111111111111111111111111111111", bytes = 4096, sha256 = "aaaa", entries = 12 }},
  {{ commit = "2222222222222222222222222222222222222222", bytes = 8192, sha256 = "bbbb", entries = 25 }}
]
cited_revision = "2222222222222222222222222222222222222222"
limits = [
  "Scripts ran on synthetic 4-link planar models only.",
  "No GPU driver was installed on the planning host.",
  "Every number is a plan-time baseline, not a gate pass."
]

  [[source.reading]]
  mark = "P"
  covers = "archive manifest and limits"
"#
    );

    validate_sources_toml_against_schema(fixture.as_bytes(), schema)
        .expect("fixture validates against schema");
    let reg = load(&write_temp_sources("kind-specific", &fixture)).expect("kind-specific loads");
    let chk = reg.get("SRC-CHK-01").expect("SRC-CHK-01");
    assert_eq!(chk.cited_in, vec!["§3.4", "§21.2"]);
    assert!(!chk.scripts_retained);
    assert_eq!(chk.readings[0].figures[0].how, FigureHow::Executed);

    let rec = reg.get("SRC-REC-05").expect("SRC-REC-05");
    assert_eq!(rec.revisions.len(), 2);
    assert_eq!(
        rec.cited_revision,
        "2222222222222222222222222222222222222222"
    );
    assert_eq!(rec.limits.len(), 3);

    // Adding an undeclared field `note` fails both loader (`src.schema`) and schema validation.
    let bad = fixture.replace(
        "scripts_retained = false",
        "scripts_retained = false\nnote = \"undeclared\"",
    );
    let err = load(&write_temp_sources("extra-note", &bad))
        .expect_err("undeclared field `note` must fail src.schema");
    assert_eq!(err.code, SourceErrorCode::Schema);
    assert_eq!(err.code_str(), "src.schema");
    assert!(validate_sources_toml_against_schema(bad.as_bytes(), schema).is_err());
}

#[test]
fn plan_check_status_is_an_argument() {
    let body = format!(
        r#"{HEADER}
[[source]]
id = "SRC-CHK-07"
kind = "plan-check"
topic = "pilots"
title = "Contact solver check"
locator = "tools/pilots/contact.py"

  [[source.reading]]
  mark = "P"
  covers = "contact complementarity"
"#
    );
    let path = write_temp_sources("plan-check-arg", &body);

    // No status function supplied -> fail-closed (flagged).
    let reg_none = load(&path).expect("load default");
    assert!(reg_none.get("SRC-CHK-07").unwrap().readings[0].reread_before_gate);

    // Status = NotRun -> flagged.
    let not_run = |_: &str| PlanCheckStatus::NotRun;
    let reg_nr = load_with_options(
        &path,
        &LoadOptions {
            plan_check_status: Some(&not_run),
            ..LoadOptions::default()
        },
    )
    .expect("load not-run");
    assert!(reg_nr.get("SRC-CHK-07").unwrap().readings[0].reread_before_gate);

    // Status = Differs -> flagged.
    let differs = |_: &str| PlanCheckStatus::Differs;
    let reg_diff = load_with_options(
        &path,
        &LoadOptions {
            plan_check_status: Some(&differs),
            ..LoadOptions::default()
        },
    )
    .expect("load differs");
    assert!(reg_diff.get("SRC-CHK-07").unwrap().readings[0].reread_before_gate);

    // Status = Reproduced -> citable.
    let repro = |id: &str| {
        if id == "SRC-CHK-07" {
            PlanCheckStatus::Reproduced
        } else {
            PlanCheckStatus::NotRun
        }
    };
    let reg_ok = load_with_options(
        &path,
        &LoadOptions {
            plan_check_status: Some(&repro),
            ..LoadOptions::default()
        },
    )
    .expect("load reproduced");
    assert!(reg_ok.get("SRC-CHK-07").unwrap().readings[0].may_cite_without_reading);
    assert!(!reg_ok.get("SRC-CHK-07").unwrap().readings[0].reread_before_gate);
}

#[test]
fn negative_controls_and_round4_local_repo_rule() {
    // 1. Live registries/sources.toml loads cleanly and carries populated records.
    let live = load(&repo_root().join("registries/sources.toml")).expect("live sources.toml loads");
    assert!(
        !live.is_empty(),
        "live sources.toml should hold populated NAB-12+ records"
    );
    assert!(
        live.get("SRC-PUB-001").is_some(),
        "live sources.toml must include SRC-PUB-001"
    );

    // 2. Bad mark "X" -> src.bad-mark.
    let bad_mark = format!(
        r#"{HEADER}
[[source]]
id = "SRC-PUB-050"
kind = "public"
topic = "t"
title = "Bad mark"
locator = "https://example.invalid/x"

  [[source.reading]]
  mark = "X"
  covers = "bad"
"#
    );
    assert_eq!(
        load(&write_temp_sources("bad-mark", &bad_mark))
            .unwrap_err()
            .code,
        SourceErrorCode::BadMark
    );

    // 3. No reading -> src.no-reading.
    let no_reading = format!(
        r#"{HEADER}
[[source]]
id = "SRC-PUB-051"
kind = "public"
topic = "t"
title = "No reading"
locator = "https://example.invalid/nr"
"#
    );
    assert_eq!(
        load(&write_temp_sources("no-reading", &no_reading))
            .unwrap_err()
            .code,
        SourceErrorCode::NoReading
    );

    // 4. Retired tombstoned id reused -> src.id-reused.
    let reused = format!(
        r#"{HEADER}
[[source]]
id = "SRC-PUB-099"
kind = "public"
topic = "t"
title = "Reused retired id"
locator = "https://example.invalid/99"

  [[source.reading]]
  mark = "P"
  covers = "x"

[[tombstone]]
id = "SRC-PUB-099"
reason = "duplicate of SRC-PUB-027"
"#
    );
    assert_eq!(
        load(&write_temp_sources("id-reused", &reused))
            .unwrap_err()
            .code,
        SourceErrorCode::IdReused
    );

    // 5. Unverified record with settled status and empty record -> src.unverified-status-without-record.
    let bad_nv = format!(
        r#"{HEADER}
[[unverified]]
id = "NV-01"
statement = "Absolute throughput on RTX 4090"
why = "Published numbers are for RTX 5090"
measured_by = ["GATE-SPARK-21"]
status = "measured"
record = ""
"#
    );
    assert_eq!(
        load(&write_temp_sources("bad-nv", &bad_nv))
            .unwrap_err()
            .code,
        SourceErrorCode::UnverifiedStatusWithoutRecord
    );

    // 6. Round-4 note #1: local record with empty repo fails `src.local-path-missing-repo`
    // unless locator begins `~/`.
    let bad_local = format!(
        r#"{HEADER}
[[source]]
id = "SRC-LOC-010"
kind = "local"
topic = "rules"
title = "Sibling file missing repo"
locator = "frankensim:README.md"
repo = ""

  [[source.reading]]
  mark = "P"
  covers = "rules"
"#
    );
    assert_eq!(
        load(&write_temp_sources("missing-repo", &bad_local))
            .unwrap_err()
            .code,
        SourceErrorCode::LocalPathMissingRepo
    );

    let tilde_local = bad_local.replace("frankensim:README.md", "~/AGENTS.md");
    assert!(
        load(&write_temp_sources("tilde-local", &tilde_local)).is_ok(),
        "local record with empty repo and `~/` locator must be admitted (round-4 note #1)"
    );

    // 7. Reading-level optional `version` parses cleanly (defaulting to `""` when omitted).
    let versioned_readings = format!(
        r#"{HEADER}
[[source]]
id = "SRC-PUB-021"
kind = "public"
topic = "Newton, Warp, Isaac Lab, Isaac Sim"
title = "Newton determinism documentation"
locator = "https://newton-physics.github.io/newton/latest/concepts/determinism.html"
licence = "n/a"

  [[source.reading]]
  mark = "P"
  covers = "latest determinism page"

  [[source.reading]]
  mark = "P"
  version = "1.8.0"
  covers = "tag v1.8.0 per-solver table"
"#
    );
    let reg_ver =
        load(&write_temp_sources("reading-version", &versioned_readings)).expect("reading version");
    let rec_ver = reg_ver.get("SRC-PUB-021").expect("SRC-PUB-021");
    assert_eq!(rec_ver.readings[0].version, "");
    assert_eq!(rec_ver.readings[1].version, "1.8.0");

    // 8. Typed figure with empty `value = ""` loads cleanly (NAB-13: value filled on first re-read),
    // while empty `name = ""` still fails schema validation.
    let empty_fig_val = format!(
        r#"{HEADER}
[[source]]
id = "SRC-PUB-064"
kind = "public"
topic = "Training time, sampling control and agent-driven design loops"
title = "arXiv 2511.19204v3"
locator = "https://arxiv.org/html/2511.19204v3"
licence = "n/a"

  [[source.reading]]
  mark = "P"
  covers = "hardware and sample counts"
  figures = [
    {{ name = "hardware_and_sample_counts", value = "", unit = "count", hardware = "n/a", how = "raw-text" }}
  ]
"#
    );
    let reg_empty_val = load(&write_temp_sources("empty-fig-value", &empty_fig_val))
        .expect("empty figure value loads cleanly for NAB-13");
    let fig = &reg_empty_val
        .get("SRC-PUB-064")
        .expect("SRC-PUB-064")
        .readings[0]
        .figures[0];
    assert_eq!(fig.name, "hardware_and_sample_counts");
    assert_eq!(fig.value, "");
    let empty_fig_name = empty_fig_val.replace("hardware_and_sample_counts", "");
    assert_eq!(
        load(&write_temp_sources("empty-fig-name", &empty_fig_name))
            .unwrap_err()
            .code,
        SourceErrorCode::Schema
    );
}

#![deny(unsafe_code)]

//! Conformance suite for the plan-time pilot ledger (`N38a-10`, §38.5, `GATE-GAUNT-08`).
//!
//! Covers every named unit test and negative control of `N38a-10`:
//! - `twenty_seed_records` & `four_supplementary_records`
//! - `append_result_derives_status` (CLI `append-result` & `rerun-status`)
//! - `review_groups_cover_the_nine`
//! - `expected_values_typed`
//! - `counts_reproduce_only_if_equal` & `reproduced_requires_all_exact`
//! - `band_from_receipt`
//! - `ceiling_recomputed_from_rerun_residual`
//! - `limits_copied`
//! - `rerun_status_mapping`
//! - `two_results_one_differs`
//! - `cited_revision_first`
//! - `conditioning_single_owner`
//! - `ledger_and_sources_agree`
//! - `one_identity_only_here`
//! - `completeness_all_twenty_and_header_disclaimer`

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::pilots::{
    CITED_ARCHIVE_COMMIT, CITED_ARCHIVE_SHA256, EXPECTED_RERUN_OWNERS, FOURTH_LIMIT_ROWS,
    FOURTH_LIMIT_TEXT, LoadOptions, NINE_REVIEW_GROUPS, PILOTS_PATH, PLAN_TIME_SUPPLEMENTARY_IDS,
    PLAN_TIME_TWENTY_IDS, PilotRecord, PilotRegister, PilotStatus, RECEIPT_NOT_IN_RECORD,
    RECEIPT_SCRIPT_NOT_RETAINED, RULE_EXPECTED_DIFFERS_FROM_SOURCE, RerunStatus,
    WORKING_TREE_ARCHIVE_COMMIT, WORKING_TREE_ARCHIVE_SHA256, append_plan_time_result,
    band_from_trial_ratios, check_ledger_and_sources_agree, check_plan_time_ledger,
    derive_plan_time_status, load_common_limits, load_register, parse_and_validate,
    recompute_timing_ceiling, render_pilots_markdown, render_plan_time_report,
    required_limits_for_record, rerun_status_in, run_cli, status_of_source_in, value_in_band_f64,
    workspace_root,
};
use frob_conformance::reasons::HarnessReason;

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-AzureCarp")
        .join(format!("plan_time_pilots-{label}-{nanos}-{seq}"));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn load_live_register() -> (PathBuf, PilotRegister) {
    let root = workspace_root();
    let reg = load_register(&root).expect("live pilots.toml must validate");
    (root, reg)
}

/// Load a seed-state clone of the live register (clearing any appended plan-time
/// results in memory only) for state-transition unit tests that verify `not-run`
/// -> `reproduced` / `differs` transitions independently of which rows have
/// already been re-run on `main`.
fn load_seed_register() -> (PathBuf, PilotRegister) {
    let (root, mut reg) = load_live_register();
    for rec in &mut reg.pilots {
        if rec.plan_time {
            rec.results.clear();
            rec.status = PilotStatus::Registered;
        }
    }
    (root, reg)
}

fn copy_live_pilots_to_scratch(root: &Path, label: &str) -> (PathBuf, PathBuf) {
    let dir = scratch_dir(label);
    let reg_path = dir.join("pilots.toml");
    fs::copy(root.join(PILOTS_PATH), &reg_path).expect("copy live pilots.toml to scratch");
    (dir, reg_path)
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Build a JSON result payload containing every expected value of `rec` (with optional overrides/omissions).
#[allow(clippy::too_many_arguments)]
fn build_result_json(
    rec: &PilotRecord,
    bead_override: Option<&str>,
    protocol_override: Option<&str>,
    archive_rev: &str,
    archive_digest: &str,
    overrides: &[(&str, &str)],
    omit_names: &[&str],
    extra_top_fields: &str,
) -> String {
    let bead = bead_override.unwrap_or_else(|| rec.rerun_owner.as_deref().unwrap_or(&rec.bead));
    let proto = protocol_override.unwrap_or(&rec.protocol.blake3);

    let mut pairs = Vec::new();
    for ev in &rec.expected {
        if omit_names.contains(&ev.name.as_str()) {
            continue;
        }
        let val = overrides
            .iter()
            .find_map(|&(k, v)| (k == ev.name).then_some(v))
            .unwrap_or_else(|| {
                if ev.kind == "range" {
                    ev.min.as_deref().unwrap_or(&ev.value)
                } else {
                    ev.value.as_str()
                }
            });
        pairs.push(format!("{}: {}", json_escape(&ev.name), json_escape(val)));
    }
    for &(k, v) in overrides {
        if !rec.expected.iter().any(|ev| ev.name == k) {
            pairs.push(format!("{}: {}", json_escape(k), json_escape(v)));
        }
    }

    format!(
        "{{\n  \"bead\": {},\n  \"date\": \"2026-12-02\",\n  \"protocol_blake3\": {},\n  \"site\": \"host\",\n  \"environment\": \"test-host-d0\",\n  \"commands\": [\"rerun-plan-time {}\"],\n  \"commit\": \"deadbeef\",\n  \"hardware_fingerprint\": \"test-cpu-d0\",\n  \"seed\": \"0\",\n  \"archive_revision\": {},\n  \"archive_digest\": {},\n  \"values\": {{ {} }}{}\n}}\n",
        json_escape(bead),
        json_escape(proto),
        rec.id,
        json_escape(archive_rev),
        json_escape(archive_digest),
        pairs.join(", "),
        extra_top_fields,
    )
}

fn invoke_pilots_cli(args: &[String]) -> (Result<(), u8>, String, String) {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let res = run_cli(args, &mut out, &mut err);
    (
        res,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

#[test]
fn twenty_seed_records() {
    let (root, reg) = load_live_register();
    let twenty: Vec<&PilotRecord> = reg
        .pilots
        .iter()
        .filter(|p| p.plan_time && p.set.as_deref() == Some("§38.5"))
        .collect();
    assert_eq!(twenty.len(), 20, "expected exactly 20 §38.5 seed records");

    let ids: Vec<&str> = twenty.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, PLAN_TIME_TWENTY_IDS);

    for rec in &twenty {
        let expected_owner = EXPECTED_RERUN_OWNERS
            .iter()
            .find_map(|&(id, owner)| (id == rec.id).then_some(owner))
            .expect("canonical owner exists");
        if rec.results.is_empty() {
            assert_eq!(rec.status, PilotStatus::Registered);
        } else {
            assert!(
                matches!(rec.status, PilotStatus::Reproduced | PilotStatus::Differs),
                "{} with appended results must derive reproduced or differs, got {:?}",
                rec.id,
                rec.status
            );
        }
        assert_eq!(rec.synthetic, Some(true));
        assert_eq!(rec.rerun_owner.as_deref(), Some(expected_owner));
        assert_eq!(rec.rerun_owners, vec![expected_owner.to_owned()]);
        assert!(
            !rec.expected.is_empty(),
            "{} must have at least one typed expected value",
            rec.id
        );
        assert!(
            rec.bundle_receipt
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
            "{} must carry bundle_receipt",
            rec.id
        );
        let should_have_fourth = FOURTH_LIMIT_ROWS.contains(&rec.id.as_str());
        if should_have_fourth {
            assert_eq!(rec.limits_extra, vec![FOURTH_LIMIT_TEXT.to_owned()]);
        } else {
            assert!(
                rec.limits_extra.is_empty(),
                "{} must not carry limits_extra",
                rec.id
            );
        }
    }

    let report = check_plan_time_ledger(&reg, &root, false).expect("check ledger");
    assert!(
        report.is_ok(),
        "seed ledger must pass completeness (non-exit mode): {:?}",
        report.findings
    );
    assert_eq!(report.uncovered_sources, vec!["SRC-CHK-24", "SRC-CHK-25"]);
}

#[test]
fn four_supplementary_records() {
    let (_root, reg) = load_live_register();
    let supp: Vec<&PilotRecord> = reg
        .pilots
        .iter()
        .filter(|p| p.plan_time && p.set.as_deref() == Some("supplementary"))
        .collect();
    assert_eq!(supp.len(), 4, "expected exactly 4 supplementary records");
    let ids: Vec<&str> = supp.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, PLAN_TIME_SUPPLEMENTARY_IDS);

    let s1 = reg.get("PILOT-PT-S1").expect("S1");
    assert_eq!(s1.rerun_owner.as_deref(), Some("N00-35"));
    assert_eq!(s1.covers, vec!["SRC-CHK-22"]);
    assert_eq!(
        s1.bundle_receipt.as_deref(),
        Some(RECEIPT_SCRIPT_NOT_RETAINED)
    );
    assert!(s1.limits_extra.is_empty());

    let s2 = reg.get("PILOT-PT-S2").expect("S2");
    assert_eq!(s2.rerun_owner.as_deref(), Some("N00-35"));
    assert_eq!(s2.covers, vec!["SRC-CHK-23"]);
    assert_eq!(
        s2.bundle_receipt.as_deref(),
        Some(RECEIPT_SCRIPT_NOT_RETAINED)
    );
    assert!(s2.limits_extra.is_empty());

    let s3 = reg.get("PILOT-PT-S3").expect("S3");
    assert_eq!(s3.rerun_owner.as_deref(), Some("BD-043"));
    assert_eq!(s3.covers, vec!["SRC-CHK-13"]);
    assert_eq!(s3.limits_extra, vec![FOURTH_LIMIT_TEXT.to_owned()]);
    assert!(
        s3.bundle_receipt
            .as_deref()
            .is_some_and(|r| r.starts_with("sha256:")),
        "S3 must reference its archive receipt digest"
    );

    let s4 = reg.get("PILOT-PT-S4").expect("S4");
    assert_eq!(s4.rerun_owner.as_deref(), Some("N16c-45"));
    assert!(s4.covers.is_empty(), "S4 covers no SRC-CHK id");
    assert_eq!(s4.bundle_receipt.as_deref(), Some(RECEIPT_NOT_IN_RECORD));
    assert!(s4.limits_extra.is_empty());
    let s4_dec = s4
        .expected
        .iter()
        .find(|e| e.name == "decisions_agreed_per_device")
        .expect("S4 decisions_agreed_per_device");
    assert_eq!(s4_dec.value, "192");
    assert_eq!(s4_dec.kind, "exact");
    let s4_term = s4
        .expected
        .iter()
        .find(|e| e.name == "terminal_states_byte_equal_per_device")
        .expect("S4 terminal_states_byte_equal_per_device");
    assert_eq!(s4_term.value, "192");
    assert_eq!(s4_term.kind, "exact");
}

#[test]
fn append_result_derives_status() {
    let (root, reg) = load_live_register();
    let row6 = reg.get("PILOT-PT-06").expect("PILOT-PT-06");
    let row19 = reg.get("PILOT-PT-19").expect("PILOT-PT-19");

    // 1. Exact reproduction of PILOT-PT-06 prints `reproduced`.
    let (dir_ok, reg_ok) = copy_live_pilots_to_scratch(&root, "append_ok");
    let json_ok = dir_ok.join("row6_ok.json");
    fs::write(
        &json_ok,
        build_result_json(
            row6,
            None,
            None,
            CITED_ARCHIVE_COMMIT,
            CITED_ARCHIVE_SHA256,
            &[],
            &[],
            "",
        ),
    )
    .expect("write row6 ok json");
    let (res, out, err) = invoke_pilots_cli(&[
        "append-result".into(),
        "PILOT-PT-06".into(),
        "--result".into(),
        json_ok.to_string_lossy().into_owned(),
        "--registry".into(),
        reg_ok.to_string_lossy().into_owned(),
        "--root".into(),
        root.to_string_lossy().into_owned(),
    ]);
    assert_eq!(res, Ok(()), "stderr: {err}");
    assert_eq!(out.trim(), "reproduced");

    // 2. 343 admitted instead of 344 prints `differs`.
    let (dir_343, reg_343) = copy_live_pilots_to_scratch(&root, "append_343");
    let json_343 = dir_343.join("row6_343.json");
    fs::write(
        &json_343,
        build_result_json(
            row6,
            None,
            None,
            CITED_ARCHIVE_COMMIT,
            CITED_ARCHIVE_SHA256,
            &[("cells_admitted", "343")],
            &[],
            "",
        ),
    )
    .expect("write row6 343 json");
    let (res, out, err) = invoke_pilots_cli(&[
        "append-result".into(),
        "PILOT-PT-06".into(),
        "--result".into(),
        json_343.to_string_lossy().into_owned(),
        "--registry".into(),
        reg_343.to_string_lossy().into_owned(),
        "--root".into(),
        root.to_string_lossy().into_owned(),
    ]);
    assert_eq!(res, Ok(()), "stderr: {err}");
    assert!(out.starts_with("differs"), "expected differs, got: {out}");

    // 3. Omitting `lp_checks_agreed` (51) prints `differs` naming the missing expected value.
    let (dir_omit, reg_omit) = copy_live_pilots_to_scratch(&root, "append_omit51");
    let json_omit = dir_omit.join("row6_omit51.json");
    fs::write(
        &json_omit,
        build_result_json(
            row6,
            None,
            None,
            CITED_ARCHIVE_COMMIT,
            CITED_ARCHIVE_SHA256,
            &[],
            &["lp_checks_agreed"],
            "",
        ),
    )
    .expect("write row6 omit json");
    let (res, out, err) = invoke_pilots_cli(&[
        "append-result".into(),
        "PILOT-PT-06".into(),
        "--result".into(),
        json_omit.to_string_lossy().into_owned(),
        "--registry".into(),
        reg_omit.to_string_lossy().into_owned(),
        "--root".into(),
        root.to_string_lossy().into_owned(),
    ]);
    assert_eq!(res, Ok(()), "stderr: {err}");
    assert!(
        out.starts_with("differs") && out.contains("lp_checks_agreed"),
        "expected differs naming lp_checks_agreed, got: {out}"
    );

    // 4. Document stating `"status": "reproduced"` is rejected non-zero.
    let json_status = dir_ok.join("row6_with_status.json");
    fs::write(
        &json_status,
        build_result_json(
            row6,
            None,
            None,
            CITED_ARCHIVE_COMMIT,
            CITED_ARCHIVE_SHA256,
            &[],
            &[],
            ",\n  \"status\": \"reproduced\"",
        ),
    )
    .expect("write row6 status json");
    let (res, _out, err) = invoke_pilots_cli(&[
        "append-result".into(),
        "PILOT-PT-06".into(),
        "--result".into(),
        json_status.to_string_lossy().into_owned(),
        "--registry".into(),
        reg_ok.to_string_lossy().into_owned(),
        "--root".into(),
        root.to_string_lossy().into_owned(),
    ]);
    assert!(res.is_err(), "document stating status must be rejected");
    assert!(err.contains("status"), "stderr must mention status: {err}");

    // 5. Foreign owner (`bead = "N00-35"` on `PILOT-PT-19`) is rejected `unexpected-owner`.
    let json_owner = dir_ok.join("row19_wrong_owner.json");
    fs::write(
        &json_owner,
        build_result_json(row19, Some("N00-35"), None, "", "", &[], &[], ""),
    )
    .expect("write row19 wrong owner json");
    let (res, _out, err) = invoke_pilots_cli(&[
        "append-result".into(),
        "PILOT-PT-19".into(),
        "--result".into(),
        json_owner.to_string_lossy().into_owned(),
        "--registry".into(),
        reg_ok.to_string_lossy().into_owned(),
        "--root".into(),
        root.to_string_lossy().into_owned(),
    ]);
    assert!(res.is_err(), "foreign owner must be rejected");
    assert!(
        err.contains("unexpected-owner"),
        "stderr must report unexpected-owner: {err}"
    );

    // 6. Mismatched protocol hash is rejected `result-protocol-mismatch`.
    let json_proto = dir_ok.join("row6_bad_proto.json");
    fs::write(
        &json_proto,
        build_result_json(
            row6,
            None,
            Some("blake3:0000000000000000000000000000000000000000000000000000000000000000"),
            CITED_ARCHIVE_COMMIT,
            CITED_ARCHIVE_SHA256,
            &[],
            &[],
            "",
        ),
    )
    .expect("write row6 bad proto json");
    let (res, _out, err) = invoke_pilots_cli(&[
        "append-result".into(),
        "PILOT-PT-06".into(),
        "--result".into(),
        json_proto.to_string_lossy().into_owned(),
        "--registry".into(),
        reg_ok.to_string_lossy().into_owned(),
        "--root".into(),
        root.to_string_lossy().into_owned(),
    ]);
    assert!(res.is_err(), "wrong protocol hash must be rejected");
    assert!(
        err.contains("result-protocol-mismatch"),
        "stderr must report result-protocol-mismatch: {err}"
    );

    // 7. `rerun-status PILOT-PT-S4 --json` -> `not-run`, 0 results; `SRC-CHK-24` -> `not-run`.
    let (res_s4, out_s4, err_s4) = invoke_pilots_cli(&[
        "rerun-status".into(),
        "PILOT-PT-S4".into(),
        "--json".into(),
        "--registry".into(),
        reg_ok.to_string_lossy().into_owned(),
        "--root".into(),
        root.to_string_lossy().into_owned(),
    ]);
    assert_eq!(res_s4, Ok(()), "stderr: {err_s4}");
    assert!(out_s4.contains("\"status\":\"not-run\""), "{out_s4}");
    assert!(out_s4.contains("\"results\":0"), "{out_s4}");

    let (res_24, out_24, err_24) = invoke_pilots_cli(&[
        "rerun-status".into(),
        "SRC-CHK-24".into(),
        "--json".into(),
        "--registry".into(),
        reg_ok.to_string_lossy().into_owned(),
        "--root".into(),
        root.to_string_lossy().into_owned(),
    ]);
    assert_eq!(res_24, Ok(()), "stderr: {err_24}");
    assert!(out_24.contains("\"status\":\"not-run\""), "{out_24}");
    assert!(out_24.contains("\"results\":0"), "{out_24}");

    // 8. Unknown id exits non-zero.
    let (res_bad, _out_bad, _err_bad) = invoke_pilots_cli(&[
        "rerun-status".into(),
        "NOT-A-PILOT-OR-SOURCE".into(),
        "--json".into(),
        "--registry".into(),
        reg_ok.to_string_lossy().into_owned(),
        "--root".into(),
        root.to_string_lossy().into_owned(),
    ]);
    assert!(res_bad.is_err(), "unknown id must exit non-zero");
}

#[test]
fn review_groups_cover_the_nine() {
    let (_root, reg) = load_live_register();
    let mut seen_rows: BTreeSet<&str> = BTreeSet::new();

    for &(group_name, expected_rows, expected_supports) in &NINE_REVIEW_GROUPS {
        let actual_rows: Vec<&str> = reg
            .pilots
            .iter()
            .filter(|p| p.plan_time && p.review_group.as_deref() == Some(group_name))
            .map(|p| p.id.as_str())
            .collect();
        assert_eq!(
            actual_rows, expected_rows,
            "review group `{group_name}` row membership mismatch"
        );
        for &row_id in expected_rows {
            assert!(
                seen_rows.insert(row_id),
                "row `{row_id}` appeared in two review groups"
            );
            let rec = reg.get(row_id).expect("row exists");
            assert_eq!(
                rec.supports.as_deref(),
                Some(expected_supports),
                "row `{row_id}` supports text mismatch"
            );
        }
    }

    for row_id in ["PILOT-PT-13", "PILOT-PT-14"] {
        assert_eq!(
            reg.get(row_id).expect("row").review_group.as_deref(),
            Some("thesis results")
        );
    }
    for row_id in ["PILOT-PT-19", "PILOT-PT-20", "PILOT-PT-S1", "PILOT-PT-S2"] {
        assert_eq!(
            reg.get(row_id).expect("row").review_group.as_deref(),
            Some("scripts not retained")
        );
    }
    for row_id in [
        "PILOT-PT-04",
        "PILOT-PT-12",
        "PILOT-PT-18",
        "PILOT-PT-S3",
        "PILOT-PT-S4",
    ] {
        assert_eq!(
            reg.get(row_id).expect("row").review_group.as_deref(),
            Some("none")
        );
    }
}

#[test]
fn expected_values_typed() {
    let (_root, reg) = load_live_register();

    let row6 = reg.get("PILOT-PT-06").expect("row 6");
    for (name, val) in [
        ("cells_admitted", "344"),
        ("cells_excluded", "217"),
        ("cells_on_boundary", "9"),
        ("cells_total", "561"),
    ] {
        let ev = row6
            .expected
            .iter()
            .find(|e| e.name == name)
            .expect("row 6 expected");
        assert_eq!(ev.value, val);
        assert_eq!(ev.kind, "exact");
    }

    let row5 = reg.get("PILOT-PT-05").expect("row 5");
    let r27 = row5
        .expected
        .iter()
        .find(|e| e.name == "bayes_success_3_reads")
        .expect("27/32");
    assert_eq!(r27.value, "27/32");
    assert_eq!(r27.kind, "exact");

    let row8 = reg.get("PILOT-PT-08").expect("row 8");
    let warm = row8
        .expected
        .iter()
        .find(|e| e.name == "median_time_ratio_warm")
        .expect("1.345");
    assert_eq!(warm.value, "1.345");
    assert_eq!(warm.kind, "band");
    assert!(warm.min.is_some() && warm.max.is_some());

    let row17 = reg.get("PILOT-PT-17").expect("row 17");
    let sr = row17
        .expected
        .iter()
        .find(|e| e.name == "spectral_radius_measured_current_ff")
        .expect("0.9207");
    assert_eq!(sr.value, "0.9207");
    assert_eq!(sr.kind, "printed-digits");

    let row19 = reg.get("PILOT-PT-19").expect("row 19");
    let ku = row19
        .expected
        .iter()
        .find(|e| e.name == "kappa_u_ge_1_share_pct")
        .expect("37 to 64%");
    assert_eq!(ku.value, "37 to 64%");
    assert_eq!(ku.kind, "range");
    assert_eq!(ku.min.as_deref(), Some("37"));
    assert_eq!(ku.max.as_deref(), Some("64"));
}

#[test]
fn counts_reproduce_only_if_equal() {
    let (root, mut reg) = load_seed_register();
    let scratch = scratch_dir("counts_equal");

    // 11,519 of 11,520 on PILOT-PT-01 -> differs.
    let row1_json = build_result_json(
        reg.get("PILOT-PT-01").expect("row 1"),
        None,
        None,
        CITED_ARCHIVE_COMMIT,
        CITED_ARCHIVE_SHA256,
        &[("states_agreed", "11519")],
        &[],
        "",
    );
    let out1 = append_plan_time_result(
        &mut reg,
        "PILOT-PT-01",
        row1_json.as_bytes(),
        &root,
        &scratch,
    )
    .expect("append row1 11519");
    assert_eq!(out1.derived_status, RerunStatus::Differs);

    // 560 of 561 docking cells on PILOT-PT-06 -> differs (never rounded to agreement).
    let row6_json = build_result_json(
        reg.get("PILOT-PT-06").expect("row 6"),
        None,
        None,
        CITED_ARCHIVE_COMMIT,
        CITED_ARCHIVE_SHA256,
        &[("lp_cells_agreed", "560")],
        &[],
        "",
    );
    let out6 = append_plan_time_result(
        &mut reg,
        "PILOT-PT-06",
        row6_json.as_bytes(),
        &root,
        &scratch,
    )
    .expect("append row6 560");
    assert_eq!(out6.derived_status, RerunStatus::Differs);

    // Negative control: forcing status = "reproduced" on a mismatching record fails completeness.
    reg.get_mut("PILOT-PT-06").expect("row 6").status = PilotStatus::Reproduced;
    let rep = check_plan_time_ledger(&reg, &root, false).expect("check ledger");
    assert!(
        !rep.is_ok()
            && rep
                .findings
                .iter()
                .any(|f| f.rule == "plan-time.false-reproduced"
                    && f.record_id.as_deref() == Some("PILOT-PT-06")),
        "record marked reproduced with mismatching exact value must fail check: {:?}",
        rep.findings
    );
}

#[test]
fn reproduced_requires_all_exact() {
    let (root, mut reg) = load_seed_register();
    let scratch = scratch_dir("all_exact");
    let json = build_result_json(
        reg.get("PILOT-PT-06").expect("row 6"),
        None,
        None,
        CITED_ARCHIVE_COMMIT,
        CITED_ARCHIVE_SHA256,
        &[("cells_admitted", "343")],
        &[],
        "",
    );
    let out = append_plan_time_result(&mut reg, "PILOT-PT-06", json.as_bytes(), &root, &scratch)
        .expect("append row6 343");
    assert_eq!(out.derived_status, RerunStatus::Differs);
    assert_eq!(
        reg.get("PILOT-PT-06").expect("row 6").status,
        PilotStatus::Differs
    );
}

#[test]
fn band_from_receipt() {
    let trials = [1.21, 1.24, 1.28, 1.32, 1.35, 1.39, 1.42, 1.45, 1.48];
    let (lo, hi) = band_from_trial_ratios(&trials).expect("non-empty finite ratios");
    assert!((lo - 1.21).abs() < 1e-12);
    assert!((hi - 1.48).abs() < 1e-12);
    assert!(value_in_band_f64(1.345, lo, hi));
    assert!(!value_in_band_f64(1.50, lo, hi));

    // Verify PILOT-PT-08 accepts inside-band median and rejects out-of-band 1.50.
    let (root, mut reg) = load_seed_register();
    let scratch = scratch_dir("band_row8");
    let out_of_band = build_result_json(
        reg.get("PILOT-PT-08").expect("row 8"),
        None,
        None,
        CITED_ARCHIVE_COMMIT,
        CITED_ARCHIVE_SHA256,
        &[("median_time_ratio_warm", "1.50")],
        &[],
        "",
    );
    let res = append_plan_time_result(
        &mut reg,
        "PILOT-PT-08",
        out_of_band.as_bytes(),
        &root,
        &scratch,
    )
    .expect("append row8 out-of-band");
    assert_eq!(res.derived_status, RerunStatus::Differs);
}

#[test]
fn ceiling_recomputed_from_rerun_residual() {
    assert_eq!(
        recompute_timing_ceiling("800.0", "500.0").as_deref(),
        Some("1.600")
    );
    assert_eq!(
        recompute_timing_ceiling("842.8", "575.7").as_deref(),
        Some("1.464")
    );

    // Appending a synthetic Row-9 re-run with full median 800.0 µs and residual 500.0 µs
    // must record ceiling 1.600 (not 1.46) on the appended result.
    let (root, mut reg) = load_seed_register();
    let scratch = scratch_dir("row9_ceiling");
    let json = build_result_json(
        reg.get("PILOT-PT-09").expect("row 9"),
        None,
        None,
        CITED_ARCHIVE_COMMIT,
        CITED_ARCHIVE_SHA256,
        &[
            ("composed_full_median", "800.0"),
            ("non_solver_residual", "500.0"),
            ("zero_cost_solver_ceiling_warm", "1.46"),
        ],
        &[],
        "",
    );
    let _out = append_plan_time_result(&mut reg, "PILOT-PT-09", json.as_bytes(), &root, &scratch)
        .expect("append row9 synthetic");
    let row9 = reg.get("PILOT-PT-09").expect("row 9");
    let ceil_val = row9.results[0]
        .values
        .iter()
        .find(|v| v.name == "zero_cost_solver_ceiling_warm")
        .expect("ceiling recorded");
    assert_eq!(
        ceil_val.observed, "1.600",
        "ceiling must be recomputed from 800.0 / 500.0"
    );
}

#[test]
fn limits_copied() {
    let (root, reg_orig) = load_seed_register();
    let common = load_common_limits(&root).expect("load 3 common limits from SRC-REC-05");
    assert_eq!(common.len(), 3);
    let scratch = scratch_dir("limits");

    let row6_limits = required_limits_for_record(reg_orig.get("PILOT-PT-06").expect("r6"), &common);
    assert_eq!(row6_limits.len(), 4);
    let row13_limits =
        required_limits_for_record(reg_orig.get("PILOT-PT-13").expect("r13"), &common);
    assert_eq!(row13_limits.len(), 3);

    // Helper to build JSON array string for limits.
    let fmt_limits = |lims: &[String]| -> String {
        let inner: Vec<String> = lims.iter().map(|s| json_escape(s)).collect();
        format!(",\n  \"limits\": [{}]", inner.join(", "))
    };

    // 1. Result without the three limits (only 2) is rejected.
    let mut reg = reg_orig.clone();
    let bad_two = build_result_json(
        reg.get("PILOT-PT-13").expect("r13"),
        None,
        None,
        CITED_ARCHIVE_COMMIT,
        CITED_ARCHIVE_SHA256,
        &[],
        &[],
        &fmt_limits(&common[..2]),
    );
    assert!(
        append_plan_time_result(&mut reg, "PILOT-PT-13", bad_two.as_bytes(), &root, &scratch)
            .is_err(),
        "missing a common limit must be rejected"
    );

    // 2. Result with altered text in one limit is rejected.
    let mut altered = common.clone();
    altered[0] = "Altered limit text.".to_owned();
    let bad_alt = build_result_json(
        reg.get("PILOT-PT-13").expect("r13"),
        None,
        None,
        CITED_ARCHIVE_COMMIT,
        CITED_ARCHIVE_SHA256,
        &[],
        &[],
        &fmt_limits(&altered),
    );
    assert!(
        append_plan_time_result(&mut reg, "PILOT-PT-13", bad_alt.as_bytes(), &root, &scratch)
            .is_err(),
        "altered limit text must be rejected"
    );

    // 3. Result on row 6 without its 4th limit (`limits_extra`) is rejected.
    let bad_r6 = build_result_json(
        reg.get("PILOT-PT-06").expect("r6"),
        None,
        None,
        CITED_ARCHIVE_COMMIT,
        CITED_ARCHIVE_SHA256,
        &[],
        &[],
        &fmt_limits(&common),
    );
    assert!(
        append_plan_time_result(&mut reg, "PILOT-PT-06", bad_r6.as_bytes(), &root, &scratch)
            .is_err(),
        "row 6 without fourth limit must be rejected"
    );

    // 4. Result on row 13 (no `limits_extra`) with the three common limits succeeds.
    let ok_r13 = build_result_json(
        reg.get("PILOT-PT-13").expect("r13"),
        None,
        None,
        CITED_ARCHIVE_COMMIT,
        CITED_ARCHIVE_SHA256,
        &[],
        &[],
        &fmt_limits(&common),
    );
    let out_r13 =
        append_plan_time_result(&mut reg, "PILOT-PT-13", ok_r13.as_bytes(), &root, &scratch)
            .expect("row 13 with exact 3 limits must succeed");
    assert_eq!(out_r13.derived_status, RerunStatus::Reproduced);
    assert_eq!(
        reg.get("PILOT-PT-13").expect("r13").results[0].limits,
        row13_limits
    );

    // 5. Omitting limits on row 6 copies all 4 required limits automatically.
    let auto_r6 = build_result_json(
        reg.get("PILOT-PT-06").expect("r6"),
        None,
        None,
        CITED_ARCHIVE_COMMIT,
        CITED_ARCHIVE_SHA256,
        &[],
        &[],
        "",
    );
    let out_r6 =
        append_plan_time_result(&mut reg, "PILOT-PT-06", auto_r6.as_bytes(), &root, &scratch)
            .expect("row 6 auto-copied limits must succeed");
    assert_eq!(out_r6.derived_status, RerunStatus::Reproduced);
    assert_eq!(
        reg.get("PILOT-PT-06").expect("r6").results[0].limits,
        row6_limits
    );
}

#[test]
fn rerun_status_mapping() {
    let (root, mut reg) = load_seed_register();
    let scratch = scratch_dir("status_map");

    // `registered` -> `not-run`
    assert_eq!(
        rerun_status_in(&reg, "PILOT-PT-06", Some(&root), None),
        Some(RerunStatus::NotRun)
    );
    // `SRC-CHK-13` -> `not-run` while S3 has no result
    assert_eq!(
        status_of_source_in(&reg, "SRC-CHK-13", Some(&root), None),
        RerunStatus::NotRun
    );
    // `SRC-CHK-24` (uncovered) -> `not-run`
    assert_eq!(
        status_of_source_in(&reg, "SRC-CHK-24", Some(&root), None),
        RerunStatus::NotRun
    );
    assert_eq!(
        status_of_source_in(&reg, "SRC-CHK-25", Some(&root), None),
        RerunStatus::NotRun
    );

    // Appending reproducing result to S3 moves `SRC-CHK-13` -> `reproduced`.
    let s3_json = build_result_json(
        reg.get("PILOT-PT-S3").expect("S3"),
        None,
        None,
        CITED_ARCHIVE_COMMIT,
        CITED_ARCHIVE_SHA256,
        &[],
        &[],
        "",
    );
    let out_s3 =
        append_plan_time_result(&mut reg, "PILOT-PT-S3", s3_json.as_bytes(), &root, &scratch)
            .expect("append S3");
    assert_eq!(out_s3.derived_status, RerunStatus::Reproduced);
    assert_eq!(
        status_of_source_in(&reg, "SRC-CHK-13", Some(&scratch), None),
        RerunStatus::Reproduced
    );

    // `SRC-CHK-16` and `SRC-CHK-17` both follow row 17.
    assert_eq!(
        status_of_source_in(&reg, "SRC-CHK-16", Some(&scratch), None),
        RerunStatus::NotRun
    );
    assert_eq!(
        status_of_source_in(&reg, "SRC-CHK-17", Some(&scratch), None),
        RerunStatus::NotRun
    );
    let r17_json = build_result_json(
        reg.get("PILOT-PT-17").expect("row 17"),
        None,
        None,
        CITED_ARCHIVE_COMMIT,
        CITED_ARCHIVE_SHA256,
        &[],
        &[],
        "",
    );
    append_plan_time_result(
        &mut reg,
        "PILOT-PT-17",
        r17_json.as_bytes(),
        &root,
        &scratch,
    )
    .expect("append row 17");
    assert_eq!(
        status_of_source_in(&reg, "SRC-CHK-16", Some(&scratch), None),
        RerunStatus::Reproduced
    );
    assert_eq!(
        status_of_source_in(&reg, "SRC-CHK-17", Some(&scratch), None),
        RerunStatus::Reproduced
    );
}

#[test]
fn two_results_one_differs() {
    let (root, mut reg) = load_seed_register();
    let scratch = scratch_dir("two_results");

    // 1. Reproducing cited-revision result -> reproduced.
    let cited = build_result_json(
        reg.get("PILOT-PT-06").expect("row 6"),
        None,
        None,
        CITED_ARCHIVE_COMMIT,
        CITED_ARCHIVE_SHA256,
        &[],
        &[],
        "",
    );
    let out1 = append_plan_time_result(&mut reg, "PILOT-PT-06", cited.as_bytes(), &root, &scratch)
        .expect("append cited");
    assert_eq!(out1.derived_status, RerunStatus::Reproduced);
    assert_eq!(out1.result_count, 1);

    // 2. Differing working-tree result -> differs, with BOTH results kept.
    let wt_diff = build_result_json(
        reg.get("PILOT-PT-06").expect("row 6"),
        None,
        None,
        WORKING_TREE_ARCHIVE_COMMIT,
        WORKING_TREE_ARCHIVE_SHA256,
        &[("cells_admitted", "343")],
        &[],
        "",
    );
    let out2 =
        append_plan_time_result(&mut reg, "PILOT-PT-06", wt_diff.as_bytes(), &root, &scratch)
            .expect("append working-tree diff");
    assert_eq!(out2.derived_status, RerunStatus::Differs);
    assert_eq!(out2.result_count, 2);
    let rec = reg.get("PILOT-PT-06").expect("row 6");
    assert_eq!(rec.results.len(), 2, "both results must be kept");
    assert_eq!(rec.results[0].verdict, PilotStatus::Reproduced);
    assert_eq!(rec.results[1].verdict, PilotStatus::Differs);
}

#[test]
fn cited_revision_first() {
    let (root, mut reg) = load_seed_register();
    let scratch = scratch_dir("cited_first");

    // Working-tree digest `9620da42...` alone stays `not-run` for the cited comparison.
    let wt_only = build_result_json(
        reg.get("PILOT-PT-06").expect("row 6"),
        None,
        None,
        WORKING_TREE_ARCHIVE_COMMIT,
        WORKING_TREE_ARCHIVE_SHA256,
        &[],
        &[],
        "",
    );
    let out = append_plan_time_result(&mut reg, "PILOT-PT-06", wt_only.as_bytes(), &root, &scratch)
        .expect("append working-tree only");
    assert_eq!(out.derived_status, RerunStatus::NotRun);
    assert!(!out.cited_revision_run);
    assert_eq!(out.result_count, 1);
    assert!(
        out.note.as_deref().is_some_and(|n| n.contains("a635b91")),
        "note should explain missing cited revision: {:?}",
        out.note
    );

    let derived =
        derive_plan_time_status(reg.get("PILOT-PT-06").expect("r6"), Some(&scratch), None);
    assert_eq!(derived.rerun_status, RerunStatus::NotRun);
    assert!(!derived.cited_revision_run);

    // Adding the cited-revision reproducing run transitions to `reproduced`.
    let cited = build_result_json(
        reg.get("PILOT-PT-06").expect("row 6"),
        None,
        None,
        CITED_ARCHIVE_COMMIT,
        CITED_ARCHIVE_SHA256,
        &[],
        &[],
        "",
    );
    let out2 = append_plan_time_result(&mut reg, "PILOT-PT-06", cited.as_bytes(), &root, &scratch)
        .expect("append cited");
    assert_eq!(out2.derived_status, RerunStatus::Reproduced);
    assert!(out2.cited_revision_run);
    assert_eq!(out2.result_count, 2);
}

#[test]
fn conditioning_single_owner() {
    let (root, reg) = load_live_register();
    for id in ["PILOT-PT-19", "PILOT-PT-20"] {
        let rec = reg.get(id).expect("row exists");
        assert_eq!(rec.rerun_owner.as_deref(), Some("N38a-11"));
        assert_eq!(rec.rerun_owners, vec!["N38a-11".to_owned()]);
    }

    // Plant a second owner `N00-35` on row 19 in TOML and verify `unexpected-owner`.
    let raw = fs::read_to_string(root.join(PILOTS_PATH)).expect("read pilots.toml");
    let needle = "id = \"PILOT-PT-19\"";
    let idx = raw.find(needle).expect("find PILOT-PT-19");
    let (head, tail) = raw.split_at(idx);
    let mutated_tail = tail.replacen(
        "rerun_owner = \"N38a-11\"",
        "rerun_owner = [\"N38a-11\", \"N00-35\"]",
        1,
    );
    assert_ne!(
        tail, mutated_tail,
        "mutation must change row 19 rerun_owner"
    );
    let mutated = format!("{head}{mutated_tail}");

    let mutated_reg = parse_and_validate(
        mutated.as_bytes(),
        "mutated_pilots.toml",
        LoadOptions::default().with_receipt_checks(false),
    )
    .expect("structural parse succeeds so completeness reports unexpected-owner");
    let report = check_plan_time_ledger(&mutated_reg, &root, false).expect("check ledger");
    assert!(
        report.findings.iter().any(|f| {
            f.record_id.as_deref() == Some("PILOT-PT-19")
                && f.reason == Some(HarnessReason::UnexpectedOwner)
        }),
        "planted second owner on row 19 must be reported as unexpected-owner: {:?}",
        report.findings
    );
}

#[test]
fn ledger_and_sources_agree() {
    let (root, mut reg) = load_live_register();
    let mismatches = check_ledger_and_sources_agree(&reg, &root).expect("cross-check runs");
    assert!(
        mismatches.is_empty(),
        "live plan-time ledger must agree with registries/sources.toml: {mismatches:?}"
    );

    // Planted transcription error: Row 9 ceiling set to withdrawn `1.43` (1.345 / 0.94).
    let row9 = reg.get_mut("PILOT-PT-09").expect("row 9");
    let ceil = row9
        .expected
        .iter_mut()
        .find(|e| e.name == "zero_cost_solver_ceiling_warm")
        .expect("ceiling expected value");
    ceil.value = "1.43".to_owned();

    let planted = check_ledger_and_sources_agree(&reg, &root).expect("cross-check runs");
    assert_eq!(planted.len(), 1, "expected 1 mismatch: {planted:?}");
    let mm = &planted[0];
    assert_eq!(mm.rule, RULE_EXPECTED_DIFFERS_FROM_SOURCE);
    assert_eq!(mm.record_id, "PILOT-PT-09");
    assert_eq!(mm.source_id, "SRC-CHK-09");
    assert_eq!(mm.ledger_value, "1.43");
    assert_eq!(mm.source_value, "1.4640");
}

#[test]
fn one_identity_only_here() {
    let (_root, reg) = load_live_register();
    let row16 = reg.get("PILOT-PT-16").expect("PILOT-PT-16");
    let get_u64 = |name: &str| -> u64 {
        row16
            .expected
            .iter()
            .find(|e| e.name == name)
            .expect("expected field present")
            .value
            .parse::<u64>()
            .expect("integer")
    };
    let pass_both = get_u64("cases_pass_both");
    let fail_both = get_u64("cases_fail_both");
    let agree = get_u64("cases_agree");
    assert_eq!(pass_both, 7);
    assert_eq!(fail_both, 87);
    assert_eq!(pass_both + fail_both, agree);
    assert_eq!(agree, 94);
}

#[test]
fn completeness_all_twenty_and_header_disclaimer() {
    let (root, reg) = load_live_register();
    let scratch = scratch_dir("complete_20");

    // With all results cleared (seed baseline), requiring all 20 fails naming all 20.
    let mut seed_reg = reg.clone();
    for id in PLAN_TIME_TWENTY_IDS {
        seed_reg.get_mut(id).expect("row").results.clear();
    }
    let seed_initial = check_plan_time_ledger(&seed_reg, &root, true).expect("check seed");
    assert!(!seed_initial.is_ok());
    assert_eq!(seed_initial.missing_reruns.len(), 20);
    assert!(!seed_initial.gate_gaunt_08_rerun_clause_met);

    // Live ledger has 20 tracked rows: reproduced, differing (a recorded difference, such as
    // PILOT-PT-09's host timings under BD-043) and not run.
    let initial = check_plan_time_ledger(&reg, &root, false).expect("check live initial");
    assert!(
        initial.is_ok(),
        "live ledger must be valid: {:?}",
        initial.findings
    );
    let live_differs = PLAN_TIME_TWENTY_IDS
        .iter()
        .filter(|id| rerun_status_in(&reg, id, Some(&root), None) == Some(RerunStatus::Differs))
        .count();
    assert_eq!(initial.differing_count, live_differs);
    assert_eq!(
        initial.reproduced_count + initial.differing_count + initial.not_run_count,
        20
    );

    // The completeness logic runs on the seed state, so it does not depend on which rows main
    // has re-run or on whether a recorded re-run differs: append reproducing results to all
    // twenty plan-time rows (leaving S4 not-run).
    let mut reg = seed_reg;
    for id in PLAN_TIME_TWENTY_IDS {
        let rec_clone = reg.get(id).expect("row").clone();
        if !rec_clone.results.is_empty() {
            continue;
        }
        let (rev, dig) = if rec_clone
            .bundle_receipt
            .as_deref()
            .is_some_and(|r| r.starts_with("sha256:"))
        {
            (CITED_ARCHIVE_COMMIT, CITED_ARCHIVE_SHA256)
        } else {
            ("", "")
        };
        let payload = build_result_json(&rec_clone, None, None, rev, dig, &[], &[], "");
        let outcome = append_plan_time_result(&mut reg, id, payload.as_bytes(), &root, &scratch)
            .expect("append reproducing result");
        assert_eq!(
            outcome.derived_status,
            RerunStatus::Reproduced,
            "{id} must reproduce: {:?}",
            outcome.mismatches
        );
    }

    let complete = check_plan_time_ledger(&reg, &root, true).expect("check complete");
    assert!(
        complete.is_ok(),
        "all 20 reproduced must pass: {:?}",
        complete.findings
    );
    assert_eq!(complete.rerun_count, 20);
    assert_eq!(complete.reproduced_count, 20);
    assert_eq!(complete.differing_count, 0);
    assert_eq!(complete.not_run_count, 0);
    assert!(complete.gate_gaunt_08_rerun_clause_met);
    assert!(
        complete
            .summary_line
            .starts_with("pilots re-run 20 of 20, reproduced 20, differing 0"),
        "unexpected summary line: {}",
        complete.summary_line
    );
    // S4 stays not-run and is excluded from the M0 20-of-20 summary.
    let s4_status = complete
        .supplementary_statuses
        .iter()
        .find(|s| s.id == "PILOT-PT-S4")
        .expect("S4 status");
    assert_eq!(s4_status.rerun_status, RerunStatus::NotRun);

    // Every report generated from the ledger carries the mandatory disclaimer in its header.
    let txt_report = render_plan_time_report(&complete);
    assert!(
        txt_report.contains("none uses FrankenSim dynamics, contact or a real sensor pipeline"),
        "plan-time report header missing disclaimer"
    );
    let md_printout = render_pilots_markdown(&reg, Some(&root), None);
    assert!(
        md_printout.contains("none uses FrankenSim dynamics, contact or a real sensor pipeline"),
        "pilots.md printout header missing disclaimer"
    );

    // Negative control (`missing-rerun`): removing PILOT-PT-06's result fails naming PILOT-PT-06.
    reg.get_mut("PILOT-PT-06").expect("r6").results.clear();
    reg.get_mut("PILOT-PT-06").expect("r6").status = PilotStatus::Registered;
    let planted = check_plan_time_ledger(&reg, &root, true).expect("check planted");
    assert!(!planted.is_ok());
    assert!(!planted.gate_gaunt_08_rerun_clause_met);
    assert_eq!(planted.missing_reruns, vec!["PILOT-PT-06".to_owned()]);
    assert!(
        planted
            .findings
            .iter()
            .any(|f| f.record_id.as_deref() == Some("PILOT-PT-06"))
    );
}

#![deny(unsafe_code)]

//! Conformance and negative-control tests for the Delivery refusal vocabulary (`N41-REF`).
//!
//! Run as: `FROB_TEST_SEED=0 cargo test -p frob-conformance --test reasons_delivery`
//! Honors `FROB_REGISTRY_ROOT` / `FROB_CONFORMANCE_ROOT` for scratch registry negative controls
//! (used by `scripts/e2e/delivery_reasons.sh`). Never deletes files or directories (COMMON.md 9b).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::e2e::line::{run_emit, run_exec};
use frob_conformance::e2e::lint::lint_log_file;
use frob_conformance::reasons::{
    DELIVERY_PROVISIONAL_NAMES, DELIVERY_PUBLIC_CODES, DELIVERY_REACHABILITY,
    EMBEDDED_REASONS_TOML, HarnessReason, PublicCodeRef, REASONS_PATH, RETIRED_HARNESS_REASONS,
    ReasonKind, ReasonRegistry, VALID_HARNESS_EXITS, check_code_310_scoping,
    check_delivery_public_codes, check_provisional_names, find_conformance_owned_public_codes,
    find_unknown_public_codes, load_public_refusals, scan_delivery_scripts_for_prose_matching,
    scan_script_text_for_prose_matching, scan_source_tree_for_unregistered_reasons,
    scan_text_for_reasons, validate_release_visibility_contract, workspace_root,
};
use frob_core::registry::refusals::RefusalRegistry;

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-AzureCarp")
        .join(format!("reasons-delivery-{label}-{nanos}-{seq}"));
    fs::create_dir_all(&dir).expect("create scratch directory");
    dir
}

fn strip_reason_block(toml_text: &str, target_id: &str) -> String {
    let needle = format!("id = \"{target_id}\"");
    let parts: Vec<&str> = toml_text.split("[[reason]]").collect();
    assert!(
        parts.len() > 1,
        "reasons.toml must contain [[reason]] blocks"
    );
    let mut kept = vec![parts[0]];
    let mut removed = 0usize;
    for blk in &parts[1..] {
        if blk.contains(&needle) {
            removed += 1;
        } else {
            kept.push(blk);
        }
    }
    assert_eq!(
        removed, 1,
        "expected exactly one [[reason]] block for `{target_id}`, found {removed}"
    );
    kept.join("[[reason]]")
}

fn svec(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

// ============================================================================
// 1. every_reason_registered
// ============================================================================

#[test]
fn every_reason_registered() {
    let root = workspace_root();
    let reg = ReasonRegistry::load_from_root(&root).unwrap_or_else(|e| panic!("{e}"));
    reg.validate_against_enum()
        .unwrap_or_else(|e| panic!("{e}"));

    // All 71 Delivery harness reasons (70 table rows + Round-4 Note 2 `moonshot-transition-refused`)
    // exist in `reasons.toml` with non-empty meaning, tool list, and ranked repairs.
    assert_eq!(HarnessReason::DELIVERY.len(), 71);
    let mut seen_delivery = BTreeSet::new();
    for &variant in HarnessReason::DELIVERY {
        let id = variant.as_str();
        assert!(
            seen_delivery.insert(id),
            "duplicate Delivery reason `{id}` in HarnessReason::DELIVERY"
        );
        let rec = reg
            .get(id)
            .unwrap_or_else(|| panic!("reason=removed delivery reason `{id}` missing"));
        assert!(!rec.tool.is_empty(), "reason `{id}` missing tool");
        assert!(
            !rec.meaning.trim().is_empty(),
            "reason `{id}` missing meaning"
        );
        assert!(
            !rec.repairs.is_empty(),
            "reason `{id}` missing ranked repairs"
        );
    }

    // All 10 reused Gauntlet reasons + `moonshot-cap` remain present (reused, not redefined).
    assert_eq!(HarnessReason::DELIVERY_REUSED.len(), 10);
    for &reused in HarnessReason::DELIVERY_REUSED {
        assert!(
            reg.contains(reused.as_str()),
            "reused Gauntlet reason `{}` missing from reasons.toml",
            reused.as_str()
        );
    }
    let mcap = reg
        .get("moonshot-cap")
        .expect("reused `moonshot-cap` must exist");
    assert!(
        mcap.has_tool("N41-09"),
        "moonshot-cap must name N41-09 in tool list: {:?}",
        mcap.tool
    );

    // Round-4 Review Note 2: `moonshot-transition-refused` registered with tool N41-09, exit 3,
    // and its four ranked repairs.
    let mtr = reg
        .get("moonshot-transition-refused")
        .expect("Round-4 Note 2: moonshot-transition-refused must be registered");
    assert_eq!(mtr.exit, 3);
    assert!(mtr.has_tool("N41-09") && mtr.has_tool("moonshot-transition"));
    assert_eq!(mtr.repairs.len(), 4);

    // Retired `upstream-without-mirror` is absent from `reasons.toml` and `HarnessReason`.
    assert!(RETIRED_HARNESS_REASONS.contains(&"upstream-without-mirror"));
    assert!(
        !reg.contains("upstream-without-mirror"),
        "retired reason `upstream-without-mirror` must not be registered"
    );
    assert!(
        HarnessReason::parse("upstream-without-mirror").is_none(),
        "retired reason `upstream-without-mirror` must not parse as HarnessReason"
    );

    // Negative control: re-registering retired `upstream-without-mirror` fails load with reason=reused.
    let planted_retired = format!(
        "{EMBEDDED_REASONS_TOML}\n[[reason]]\nid = \"upstream-without-mirror\"\ntool = [\"lifecycle-check\"]\nmeaning = \"retired\"\nrepairs = [\"do not reuse\"]\nexit = 3\n"
    );
    let retired_err = ReasonRegistry::from_bytes(planted_retired.as_bytes(), REASONS_PATH)
        .expect_err("retired reason `upstream-without-mirror` must fail registry load");
    assert!(
        retired_err.to_string().starts_with("reason=reused"),
        "expected reason=reused on retired id, got: {retired_err}"
    );

    // Source scan across frob-conformance and scripts/e2e finds zero unregistered `reason=` literals,
    // and catches a planted tool printing retired `upstream-without-mirror` or an unregistered slug.
    let unregistered = scan_source_tree_for_unregistered_reasons(&root, &reg)
        .expect("scan source tree for unregistered reasons");
    assert!(
        unregistered.is_empty(),
        "unregistered `reason=` literals found: {unregistered:?}"
    );
    let retired_src = format!(
        "eprintln!(\"{}=upstream-without-mirror retired\");\n",
        "reason"
    );
    let occs = scan_text_for_reasons("planted_delivery_tool.rs", &retired_src);
    assert_eq!(occs.len(), 1);
    assert!(
        !reg.contains(&occs[0].reason),
        "tool printing retired upstream-without-mirror must fail registration check"
    );

    // No delivery or conformance tool owns a public FROB-REF code in registries/refusals.toml.
    let public_reg = load_public_refusals(&root).expect("load registries/refusals.toml");
    let owned = find_conformance_owned_public_codes(&public_reg);
    assert!(
        owned.is_empty(),
        "delivery/conformance must not own public refusal codes: {owned:?}"
    );
}

// ============================================================================
// 2. every_reason_reachable
// ============================================================================

#[test]
fn every_reason_reachable() {
    assert_eq!(
        DELIVERY_REACHABILITY.len(),
        HarnessReason::DELIVERY.len(),
        "every Delivery reason must map 1-to-1 to a planted reachability record"
    );

    let mut mapped = BTreeSet::new();
    for entry in DELIVERY_REACHABILITY {
        let id = entry.reason.as_str();
        assert!(
            mapped.insert(id),
            "duplicate reachability mapping for `{id}`"
        );
        assert!(
            !entry.owner_bead.trim().is_empty(),
            "reason `{id}` missing owner_bead"
        );
        assert!(
            entry.milestone.starts_with('M'),
            "reason `{id}` invalid milestone `{}`",
            entry.milestone
        );
        assert!(
            !entry.planted_case.trim().is_empty(),
            "reason `{id}` has no planted case"
        );
        assert!(
            !entry.e2e_script.trim().is_empty(),
            "reason `{id}` has no E2E script mapping"
        );
    }

    for &variant in HarnessReason::DELIVERY {
        assert!(
            mapped.contains(variant.as_str()),
            "Delivery reason `{}` has no planted reachability case",
            variant.as_str()
        );
    }
    assert!(
        !mapped.contains("upstream-without-mirror"),
        "retired upstream-without-mirror must not be counted in reachability"
    );

    // Spot-check the specific planted-case bindings named in N41-REF.
    let find_case = |r: HarnessReason| {
        DELIVERY_REACHABILITY
            .iter()
            .find(|e| e.reason == r)
            .expect("mapped reason")
    };
    assert_eq!(
        find_case(HarnessReason::RiskFieldInvalid).planted_case,
        "invalid_field_rejected"
    );
    assert_eq!(
        find_case(HarnessReason::OpenDefaultBlocksExit).planted_case,
        "default_behind_not_run_gate_named"
    );
    assert!(
        find_case(HarnessReason::SessionSiblingChanged)
            .planted_case
            .contains("siblings_unchanged_by_step")
    );
    assert_eq!(
        find_case(HarnessReason::MoonshotTransitionRefused).owner_bead,
        "N41-09"
    );

    // Negative control: a registered reason absent from the reachability table is detected.
    let truncated: BTreeSet<&str> = DELIVERY_REACHABILITY
        .iter()
        .filter(|e| e.reason != HarnessReason::ReleaseVisibility)
        .map(|e| e.reason.as_str())
        .collect();
    let unreachable: Vec<&str> = HarnessReason::DELIVERY
        .iter()
        .map(|r| r.as_str())
        .filter(|id| !truncated.contains(id))
        .collect();
    assert_eq!(
        unreachable,
        vec!["release-visibility"],
        "unreachable registered reason must be caught"
    );
}

// ============================================================================
// 3. reason_line_is_first_line
// ============================================================================

#[test]
fn reason_line_is_first_line() {
    for &variant in HarnessReason::DELIVERY {
        let formatted = variant.format_failure_line("subject=row-1 first repair");
        let first_line = formatted.lines().next().expect("non-empty output");
        assert!(
            first_line.starts_with(&format!("reason={} ", variant.as_str())),
            "first line must begin with reason=<id>, got: {first_line}"
        );
    }

    // Removing `release-visibility` from scratch `reasons.toml` fails validation with `reason=`
    // and `release-visibility` on the very first line of the error message.
    let stripped = strip_reason_block(EMBEDDED_REASONS_TOML, "release-visibility");
    let scratch_reg =
        ReasonRegistry::from_bytes(stripped.as_bytes(), REASONS_PATH).expect("parse scratch");
    let err = scratch_reg
        .validate_against_enum()
        .expect_err("missing release-visibility must fail");
    let err_str = err.to_string();
    let first = err_str.lines().next().expect("non-empty error");
    assert!(
        first.starts_with("reason=removed") && first.contains("release-visibility"),
        "expected reason=removed naming release-visibility on line 1, got: {first}"
    );
}

// ============================================================================
// 4. exit_conventions
// ============================================================================

#[test]
fn exit_conventions() {
    let reg = ReasonRegistry::load_embedded().expect("embedded reasons.toml must load");

    // No reason in the entire registry uses exit 1; all exits lie in {0, 3, 101}.
    for rec in reg.records() {
        assert_ne!(rec.exit, 1, "reason `{}` must never exit 1", rec.id);
        assert!(
            VALID_HARNESS_EXITS.contains(&rec.exit),
            "reason `{}` exit {} outside {:?}",
            rec.id,
            rec.exit,
            VALID_HARNESS_EXITS
        );
        for &alt in &rec.alt_exits {
            assert_ne!(alt, 1, "reason `{}` alt_exit must never be 1", rec.id);
            assert!(VALID_HARNESS_EXITS.contains(&alt));
        }
    }

    // Warnings exit 0.
    for warn_id in [
        "tracker-later-milestone-dep",
        "tracker-see-section",
        "tracker-exit-waits-on-upstream",
    ] {
        let rec = reg.get(warn_id).expect("warning reason present");
        assert_eq!(rec.exit, 0, "warning `{warn_id}` must exit 0");
        assert_eq!(rec.kind, ReasonKind::Warning);
    }
    // `tracker-see-section` warns at M0 (exit 0) and fails from M1 (exit 3 / 101).
    let see_sec = reg.get("tracker-see-section").expect("tracker-see-section");
    assert!(see_sec.allows_exit(0) && see_sec.allows_exit(3));

    // Refusing commands and xtask checks exit non-zero (3, never 1).
    for cmd_id in [
        "risk-no-reading",
        "risk-fired-no-outcome",
        "plant-missed",
        "premortem-warning-unanswered",
        "open-decided-by-silence",
        "open-default-blocks-exit",
        "tracker-cycle",
        "fallback-without-adr",
        "session-record-invalid",
        "done-clause-invalid",
        "release-rule-1",
        "release-rule-9",
        "release-visibility",
        "rubric-not-offered",
        "release-evidence-kind",
        "release-disposition",
        "moonshot-transition-refused",
    ] {
        let rec = reg.get(cmd_id).expect("command reason present");
        assert_eq!(rec.exit, 3, "refusing command `{cmd_id}` must exit 3");
    }

    // Negative control: a Delivery row with exit = 1 is rejected on load.
    let bad_exit_1 = "schema = \"frob.gauntlet.reasons/1\"\n\n[[reason]]\nid = \"release-visibility\"\ntool = [\"release-checker\"]\nmeaning = \"m\"\nrepairs = [\"r\"]\nexit = 1\n";
    let err = ReasonRegistry::from_bytes(bad_exit_1.as_bytes(), "scratch.toml")
        .expect_err("exit = 1 must be refused");
    assert!(err.to_string().contains("exit 1"));
}

// ============================================================================
// 5. release_visibility_registered
// ============================================================================

#[test]
fn release_visibility_registered() {
    let reg = ReasonRegistry::load_embedded().expect("embedded reasons.toml must load");
    validate_release_visibility_contract(&reg).expect("release-visibility contract must hold");

    // Verify exact nine release-rule reasons plus `release-visibility` (checked before them).
    for idx in 1..=9 {
        let id = format!("release-rule-{idx}");
        let rec = reg
            .get(&id)
            .unwrap_or_else(|| panic!("missing release rule `{id}`"));
        assert_eq!(rec.exit, 3);
        assert!(rec.has_tool("N41-27"));
    }
    let vis = reg
        .get("release-visibility")
        .expect("release-visibility registered");
    assert!(vis.has_tool("N41-27") && vis.has_tool("N41-05") && vis.has_tool("visibility-guard"));
    assert_eq!(vis.exit, 3);
    assert!(vis.allows_exit(0));
    assert!(vis.meaning.contains("before rules 1-9"));

    // Negative control: removing `release-visibility` fails `validate_release_visibility_contract`.
    let stripped = strip_reason_block(EMBEDDED_REASONS_TOML, "release-visibility");
    let scratch =
        ReasonRegistry::from_bytes(stripped.as_bytes(), REASONS_PATH).expect("parse scratch");
    let err = validate_release_visibility_contract(&scratch)
        .expect_err("missing release-visibility must fail contract check");
    assert!(err.contains("release-visibility"));
}

// ============================================================================
// 6. cited_public_codes_exist_with_meaning (N41-REF + Round-4 Review Note 1)
// ============================================================================

#[test]
fn cited_public_codes_exist_with_meaning() {
    let root = workspace_root();
    let public_reg = load_public_refusals(&root).expect("load registries/refusals.toml");

    // All 37 unique public codes from N41-REF's table are carried as data with exact exit rules:
    // 704, 741, 760, 761 -> exit 4; 731, 733, 840 -> exit 5; the remaining 30 -> exit 3.
    assert_eq!(DELIVERY_PUBLIC_CODES.len(), 37);
    let mut seen = BTreeSet::new();
    let exit_4: BTreeSet<u16> = [704, 741, 760, 761].into_iter().collect();
    let exit_5: BTreeSet<u16> = [731, 733, 840].into_iter().collect();

    for entry in DELIVERY_PUBLIC_CODES {
        assert!(
            seen.insert(entry.code),
            "duplicate code `{}` in DELIVERY_PUBLIC_CODES",
            entry.code
        );
        assert_eq!(entry.code, format!("FROB-REF-{:03}", entry.number));
        assert!(!entry.meaning.trim().is_empty());
        let expected = if exit_4.contains(&entry.number) {
            4
        } else if exit_5.contains(&entry.number) {
            5
        } else {
            3
        };
        assert_eq!(
            entry.expected_exit, expected,
            "{} must have expected exit {expected}",
            entry.code
        );
    }

    // Per Round-4 Review Note 1: check `[exit_rule]` agreement for all 37 codes AND check every
    // cited code already landed in `registries/refusals.toml` (currently 7 codes: 704, 761, 816,
    // 862, 863, 864, 866; automatically covers additional codes as later chapter REF beads land).
    let errs = check_delivery_public_codes(&public_reg);
    assert!(
        errs.is_empty(),
        "DELIVERY_PUBLIC_CODES check failed against refusals.toml: {errs:?}"
    );
    let landed_codes = [
        "FROB-REF-704",
        "FROB-REF-761",
        "FROB-REF-816",
        "FROB-REF-862",
        "FROB-REF-863",
        "FROB-REF-864",
        "FROB-REF-866",
    ];
    let unknown_landed = find_unknown_public_codes(landed_codes, &public_reg);
    assert!(
        unknown_landed.is_empty(),
        "expected landed Delivery public codes in refusals.toml: {unknown_landed:?}"
    );

    // Negative control 1: an unregistered code `FROB-REF-999` fails lookup.
    assert_eq!(
        find_unknown_public_codes(["FROB-REF-816", "FROB-REF-999"], &public_reg),
        vec!["FROB-REF-999".to_owned()]
    );

    // Negative control 2a: a scratch `refusals.toml` whose row exit for `FROB-REF-704`
    // disagrees with `[exit_rule].70x = 4` is rejected immediately on parse.
    let bad_row_exit = r#"schema = "frob.refusals/1"

[exit_rule]
"1xx" = 3
"2xx" = 3
"3xx" = 3
"4xx" = 3
"5xx" = 3
"6xx" = 6
"70x" = 4
"72x" = 5
"73x" = 5
"74x" = 4
"76x" = 4
"79x" = 5
"8xx" = 3
"9xx" = 9
conflict = []
integrity = []
capability = []

[[refusal]]
code = "FROB-REF-704"
meaning = "drifted exit code control"
defined_in = "§32.18"
exit = 3
retry = "after-change"
repairs = ["Approve compute envelope"]
raised_by = ["frob-launch"]
"#;
    assert!(
        RefusalRegistry::from_bytes(bad_row_exit.as_bytes()).is_err(),
        "row exit disagreeing with exit_rule.70x must fail RefusalRegistry::from_bytes"
    );

    // Negative control 2b: a scratch `refusals.toml` that reclassifies `FROB-REF-816` into
    // `exit_rule.capability` with exit 5 parses validly under `RefusalRegistry::from_bytes`,
    // then fails `check_delivery_public_codes` for disagreeing with N41-REF's expected exit 3.
    let bad_refusals = r#"schema = "frob.refusals/1"

[exit_rule]
"1xx" = 3
"2xx" = 3
"3xx" = 3
"4xx" = 3
"5xx" = 3
"6xx" = 6
"70x" = 4
"72x" = 5
"73x" = 5
"74x" = 4
"76x" = 4
"79x" = 5
"8xx" = 3
"9xx" = 9
conflict = []
integrity = []
capability = ["FROB-REF-816"]

[[refusal]]
code = "FROB-REF-816"
meaning = "drifted exit code control"
defined_in = "§37.12"
exit = 5
retry = "after-change"
repairs = ["Set authorization flags to false"]
raised_by = ["frob-core"]
"#;
    let bad_reg = RefusalRegistry::from_bytes(bad_refusals.as_bytes()).expect("parse bad refusals");
    let drift_errs = check_delivery_public_codes(&bad_reg);
    assert!(
        drift_errs
            .iter()
            .any(|e| e.contains("FROB-REF-816") && e.contains("disagrees")),
        "expected exit-drift failure for FROB-REF-816, got: {drift_errs:?}"
    );
}

// ============================================================================
// 7. code_310_cited_only_for_scene_packs
// ============================================================================

#[test]
fn code_310_cited_only_for_scene_packs() {
    let errs = check_code_310_scoping(DELIVERY_PUBLIC_CODES);
    assert!(
        errs.is_empty(),
        "FROB-REF-310 scoping check failed on DELIVERY_PUBLIC_CODES: {errs:?}"
    );

    // Verify 731 & 733 carry the derived-artifact export door (RISK-12 / stills / reports / weights).
    let c731 = DELIVERY_PUBLIC_CODES
        .iter()
        .find(|e| e.code == "FROB-REF-731")
        .expect("731 present");
    let c733 = DELIVERY_PUBLIC_CODES
        .iter()
        .find(|e| e.code == "FROB-REF-733")
        .expect("733 present");
    assert_eq!(c731.expected_exit, 5);
    assert_eq!(c733.expected_exit, 5);
    assert!(c731.invoked_in.contains("RISK-12"));

    // Negative control: citing FROB-REF-310 for a derived still/report fails scoping check.
    let planted_bad = [PublicCodeRef {
        code: "FROB-REF-310",
        number: 310,
        meaning: "A scene pack export check",
        invoked_in: "The plant of RISK-12 (still export)",
        expected_exit: 3,
        capability_exception: false,
    }];
    let bad_errs = check_code_310_scoping(&planted_bad);
    assert!(
        !bad_errs.is_empty(),
        "citing FROB-REF-310 on a still export must fail scoping check"
    );
}

// ============================================================================
// 8. no_prose_matching
// ============================================================================

#[test]
fn no_prose_matching() {
    let root = workspace_root();
    let findings = scan_delivery_scripts_for_prose_matching(&root)
        .expect("scan delivery scripts for prose matching");
    assert!(
        findings.is_empty(),
        "delivery scripts must match reason=<id> or FROB-REF-nnn, never message prose: {findings:?}"
    );

    // Negative control: a script grepping refusal message prose is caught.
    let bad_script = r#"#!/usr/bin/env bash
if grep -q "release cell lacks evidence" "$OUT"; then
  echo "matched prose"
fi
"#;
    let bad_hits = scan_script_text_for_prose_matching("planted_bad.sh", bad_script);
    assert_eq!(
        bad_hits.len(),
        1,
        "prose-matching grep must be caught: {bad_hits:?}"
    );

    // Positive control: matching an exact identifier (`reason=` or `FROB-REF-`) is allowed.
    let good_script = format!(
        "#!/usr/bin/env bash\ngrep -q \"{}=release-evidence-kind\" \"$OUT\"\ngrep -q \"FROB-REF-704\" \"$OUT\"\n",
        "reason"
    );
    let good_hits = scan_script_text_for_prose_matching("planted_good.sh", &good_script);
    assert!(
        good_hits.is_empty(),
        "identifier matching must pass cleanly: {good_hits:?}"
    );
}

// ============================================================================
// 9. provisional_names_pending (N41-REF + Round-4 Review Note 1)
// ============================================================================

#[test]
fn provisional_names_pending() {
    let root = workspace_root();
    assert_eq!(DELIVERY_PROVISIONAL_NAMES.len(), 3);

    let report = check_provisional_names(&root).expect("audit provisional refusal names");
    assert_eq!(report.entries.len(), 3);
    assert!(
        report.forbidden_emissions.is_empty(),
        "no assigned/merged provisional refusal name may be emitted in crates/*/src: {:?}",
        report.forbidden_emissions
    );

    // Check individual statuses:
    // - `randomize-no-interval` is already `assigned` (FROB-REF-571) in live refusal_allocations.toml.
    // - `prediction-changed-after-freeze` is `merged` into FROB-REF-883 (pointer: prediction).
    // - `prediction-after-outcome` is `held` (pending, interim FROB-REF-883).
    let by_name = |name: &str| {
        report
            .entries
            .iter()
            .find(|e| e.name == name)
            .unwrap_or_else(|| panic!("missing provisional entry `{name}`"))
    };
    let rand = by_name("randomize-no-interval");
    assert!(
        rand.found_in_ledger,
        "randomize-no-interval must resolve in live registries/refusal_allocations.toml"
    );
    assert!(
        rand.effective_status.forbids_provisional_emission(),
        "live randomize-no-interval is assigned ({:?}) and forbids provisional emission",
        rand.effective_status
    );
    assert_eq!(rand.ledger_assigned.as_deref(), Some("FROB-REF-571"));

    let pred_changed = by_name("prediction-changed-after-freeze");
    assert!(pred_changed.effective_status.forbids_provisional_emission());

    let pred_after = by_name("prediction-after-outcome");
    assert!(pred_after.effective_status.is_pending());

    // Negative control: a planted seed crate emitting the merged name
    // `prediction-changed-after-freeze` is caught by `check_provisional_names`.
    let ws = scratch_dir("provisional_merged_emit");
    fs::create_dir_all(ws.join("crates/frob-studio/src")).expect("mkdir scratch crate");
    fs::write(
        ws.join("crates/frob-studio/src/predict.rs"),
        "pub const BAD: &str = \"prediction-changed-after-freeze\";\n",
    )
    .expect("write planted seed file");
    let bad_report = check_provisional_names(&ws).expect("audit scratch tree");
    assert!(
        bad_report
            .forbidden_emissions
            .iter()
            .any(|hit| hit.contains("prediction-changed-after-freeze")),
        "emitting merged provisional name must fail check: {:?}",
        bad_report.forbidden_emissions
    );
}

// ============================================================================
// 10. e2e_linter_rejects_unregistered_delivery_reason
// ============================================================================

#[test]
fn e2e_linter_rejects_unregistered_delivery_reason() {
    let dir = scratch_dir("e2e_lint_delivery_reason");

    // 1) Registered delivery harness reason (`release-visibility`) lints clean.
    let good_log = dir.join("logs/delivery_ok/20261129T100000Z.ndjson");
    let good_tr = dir.join("logs/delivery_ok/20261129T100000Z.transcript.txt");
    let good_arts = dir.join("logs/delivery_ok/20261129T100000Z.artifacts");
    run_emit(&svec(&[
        "--log",
        &good_log.to_string_lossy(),
        "--transcript",
        &good_tr.to_string_lossy(),
        "--event",
        "start",
        "--run-id",
        "20261129T100000Z-aaaa1111",
        "--script",
        "delivery_ok",
        "--bead",
        "N41-REF",
        "--seed",
        "0",
        "--scale",
        "full",
    ]))
    .expect("emit start");
    run_emit(&svec(&[
        "--log",
        &good_log.to_string_lossy(),
        "--transcript",
        &good_tr.to_string_lossy(),
        "--event",
        "refusal",
        "--run-id",
        "20261129T100000Z-aaaa1111",
        "--script",
        "delivery_ok",
        "--bead",
        "N41-REF",
        "--step",
        "s1",
        "--seed",
        "0",
        "--reason",
        "release-visibility",
        "--pointer",
        "LICENSE",
        "--exit",
        "3",
        "--expected",
        "true",
        "--message",
        "release-checker: LICENSE differs from ADR-PROG-01",
        "--repairs",
        "Align the remote's visibility or the LICENSE file with ADR-PROG-01",
    ]))
    .expect("emit registered delivery refusal");
    run_exec(&svec(&[
        "--log",
        &good_log.to_string_lossy(),
        "--transcript",
        &good_tr.to_string_lossy(),
        "--artifacts-dir",
        &good_arts.to_string_lossy(),
        "--scratch-root",
        &dir.to_string_lossy(),
        "--run-id",
        "20261129T100000Z-aaaa1111",
        "--script",
        "delivery_ok",
        "--bead",
        "N41-REF",
        "--step",
        "s1",
        "--seed",
        "0",
        "--",
        "true",
    ]))
    .expect("emit cmd");
    run_emit(&svec(&[
        "--log",
        &good_log.to_string_lossy(),
        "--transcript",
        &good_tr.to_string_lossy(),
        "--event",
        "assert",
        "--run-id",
        "20261129T100000Z-aaaa1111",
        "--script",
        "delivery_ok",
        "--bead",
        "N41-REF",
        "--step",
        "s1",
        "--seed",
        "0",
        "--name",
        "ok",
        "--kind",
        "eq",
        "--status",
        "pass",
        "--observed",
        "0",
        "--expected",
        "0",
    ]))
    .expect("emit assert");
    run_emit(&svec(&[
        "--log",
        &good_log.to_string_lossy(),
        "--transcript",
        &good_tr.to_string_lossy(),
        "--event",
        "summary",
        "--run-id",
        "20261129T100000Z-aaaa1111",
        "--script",
        "delivery_ok",
        "--bead",
        "N41-REF",
        "--seed",
        "0",
        "--registries",
        "of-record",
    ]))
    .expect("emit summary");
    let good_findings = lint_log_file(&good_log, &[], None).expect("lint good log");
    assert!(
        good_findings.is_empty(),
        "registered delivery reason must lint clean: {good_findings:?}"
    );

    // 2) Negative control: unregistered or retired harness reason is rejected by `frob-e2e lint`.
    for bad_reason in ["not-a-delivery-reason", "upstream-without-mirror"] {
        let bad_log = dir.join(format!("logs_bad/{bad_reason}/20261129T100001Z.ndjson"));
        run_emit(&svec(&[
            "--log",
            &bad_log.to_string_lossy(),
            "--event",
            "start",
            "--run-id",
            "20261129T100001Z-bbbb2222",
            "--script",
            "delivery_bad",
            "--bead",
            "N41-REF",
            "--seed",
            "0",
            "--scale",
            "full",
        ]))
        .expect("emit start");
        run_emit(&svec(&[
            "--log",
            &bad_log.to_string_lossy(),
            "--event",
            "refusal",
            "--run-id",
            "20261129T100001Z-bbbb2222",
            "--script",
            "delivery_bad",
            "--bead",
            "N41-REF",
            "--step",
            "s1",
            "--seed",
            "0",
            "--reason",
            bad_reason,
            "--exit",
            "3",
            "--expected",
            "true",
            "--message",
            "planted unregistered refusal",
        ]))
        .expect("emit bad refusal");
        run_emit(&svec(&[
            "--log",
            &bad_log.to_string_lossy(),
            "--event",
            "summary",
            "--run-id",
            "20261129T100001Z-bbbb2222",
            "--script",
            "delivery_bad",
            "--bead",
            "N41-REF",
            "--seed",
            "0",
            "--registries",
            "of-record",
        ]))
        .expect("emit summary");
        let findings = lint_log_file(&bad_log, &[], None).expect("lint bad log");
        assert!(
            findings
                .iter()
                .any(|f| f.rule == "unknown-refusal-reason" && f.detail.contains(bad_reason)),
            "linter must reject `{bad_reason}` with unknown-refusal-reason: {findings:?}"
        );
    }
}

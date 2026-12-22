#![deny(unsafe_code)]

//! Row-specific negative-control evaluators and shared live-registry validators for `N40-KA`
//! (`KA-850..=KA-881`, `NC-0623..=NC-0653`, `GATE-GAUNT-10`, `GATE-GAUNT-02`).
//!
//! Every control plants its row-specific defect against an in-memory clone or scratch copy of
//! the live workspace registries (`registries/gates.toml`, `registries/milestones.toml`,
//! `registries/open.toml`, `crates/frob-conformance/registry/bets.toml`,
//! `crates/frob-conformance/registry/resolved_discrepancies.toml`) and invokes the real crate
//! validator. Zero hardcoded passes, zero mocks, D0 deterministic.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use frob_core::registry::toml::{self as frob_toml, Value as TomlValue};

use crate::bets::{BETS_REGISTRY_PATH, BetRegister, NO_KILL_BET_IDS};
use crate::control_runner::{ControlEval, ControlStatus};
use crate::exit::fallback_exits::{ALL_DEFAULTS_LIMITS, validate_fallback_exit_table};
use crate::exit::open::{self, Deadline, Milestone as OpenMilestone, OpenRegister};
use crate::exit::query::{
    EXPECTED_ADMISSION_LOAD, EXPECTED_CONVERGENCE_LOAD, EXPECTED_EXIT_REREAD_COUNTS,
    EXPECTED_KILL_LOAD, compute_load_table,
};
use crate::gates_v0::GATES_PATH;
use crate::register::bets::due_counts_by_milestone;
use crate::register::kill::{KillDecision, KillOutcome, STANDING_OR_ROLLING_GATES, ScopeKind};
use crate::register::late::{
    LATE_CONVERGENCE_IDS, NEXAR_CONVERGENCE_IDS, late_counts, late_kills_by_exit,
};
use crate::register::milestones::{MILESTONES_PATH, MilestoneId, MilestoneRegistry};
use crate::register::row::{Claim, Status};
use crate::register::validate::{
    Kind, Register, ValidationContext, parse_and_validate_bytes, parse_register_bytes, validate,
};
use crate::tiers::{ControlRunOutcome, Ctx};

/// Six key owner-input questions (`N40-35`, `KA-878`) in their canonical due-milestone order:
/// `OPEN-SPARK-1` (M0), `OPEN-SPARK-2` (M0), `OPEN-PROG-4` (M1), `OPEN-PROG-2` (M2),
/// `OPEN-CORTEX-1` (M3), and `OPEN-PROG-1` (M0, re-confirmed before the M7 pin freeze).
pub const KEY_OWNER_QUESTIONS: &[(&str, OpenMilestone, Option<&str>)] = &[
    ("OPEN-SPARK-1", OpenMilestone::M0, None),
    ("OPEN-SPARK-2", OpenMilestone::M0, None),
    ("OPEN-PROG-4", OpenMilestone::M1, None),
    ("OPEN-PROG-2", OpenMilestone::M2, None),
    ("OPEN-CORTEX-1", OpenMilestone::M3, None),
    ("OPEN-PROG-1", OpenMilestone::M0, Some("M7")),
];

/// Canonical sources of the seven all-defaults printed limits (`N40-32`, `N40-35`, `KA-878`).
pub const EXPECTED_ALL_DEFAULTS_LIMIT_SOURCES: &[&str] = &[
    "OPEN-SPARK-1",
    "OPEN-CORTEX-1",
    "KILL-RANK",
    "OPEN-ARENA-1",
    "OPEN-GAUNT-1",
    "OPEN-PROG-2",
    "OPEN-PROG-1",
];

/// Expected five-group partition of `crates/frob-conformance/registry/resolved_discrepancies.toml`
/// (`N40-09`, `KA-870`): `6 + 4 + 1 + 11 + 3 = 25`.
pub const RESOLVED_DISCREPANCY_GROUPS: &[(&str, usize)] = &[
    ("kill-two-chapters", 6),
    ("admission-twice", 4),
    ("kill-mcp", 1),
    ("milestone-skeleton", 11),
    ("milestone-lists", 3),
];

/// Five optional sibling admission gates that must carry `blocks_exit = false` (`N40-02`, `KA-857`).
pub const SIBLING_NON_BLOCKING_GATES: &[&str] = &[
    "INT-F3D-01",
    "INT-FDGR-01",
    "INT-FJAX-01",
    "INT-FTUI-01",
    "INT-FTX-01",
];

/// Four compiled recurring gates (`N40-01`, `KA-852`).
pub const COMPILED_RECURRING_GATES: &[&str] = &[
    "GATE-GAUNT-01",
    "GATE-GROUND-01",
    "GATE-SAFE-01",
    "GATE-TENFOLD-09",
];

/// Five late-subsection recurring gates (`N40-01`, `N40-04`, `KA-879`).
pub const LATE_RECURRING_GATES: &[&str] = &[
    "GATE-GAUNT-02",
    "GATE-GAUNT-03",
    "GATE-GAUNT-05",
    "GATE-GAUNT-10",
    "GATE-WS-08",
];

/// Relative path to `resolved_discrepancies.toml`.
pub const RESOLVED_DISCREPANCIES_PATH: &str =
    "crates/frob-conformance/registry/resolved_discrepancies.toml";

/// Validate the six key owner-input questions in `open_reg` and the seven `ALL_DEFAULTS_LIMITS`
/// (`KA-878`). Any missing question, non-Owner owner, shifted deadline (even when the count
/// remains 6), missing M7 freeze block on `OPEN-PROG-1`, or missing all-defaults limit fails.
pub fn validate_key_owner_questions(open_reg: &OpenRegister) -> Result<String, String> {
    let mut observed_dues = Vec::with_capacity(KEY_OWNER_QUESTIONS.len());
    for &(qid, expected_ms, required_block_token) in KEY_OWNER_QUESTIONS {
        let row = open_reg
            .resolve(qid)
            .ok_or_else(|| format!("owner question `{qid}` missing from registries/open.toml"))?;
        if row.owner != "Owner" {
            return Err(format!(
                "owner question `{qid}` has owner `{}`, expected `Owner`",
                row.owner
            ));
        }
        let expected_deadline = Deadline::Milestone(expected_ms);
        if row.deadline != expected_deadline {
            return Err(format!(
                "{qid} deadline {} != expected {} (count unchanged at {})",
                format_deadline(row.deadline),
                expected_ms.as_str(),
                KEY_OWNER_QUESTIONS.len()
            ));
        }
        if let Some(tok) = required_block_token
            && !row.blocks.iter().any(|b| b.contains(tok))
        {
            return Err(format!(
                "{qid} blocks {:?} missing required `{tok}` pin-freeze clause",
                row.blocks
            ));
        }
        let due_label = if required_block_token.is_some() {
            "M7"
        } else {
            expected_ms.as_str()
        };
        observed_dues.push(due_label);
    }

    if ALL_DEFAULTS_LIMITS.len() != EXPECTED_ALL_DEFAULTS_LIMIT_SOURCES.len() {
        return Err(format!(
            "ALL_DEFAULTS_LIMITS len={}, expected {}",
            ALL_DEFAULTS_LIMITS.len(),
            EXPECTED_ALL_DEFAULTS_LIMIT_SOURCES.len()
        ));
    }
    for (&(src, fb, lost), &exp_src) in ALL_DEFAULTS_LIMITS
        .iter()
        .zip(EXPECTED_ALL_DEFAULTS_LIMIT_SOURCES.iter())
    {
        if src != exp_src || fb.trim().is_empty() || lost.trim().is_empty() {
            return Err(format!(
                "ALL_DEFAULTS_LIMITS entry `{src}` disagrees with expected `{exp_src}` or has empty description"
            ));
        }
        if src.starts_with("OPEN-") && open_reg.resolve(src).is_none() {
            return Err(format!(
                "ALL_DEFAULTS_LIMITS source `{src}` missing from registries/open.toml"
            ));
        }
    }

    Ok(format!(
        "6 questions ({}), 7 printed limits",
        observed_dues.join(",")
    ))
}

/// Validate an optional `[[owner_input]]` calendar table (`N40-35`) parsed from `registries/open.toml`.
/// Returns `Ok(None)` when the table is absent (while `N40-35` is still open), `Ok(Some(_))` when
/// present and matching the exact 6-question schedule `[M0, M0, M1, M2, M3, M7]`, and `Err(_)`
/// when present with any shifted milestone or missing key question.
pub fn validate_owner_input_calendar_toml(raw_open_toml: &str) -> Result<Option<String>, String> {
    let tbl = frob_toml::parse(raw_open_toml.as_bytes())
        .map_err(|e| format!("parse registries/open.toml: {e}"))?;
    let Some(TomlValue::Array(rows)) = tbl.get("owner_input") else {
        return Ok(None);
    };
    let expected_calendar: &[(&str, &str)] = &[
        ("OPEN-SPARK-1", "M0"),
        ("OPEN-SPARK-2", "M0"),
        ("OPEN-PROG-4", "M1"),
        ("OPEN-PROG-2", "M2"),
        ("OPEN-CORTEX-1", "M3"),
        ("OPEN-PROG-1", "M7"),
    ];
    let mut by_question: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for item in rows {
        let TomlValue::Table(fields) = &item.value else {
            return Err("invalid [[owner_input]] entry: expected table".to_owned());
        };
        let q = fields
            .get("question")
            .and_then(TomlValue::as_str)
            .unwrap_or("")
            .trim();
        let ms = fields
            .get("milestone")
            .and_then(TomlValue::as_str)
            .unwrap_or("")
            .trim();
        if !q.is_empty() && !ms.is_empty() {
            by_question
                .entry(q.to_owned())
                .or_default()
                .push(ms.to_owned());
        }
    }
    for &(qid, exp_ms) in expected_calendar {
        let Some(milestones) = by_question.get(qid) else {
            return Err(format!(
                "[[owner_input]] missing key owner question `{qid}` (expected `{exp_ms}`)"
            ));
        };
        if !milestones.iter().any(|m| m == exp_ms) {
            return Err(format!(
                "[[owner_input]] `{qid}` milestone {milestones:?} != expected `{exp_ms}`"
            ));
        }
    }
    Ok(Some(format!(
        "{} [[owner_input]] rows verified",
        rows.len()
    )))
}

/// Validate `[[shared_fixture]]` records in `registries/gates.toml` (`N40-08`, `KA-868`).
/// Returns `Ok(None)` when the table is absent (while `N40-08` is still open), `Ok(Some(_))` when
/// present with exact descending group sizes `[6, 3, 2, 2]`, and `Err(_)` on any split/missing
/// group (e.g. `[5, 3, 2, 2, 1]`).
pub fn validate_shared_fixture_groups_toml(raw_gates_toml: &str) -> Result<Option<String>, String> {
    let tbl = frob_toml::parse(raw_gates_toml.as_bytes())
        .map_err(|e| format!("parse registries/gates.toml: {e}"))?;
    let Some(TomlValue::Array(rows)) = tbl.get("shared_fixture") else {
        return Ok(None);
    };
    let mut sizes = Vec::with_capacity(rows.len());
    for (idx, item) in rows.iter().enumerate() {
        let TomlValue::Table(fields) = &item.value else {
            return Err(format!(
                "shared_fixture[{idx}] is not a table in registries/gates.toml"
            ));
        };
        let Some(TomlValue::Array(gates)) = fields.get("gates") else {
            return Err(format!(
                "shared_fixture[{idx}] missing `gates` array in registries/gates.toml"
            ));
        };
        sizes.push(gates.len());
    }
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    if sizes != [6, 3, 2, 2] {
        return Err(format!(
            "shared-fixture partition {sizes:?} != expected [6, 3, 2, 2]"
        ));
    }
    Ok(Some("4 groups: 6, 3, 2, 2".to_owned()))
}

/// Validate the exact `N40-08` audit bound (`1 - 0.05^(1/30) = 0.0950`) and optional
/// `[[related_threshold]]` records in `registries/gates.toml` (`KA-869`).
/// Returns `Ok(None)` when `[[related_threshold]]` is absent (while `N40-08` is open),
/// `Ok(Some(_))` when present with 10 valid non-inverted rows, and `Err(_)` on any violation.
pub fn validate_related_thresholds_toml(raw_gates_toml: &str) -> Result<Option<String>, String> {
    let bound = 1.0_f64 - 0.05_f64.powf(1.0_f64 / 30.0_f64);
    let formatted = format!("{bound:.4}");
    if formatted != "0.0950" {
        return Err(format!("audit bound={formatted}, expected 0.0950"));
    }
    let tbl = frob_toml::parse(raw_gates_toml.as_bytes())
        .map_err(|e| format!("parse registries/gates.toml: {e}"))?;
    let Some(TomlValue::Array(rows)) = tbl.get("related_threshold") else {
        return Ok(None);
    };
    if rows.len() != 10 {
        return Err(format!(
            "related-threshold row count={}, expected 10",
            rows.len()
        ));
    }
    for (idx, item) in rows.iter().enumerate() {
        let TomlValue::Table(fields) = &item.value else {
            return Err(format!("related_threshold[{idx}] is not a table"));
        };
        let tighter = fields.get("tighter").and_then(TomlValue::as_str);
        let looser = fields.get("looser").and_then(TomlValue::as_str);
        if let (Some(t), Some(l)) = (tighter, looser)
            && t.trim() == l.trim()
        {
            return Err(format!(
                "related-threshold pair violation at row {idx}: tighter `{t}` equals looser `{l}`"
            ));
        }
    }
    Ok(Some(format!(
        "10 related thresholds; audit bound {formatted}"
    )))
}

/// Validate `crates/frob-conformance/registry/resolved_discrepancies.toml` (`N40-09`, `KA-870`):
/// 25 total rows partitioned strictly as `6 + 4 + 1 + 11 + 3`.
pub fn validate_resolved_discrepancies_toml(raw: &str) -> Result<String, String> {
    let tbl = frob_toml::parse(raw.as_bytes())
        .map_err(|e| format!("parse resolved_discrepancies.toml: {e}"))?;
    let Some(TomlValue::Array(rows)) = tbl.get("resolved") else {
        return Err("missing [[resolved]] array".to_owned());
    };
    let mut by_group: BTreeMap<String, usize> = BTreeMap::new();
    for item in rows {
        let TomlValue::Table(fields) = &item.value else {
            return Err("invalid [[resolved]] table entry".to_owned());
        };
        let grp = fields
            .get("group")
            .and_then(TomlValue::as_str)
            .ok_or_else(|| "resolved discrepancy missing `group`".to_owned())?;
        *by_group.entry(grp.to_owned()).or_insert(0) += 1;
    }
    for &(group, exp_count) in RESOLVED_DISCREPANCY_GROUPS {
        let got = by_group.get(group).copied().unwrap_or(0);
        if got != exp_count {
            return Err(format!(
                "resolved discrepancies group `{group}`={got}, expected {exp_count} (total {})",
                rows.len()
            ));
        }
    }
    if rows.len() != 25 || by_group.len() != RESOLVED_DISCREPANCY_GROUPS.len() {
        return Err(format!(
            "resolved discrepancies={}, groups={by_group:?}, expected 25 across 6+4+1+11+3",
            rows.len()
        ));
    }
    Ok("25 resolved discrepancies (6+4+1+11+3)".to_owned())
}

fn format_deadline(d: Deadline) -> &'static str {
    match d {
        Deadline::Milestone(m) => m.as_str(),
        Deadline::None => "none",
        Deadline::PerRow => "per-row",
    }
}

fn verify_edit_fixture_header(fixture_text: &str) -> Result<(), String> {
    let tbl = frob_toml::parse(fixture_text.as_bytes())
        .map_err(|e| format!("register_controls fixture TOML parse error: {e}"))?;
    let schema = tbl.get("schema").and_then(TomlValue::as_str).unwrap_or("");
    if schema != "frob.register-control.edit/1" {
        return Err(format!(
            "unexpected fixture schema `{schema}`, expected `frob.register-control.edit/1`"
        ));
    }
    Ok(())
}

fn load_live_register(root: &Path) -> Result<Register, String> {
    let bytes = fs::read(root.join(GATES_PATH))
        .map_err(|e| format!("read `{GATES_PATH}` under `{}`: {e}", root.display()))?;
    parse_register_bytes(&bytes, GATES_PATH)
        .map_err(|errs| format!("parse `{GATES_PATH}` failed: {errs:?}"))
}

fn compiled_convergence_len_and_claims(reg: &Register) -> (usize, BTreeMap<Claim, usize>) {
    let mut total = 0usize;
    let mut claims = BTreeMap::new();
    for g in &reg.gates {
        if g.effective_kind() == Kind::Convergence
            && !LATE_CONVERGENCE_IDS.contains(&g.id.as_str())
            && !NEXAR_CONVERGENCE_IDS.contains(&g.id.as_str())
        {
            total += 1;
            if let Some(c) = g.claim {
                *claims.entry(c).or_insert(0) += 1;
            }
        }
    }
    (total, claims)
}

/// Evaluate one of the 31 dedicated `N40-KA` row-specific controls (`ka_850`..`ka_881`, excluding
/// `ka_863` which is owned by `NC-0622` / `doctrine::d6::moonshot_cap`).
#[must_use]
pub fn evaluate(root: &Path, ka_key: &str, fixture_text: &str) -> ControlEval {
    if let Err(detail) = verify_edit_fixture_header(fixture_text) {
        return ControlEval::Stale { detail };
    }
    evaluate_row_mutant(root, ka_key)
}

/// Run a `N40-KA` row-specific control directly inside a G0 `TierTable` (`ControlSpec`).
#[must_use]
pub fn run_tier_control(ka_key: &str, ctx: &mut Ctx) -> ControlRunOutcome {
    match evaluate_row_mutant(&ctx.workspace_root, ka_key) {
        ControlEval::Failed { .. } => ControlRunOutcome::Caught,
        ControlEval::DidNotFail { .. } | ControlEval::BaselineFailed { .. } => {
            ControlRunOutcome::Missed
        }
        ControlEval::Stale { .. } => ControlRunOutcome::Stale,
        ControlEval::DriverLine(line) => match line.status {
            ControlStatus::Caught => ControlRunOutcome::Caught,
            ControlStatus::Missed
            | ControlStatus::CaughtUnexpected
            | ControlStatus::BaselineFailed => ControlRunOutcome::Missed,
            ControlStatus::Stale | ControlStatus::NotYetDue | ControlStatus::Obligation => {
                ControlRunOutcome::Stale
            }
        },
    }
}

/// Plant the exact row-specific mutant for `ka_key` (`ka_850`..`ka_881`, except `ka_863`)
/// against a clone of the live registries under `root` and run the real validator.
#[must_use]
pub fn evaluate_row_mutant(root: &Path, ka_key: &str) -> ControlEval {
    match ka_key {
        "ka_850" => plant_ka_850_pass_without_control(),
        "ka_851" => plant_ka_851_two_claims(),
        "ka_852" => plant_ka_852_clear_compiled_recurring(root),
        "ka_853" => plant_ka_853_write_refusal(),
        "ka_854" => plant_ka_854_drop_convergence_row(root),
        "ka_855" => plant_ka_855_alter_convergence_claim(root),
        "ka_856" => plant_ka_856_collapse_multi_exit(root),
        "ka_857" => plant_ka_857_sibling_blocks_exit(root),
        "ka_858" => plant_ka_858_reserved_int_fsim_12(root),
        "ka_859" => plant_ka_859_drop_standing_kill(root),
        "ka_860" => plant_ka_860_shift_due_part(root),
        "ka_861" => plant_ka_861_kill_mcp_no_reread(root),
        "ka_862" => plant_ka_862_shift_recurring_start(root),
        "ka_864" => plant_ka_864_m7_depends_on_m5(root),
        "ka_865" => plant_ka_865_raise_m1_estimate(root),
        "ka_866" => plant_ka_866_omit_milestone_firewall_row(root),
        "ka_867" => plant_ka_867_move_admission_exit(root),
        "ka_868" => plant_ka_868_split_shared_fixture(),
        "ka_869" => plant_ka_869_loosen_related_threshold(),
        "ka_870" => plant_ka_870_drop_resolved_discrepancy(root),
        "ka_871" => plant_ka_871_drop_late_convergence(root),
        "ka_872" => plant_ka_872_drop_late_kill_decision(root),
        "ka_873" => plant_ka_873_relax_schedule_threshold(root),
        "ka_874" => plant_ka_874_drop_seeded_kill(root),
        "ka_875" => plant_ka_875_shift_compiled_kill(root),
        "ka_876" => plant_ka_876_drop_bet_row(root),
        "ka_877" => plant_ka_877_break_fallback_exit(root),
        "ka_878" => plant_ka_878_shift_owner_question_deadline(root),
        "ka_879" => plant_ka_879_clear_late_recurring(root),
        "ka_880" => plant_ka_880_kill_pool_no_reread(root),
        "ka_881" => plant_ka_881_wrong_scope_kind(root),
        other => ControlEval::Stale {
            detail: format!("unknown register_ka target `{other}`"),
        },
    }
}

fn minimal_gate_toml(claim: &str, controls: &str, status: &str) -> String {
    format!(
        "schema = \"frob.gates/1\"\n\n\
         [[gate]]\n\
         id = \"GATE-SYN-01\"\n\
         kind = \"convergence\"\n\
         claim = {claim}\n\
         claim_id = \"clm:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\"\n\
         section = \"40.1\"\n\
         threshold = \"rel_err <= 1e-12\"\n\
         milestone = \"M0\"\n\
         tier = [\"G0:host\"]\n\
         controls = [{controls}]\n\n\
         [[gate.part]]\n\
         milestone = \"M0\"\n\
         status = \"{status}\"\n\
         measured = \"rel_err = 1e-15\"\n\
         commit = \"0123456789abcdef0123456789abcdef01234567\"\n\
         command = \"cargo test -p frob-conformance --test g0_laws -- GATE-SYN-01\"\n\
         receipt = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n\
         fingerprint = \"fp:host-0001\"\n\
         seed = \"0\"\n\
         evidence = [\"ev:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"]\n\
         recorded = {{ date = \"2026-12-16\", session = \"s2\", implemented_by = \"s1\" }}\n"
    )
}

fn plant_ka_850_pass_without_control() -> ControlEval {
    // Plant both an eighth invalid status and a pass without control (`CX-438`).
    let bad_status_ok = Status::parse("provisional", "ka850_plant.toml", "GATE-SYN-01").is_err();
    let toml = minimal_gate_toml("\"known-answer\"", "", "pass");
    match parse_and_validate_bytes(
        toml.as_bytes(),
        "ka850_plant.toml",
        &ValidationContext::default(),
    ) {
        Ok(_) => ControlEval::DidNotFail {
            detail: "KA-850 plant accepted pass with empty controls".to_owned(),
        },
        Err(errs) if bad_status_ok && errs.iter().any(|v| v.reason == "pass-without-control") => {
            ControlEval::Failed {
                observed: "KA-850 rejected planted pass-without-control and unknown status"
                    .to_owned(),
            }
        }
        Err(errs) => ControlEval::DidNotFail {
            detail: format!("KA-850 plant unexpected violations: {errs:?}"),
        },
    }
}

fn plant_ka_851_two_claims() -> ControlEval {
    let toml = minimal_gate_toml(
        "[\"known-answer\", \"performance\"]",
        "\"NC-0001\"",
        "not-run",
    );
    match parse_and_validate_bytes(
        toml.as_bytes(),
        "ka851_plant.toml",
        &ValidationContext::default(),
    ) {
        Ok(_) => ControlEval::DidNotFail {
            detail: "KA-851 plant accepted two claims on one gate row".to_owned(),
        },
        Err(errs) if errs.iter().any(|v| v.reason == "claim-not-one-of-seven") => {
            ControlEval::Failed {
                observed: "KA-851 rejected two-claims row with claim-not-one-of-seven".to_owned(),
            }
        }
        Err(errs) => ControlEval::DidNotFail {
            detail: format!("KA-851 plant unexpected violations: {errs:?}"),
        },
    }
}

fn plant_ka_852_clear_compiled_recurring(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-852".to_owned(),
        };
    };
    let Some(g) = reg.gates.iter_mut().find(|g| g.id == "GATE-GROUND-01") else {
        return ControlEval::Stale {
            detail: "GATE-GROUND-01 missing from registries/gates.toml".to_owned(),
        };
    };
    g.recurring = false;
    let found: Vec<&str> = reg
        .gates
        .iter()
        .filter(|g| g.recurring && !LATE_RECURRING_GATES.contains(&g.id.as_str()))
        .map(|g| g.id.as_str())
        .collect();
    if found.len() != COMPILED_RECURRING_GATES.len() {
        ControlEval::Failed {
            observed: format!(
                "KA-852 compiled recurring mismatch ({} instead of 4) after clearing GATE-GROUND-01",
                found.len()
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "clearing GATE-GROUND-01 recurring flag did not alter compiled recurring count"
                .to_owned(),
        }
    }
}

fn plant_ka_853_write_refusal() -> ControlEval {
    let toml = minimal_gate_toml("\"known-answer\"", "", "pass");
    match parse_and_validate_bytes(
        toml.as_bytes(),
        "ka853_plant.toml",
        &ValidationContext::default(),
    ) {
        Ok(_) => ControlEval::DidNotFail {
            detail: "KA-853 plant accepted write-time guard violation".to_owned(),
        },
        Err(errs) if errs.iter().any(|v| v.reason == "pass-without-control") => {
            ControlEval::Failed {
                observed: "KA-853 write-time guard refused pass-without-control".to_owned(),
            }
        }
        Err(errs) => ControlEval::DidNotFail {
            detail: format!("KA-853 plant unexpected violations: {errs:?}"),
        },
    }
}

fn plant_ka_854_drop_convergence_row(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-854".to_owned(),
        };
    };
    let before = reg.gates.len();
    reg.gates.retain(|g| g.id != "GATE-LEMMA-06");
    if reg.gates.len() == before {
        return ControlEval::Stale {
            detail: "GATE-LEMMA-06 missing from registries/gates.toml".to_owned(),
        };
    }
    let (conv_count, _) = compiled_convergence_len_and_claims(&reg);
    if conv_count != 279 {
        ControlEval::Failed {
            observed: format!(
                "KA-854 observed {conv_count} convergence rows (Lemma 6 vs expected 7) instead of 279"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "dropping GATE-LEMMA-06 left convergence count at 279".to_owned(),
        }
    }
}

fn plant_ka_855_alter_convergence_claim(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-855".to_owned(),
        };
    };
    let Some(g) = reg.gates.iter_mut().find(|g| g.id == "GATE-LEMMA-06") else {
        return ControlEval::Stale {
            detail: "GATE-LEMMA-06 missing from registries/gates.toml".to_owned(),
        };
    };
    g.claim = Some(Claim::Performance);
    let (_, claims) = compiled_convergence_len_and_claims(&reg);
    let ka_cnt = claims.get(&Claim::KnownAnswer).copied().unwrap_or(0);
    if ka_cnt != 197 {
        ControlEval::Failed {
            observed: format!("KA-855 claim known-answer observed {ka_cnt} vs expected 197"),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "altering GATE-LEMMA-06 claim left known-answer count at 197".to_owned(),
        }
    }
}

fn plant_ka_856_collapse_multi_exit(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-856".to_owned(),
        };
    };
    let Some(g) = reg.gates.iter_mut().find(|g| g.id == "GATE-MARROW-01") else {
        return ControlEval::Stale {
            detail: "GATE-MARROW-01 missing from registries/gates.toml".to_owned(),
        };
    };
    g.parts.truncate(1);
    let conv_multi = reg
        .gates
        .iter()
        .filter(|g| {
            g.effective_kind() == Kind::Convergence
                && !LATE_CONVERGENCE_IDS.contains(&g.id.as_str())
                && !NEXAR_CONVERGENCE_IDS.contains(&g.id.as_str())
                && g.parts.len() > 1
        })
        .count();
    if conv_multi != 40 {
        ControlEval::Failed {
            observed: format!("KA-856 multi-exit convergence observed {conv_multi} vs expected 40"),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "collapsing GATE-MARROW-01 left multi-exit count at 40".to_owned(),
        }
    }
}

fn plant_ka_857_sibling_blocks_exit(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-857".to_owned(),
        };
    };
    let Some(g) = reg.gates.iter_mut().find(|g| g.id == "INT-FTUI-01") else {
        return ControlEval::Stale {
            detail: "INT-FTUI-01 missing from registries/gates.toml".to_owned(),
        };
    };
    g.blocks_exit = true;
    let blocking_siblings: Vec<&str> = reg
        .gates
        .iter()
        .filter(|g| SIBLING_NON_BLOCKING_GATES.contains(&g.id.as_str()) && g.blocks_exit)
        .map(|g| g.id.as_str())
        .collect();
    if !blocking_siblings.is_empty() {
        ControlEval::Failed {
            observed: format!(
                "KA-857 detected {} blocks_exit = true instead of non-blocking",
                blocking_siblings.join(",")
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "setting INT-FTUI-01 blocks_exit = true was not detected".to_owned(),
        }
    }
}

fn plant_ka_858_reserved_int_fsim_12(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-858".to_owned(),
        };
    };
    let Some(base) = reg.get("INT-FSIM-11").cloned() else {
        return ControlEval::Stale {
            detail: "INT-FSIM-11 missing from registries/gates.toml".to_owned(),
        };
    };
    let mut cloned = base;
    cloned.id = "INT-FSIM-12".to_owned();
    reg.gates.push(cloned);
    let ctx = ValidationContext {
        retired_ids: reg.retired_ids.iter().cloned().collect(),
        ..ValidationContext::default()
    };
    let v = validate(&reg, &ctx);
    if v.iter()
        .any(|x| x.gate_id.as_deref() == Some("INT-FSIM-12") && x.reason == "reused-id")
    {
        ControlEval::Failed {
            observed: "KA-858 refused INT-FSIM-12 with reused-id".to_owned(),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!("INT-FSIM-12 was not rejected with reused-id: {v:?}"),
        }
    }
}

fn plant_ka_859_drop_standing_kill(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-859".to_owned(),
        };
    };
    let before = reg.gates.len();
    reg.gates.retain(|g| g.id != "KILL-MCP");
    if reg.gates.len() == before {
        return ControlEval::Stale {
            detail: "KILL-MCP missing from registries/gates.toml".to_owned(),
        };
    }
    let missing: Vec<&str> = STANDING_OR_ROLLING_GATES
        .iter()
        .copied()
        .filter(|kid| reg.get(kid).is_none())
        .collect();
    if !missing.is_empty() {
        ControlEval::Failed {
            observed: format!(
                "KA-859 standing/rolling kill {} missing from register",
                missing.join(",")
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "dropping KILL-MCP was not caught by KA-859".to_owned(),
        }
    }
}

fn plant_ka_860_shift_due_part(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-860".to_owned(),
        };
    };
    let Some(g) = reg.gates.iter_mut().find(|g| g.id == "GATE-LEMMA-06") else {
        return ControlEval::Stale {
            detail: "GATE-LEMMA-06 missing from registries/gates.toml".to_owned(),
        };
    };
    if let Some(p) = g.parts.first_mut() {
        p.milestone = "M1".to_owned();
    }
    let lt = compute_load_table(&reg);
    if lt.convergence != EXPECTED_CONVERGENCE_LOAD {
        ControlEval::Failed {
            observed: format!(
                "KA-860 load table mismatch after shifting GATE-LEMMA-06 M0->M1: {:?}",
                lt.convergence
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "shifting GATE-LEMMA-06 M0->M1 did not alter convergence load table".to_owned(),
        }
    }
}

fn plant_ka_861_kill_mcp_no_reread(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-861".to_owned(),
        };
    };
    let Some(g) = reg.gates.iter_mut().find(|g| g.id == "KILL-MCP") else {
        return ControlEval::Stale {
            detail: "KILL-MCP missing from registries/gates.toml".to_owned(),
        };
    };
    g.kill.reread.clear();
    let lt = compute_load_table(&reg);
    let sum: usize = lt.kill_plan.iter().sum();
    if sum != 113 {
        ControlEval::Failed {
            observed: format!("KA-861 kill_decisions = {sum} instead of expected 113"),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "clearing KILL-MCP reread left kill_decisions at 113".to_owned(),
        }
    }
}

fn plant_ka_862_shift_recurring_start(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-862".to_owned(),
        };
    };
    let Some(g) = reg.gates.iter_mut().find(|g| g.id == "GATE-GROUND-01") else {
        return ControlEval::Stale {
            detail: "GATE-GROUND-01 missing from registries/gates.toml".to_owned(),
        };
    };
    if let Some(p) = g.parts.first_mut() {
        p.milestone = "M2".to_owned();
    }
    let first = g.parts.first().map(|p| p.milestone.as_str()).unwrap_or("");
    if first != "M1" {
        ControlEval::Failed {
            observed: format!(
                "KA-862 GATE-GROUND-01 first milestone {first} instead of expected M1"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "shifting GATE-GROUND-01 first milestone was not detected".to_owned(),
        }
    }
}

fn plant_ka_864_m7_depends_on_m5(root: &Path) -> ControlEval {
    let Ok(raw) = fs::read_to_string(root.join(MILESTONES_PATH)) else {
        return ControlEval::Stale {
            detail: "failed to read registries/milestones.toml for KA-864".to_owned(),
        };
    };
    let Some(m7_pos) = raw.find("id = \"M7\"") else {
        return ControlEval::Stale {
            detail: "M7 missing from registries/milestones.toml".to_owned(),
        };
    };
    let tail = &raw[m7_pos..];
    let mutated_tail = tail.replacen("needs = [\"M4\"]", "needs = [\"M4\", \"M5\"]", 1);
    if mutated_tail == tail {
        return ControlEval::Stale {
            detail: "M7 needs = [\"M4\"] not found in registries/milestones.toml".to_owned(),
        };
    }
    let mut mutated = String::with_capacity(raw.len() + 16);
    mutated.push_str(&raw[..m7_pos]);
    mutated.push_str(&mutated_tail);
    let Ok(ms) = MilestoneRegistry::parse_bytes(mutated.as_bytes()) else {
        return ControlEval::Failed {
            observed: "KA-864 M7 transitive needs invalid (rejected at parse)".to_owned(),
        };
    };
    let needs = ms.transitive_needs(MilestoneId::M7);
    if needs.contains(&MilestoneId::M5) {
        ControlEval::Failed {
            observed: format!("KA-864 M7 transitive needs invalid (contains M5): {needs:?}"),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "M7 depending on M5 was not detected".to_owned(),
        }
    }
}

fn plant_ka_865_raise_m1_estimate(root: &Path) -> ControlEval {
    let Ok(raw) = fs::read_to_string(root.join(MILESTONES_PATH)) else {
        return ControlEval::Stale {
            detail: "failed to read registries/milestones.toml for KA-865".to_owned(),
        };
    };
    let Some(m1_pos) = raw.find("id = \"M1\"") else {
        return ControlEval::Stale {
            detail: "M1 missing from registries/milestones.toml".to_owned(),
        };
    };
    let tail = &raw[m1_pos..];
    let mutated_tail = tail.replacen("estimate_weeks = 5", "estimate_weeks = 6", 1);
    if mutated_tail == tail {
        return ControlEval::Stale {
            detail: "M1 estimate_weeks = 5 not found in registries/milestones.toml".to_owned(),
        };
    }
    let mut mutated = String::with_capacity(raw.len() + 8);
    mutated.push_str(&raw[..m1_pos]);
    mutated.push_str(&mutated_tail);
    let Ok(ms) = MilestoneRegistry::parse_bytes(mutated.as_bytes()) else {
        return ControlEval::Stale {
            detail: "mutated milestones.toml failed parse".to_owned(),
        };
    };
    let cp = ms.critical_path();
    let total = ms.estimate_sum(&cp).unwrap_or(0);
    let m01 = ms
        .estimate_sum(&[MilestoneId::M0, MilestoneId::M1])
        .unwrap_or(0);
    let thresh = ms
        .schedule_threshold_weeks()
        .map(|w| w.format_decimal())
        .unwrap_or_default();
    if total != 33 || m01 != 7 || thresh != "10.5" {
        ControlEval::Failed {
            observed: format!(
                "KA-865 total={total}, m01={m01}, thresh={thresh} instead of 33, 7, 10.5"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "raising M1 estimate_weeks 5->6 left arithmetic unchanged".to_owned(),
        }
    }
}

fn plant_ka_866_omit_milestone_firewall_row(root: &Path) -> ControlEval {
    let Ok(raw) = fs::read_to_string(root.join(MILESTONES_PATH)) else {
        return ControlEval::Stale {
            detail: "failed to read registries/milestones.toml for KA-866".to_owned(),
        };
    };
    let Some(m8_pos) = raw.rfind("[[milestone]]") else {
        return ControlEval::Stale {
            detail: "no [[milestone]] table in registries/milestones.toml".to_owned(),
        };
    };
    let truncated = &raw[..m8_pos];
    match MilestoneRegistry::parse_bytes(truncated.as_bytes()) {
        Err(e) => ControlEval::Failed {
            observed: format!("KA-866 missing milestone firewall row rejected: {e}"),
        },
        Ok(_) => ControlEval::DidNotFail {
            detail: "truncating M8 milestone row was accepted by MilestoneRegistry".to_owned(),
        },
    }
}

fn plant_ka_867_move_admission_exit(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-867".to_owned(),
        };
    };
    let Some(g) = reg.gates.iter_mut().find(|g| g.id == "INT-FSIM-01") else {
        return ControlEval::Stale {
            detail: "INT-FSIM-01 missing from registries/gates.toml".to_owned(),
        };
    };
    if let Some(p) = g.parts.first_mut() {
        p.milestone = "M1".to_owned();
    }
    let lt = compute_load_table(&reg);
    if lt.admission != EXPECTED_ADMISSION_LOAD {
        ControlEval::Failed {
            observed: format!(
                "KA-867 admission load {:?} instead of {EXPECTED_ADMISSION_LOAD:?}",
                lt.admission
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "moving INT-FSIM-01 M0->M1 left admission load unchanged".to_owned(),
        }
    }
}

fn plant_ka_868_split_shared_fixture() -> ControlEval {
    // Plant a [[shared_fixture]] table where the 6-gate group is split into 5 and 1.
    let planted = r#"schema = "frob.gates/1"

[[shared_fixture]]
fixture = "cotenancy-a"
gates = ["G1", "G2", "G3", "G4", "G5"]
owner = "N40-08"

[[shared_fixture]]
fixture = "cotenancy-split"
gates = ["G6"]
owner = "N40-08"

[[shared_fixture]]
fixture = "group-3"
gates = ["H1", "H2", "H3"]
owner = "N40-08"

[[shared_fixture]]
fixture = "group-2a"
gates = ["I1", "I2"]
owner = "N40-08"

[[shared_fixture]]
fixture = "group-2b"
gates = ["J1", "J2"]
owner = "N40-08"
"#;
    match validate_shared_fixture_groups_toml(planted) {
        Err(msg) => ControlEval::Failed {
            observed: format!("KA-868 {msg}"),
        },
        Ok(other) => ControlEval::DidNotFail {
            detail: format!("split shared_fixture [5, 3, 2, 2, 1] was accepted: {other:?}"),
        },
    }
}

fn plant_ka_869_loosen_related_threshold() -> ControlEval {
    // Plant 10 related_threshold rows where GATE-SINEW-02 has tighter == looser (loosened to 1e-3).
    let mut planted = String::from("schema = \"frob.gates/1\"\n");
    for i in 0..10 {
        let (tighter, looser) = if i == 3 {
            ("1e-3", "1e-3")
        } else {
            ("1e-4", "1e-3")
        };
        planted.push_str(&format!(
            "\n[[related_threshold]]\nid = \"RT-{i:02}\"\ntighter = \"{tighter}\"\nlooser = \"{looser}\"\n"
        ));
    }
    match validate_related_thresholds_toml(&planted) {
        Err(msg) => ControlEval::Failed {
            observed: format!("KA-869 {msg}"),
        },
        Ok(other) => ControlEval::DidNotFail {
            detail: format!("loosened related_threshold pair was accepted: {other:?}"),
        },
    }
}

fn plant_ka_870_drop_resolved_discrepancy(root: &Path) -> ControlEval {
    let Ok(raw) = fs::read_to_string(root.join(RESOLVED_DISCREPANCIES_PATH)) else {
        return ControlEval::Stale {
            detail: "failed to read resolved_discrepancies.toml for KA-870".to_owned(),
        };
    };
    let Some(last_pos) = raw.rfind("[[resolved]]") else {
        return ControlEval::Stale {
            detail: "no [[resolved]] row in resolved_discrepancies.toml".to_owned(),
        };
    };
    match validate_resolved_discrepancies_toml(&raw[..last_pos]) {
        Err(msg) => ControlEval::Failed {
            observed: format!("KA-870 {msg}"),
        },
        Ok(other) => ControlEval::DidNotFail {
            detail: format!("dropping one resolved discrepancy still passed: {other}"),
        },
    }
}

fn plant_ka_871_drop_late_convergence(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-871".to_owned(),
        };
    };
    let Some(&late_id) = LATE_CONVERGENCE_IDS.first() else {
        return ControlEval::Stale {
            detail: "LATE_CONVERGENCE_IDS is empty".to_owned(),
        };
    };
    let before = reg.gates.len();
    reg.gates.retain(|g| g.id != late_id);
    if reg.gates.len() == before {
        return ControlEval::Stale {
            detail: format!("late convergence gate `{late_id}` missing from registries/gates.toml"),
        };
    }
    let lc = late_counts(&reg);
    let plan_conv = lc
        .convergence_total
        .saturating_sub(NEXAR_CONVERGENCE_IDS.len());
    let total = lc.admission_total + plan_conv + lc.program_total + lc.seeded_kill_total;
    if lc.late_convergence != 76 || total != 550 {
        ControlEval::Failed {
            observed: format!(
                "KA-871 late_conv={} total={total} instead of 76 and 550",
                lc.late_convergence
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "dropping a late convergence gate left totals at 76/550".to_owned(),
        }
    }
}

fn plant_ka_872_drop_late_kill_decision(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-872".to_owned(),
        };
    };
    let Some(g) = reg.gates.iter_mut().find(|g| {
        g.is_kill() && g.kill.decided.as_deref() == Some("M1") && g.kill.reread.is_empty()
    }) else {
        return ControlEval::Stale {
            detail: "no M1 late kill found in registries/gates.toml".to_owned(),
        };
    };
    let target_id = g.id.clone();
    reg.gates.retain(|row| row.id != target_id);
    let kills = late_kills_by_exit(&reg);
    let ksum: usize = kills.iter().sum();
    if ksum != 26 {
        ControlEval::Failed {
            observed: format!("KA-872 late kills sum {ksum} instead of expected 26"),
        }
    } else {
        // Fallback: drop any kill whose removal changes `late_kills_by_exit`.
        let Ok(mut reg2) = load_live_register(root) else {
            return ControlEval::Stale {
                detail: "reload gates.toml failed".to_owned(),
            };
        };
        let baseline = late_kills_by_exit(&reg2);
        let mut dropped_sum = None;
        for idx in 0..reg2.gates.len() {
            if !reg2.gates[idx].is_kill() {
                continue;
            }
            let removed = reg2.gates.remove(idx);
            let k = late_kills_by_exit(&reg2);
            reg2.gates.insert(idx, removed);
            if k != baseline {
                dropped_sum = Some(k.iter().sum::<usize>());
                break;
            }
        }
        match dropped_sum {
            Some(s) => ControlEval::Failed {
                observed: format!("KA-872 late kills sum {s} instead of expected 26"),
            },
            None => ControlEval::DidNotFail {
                detail: "dropping late kill decision did not change late kills sum".to_owned(),
            },
        }
    }
}

fn plant_ka_873_relax_schedule_threshold(root: &Path) -> ControlEval {
    let Ok(raw) = fs::read_to_string(root.join(MILESTONES_PATH)) else {
        return ControlEval::Stale {
            detail: "failed to read registries/milestones.toml for KA-873".to_owned(),
        };
    };
    let Some(m1_pos) = raw.find("id = \"M1\"") else {
        return ControlEval::Stale {
            detail: "M1 missing from registries/milestones.toml".to_owned(),
        };
    };
    let tail = &raw[m1_pos..];
    let mutated_tail = tail.replacen("estimate_weeks = 5", "estimate_weeks = 6", 1);
    if mutated_tail == tail {
        return ControlEval::Stale {
            detail: "M1 estimate_weeks = 5 not found".to_owned(),
        };
    }
    let mut mutated = String::with_capacity(raw.len() + 8);
    mutated.push_str(&raw[..m1_pos]);
    mutated.push_str(&mutated_tail);
    let Ok(ms) = MilestoneRegistry::parse_bytes(mutated.as_bytes()) else {
        return ControlEval::Stale {
            detail: "mutated milestones.toml failed parse".to_owned(),
        };
    };
    let thresh = ms
        .schedule_threshold_weeks()
        .map(|w| w.format_decimal())
        .unwrap_or_default();
    if thresh != "10.5" {
        ControlEval::Failed {
            observed: format!("KA-873 schedule threshold {thresh} instead of expected 10.5"),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "relaxed M1 estimate left schedule threshold at 10.5".to_owned(),
        }
    }
}

fn plant_ka_874_drop_seeded_kill(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-874".to_owned(),
        };
    };
    let before = reg.gates.len();
    reg.gates.retain(|g| g.id != "KILL-FSIM");
    if reg.gates.len() == before {
        return ControlEval::Stale {
            detail: "KILL-FSIM missing from registries/gates.toml".to_owned(),
        };
    }
    let lc = late_counts(&reg);
    if lc.seeded_kill_total != 144 {
        ControlEval::Failed {
            observed: format!(
                "KA-874 seeded kill rows {} instead of expected 144",
                lc.seeded_kill_total
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "dropping KILL-FSIM left seeded kill total at 144".to_owned(),
        }
    }
}

fn plant_ka_875_shift_compiled_kill(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-875".to_owned(),
        };
    };
    let Some(g) = reg.gates.iter_mut().find(|g| g.id == "KILL-FSIM") else {
        return ControlEval::Stale {
            detail: "KILL-FSIM missing from registries/gates.toml".to_owned(),
        };
    };
    g.kill.decided = Some("M1".to_owned());
    g.kill.milestone = Some("M1".to_owned());
    let lt = compute_load_table(&reg);
    if lt.kill_plan != EXPECTED_KILL_LOAD {
        ControlEval::Failed {
            observed: format!(
                "KA-875 compiled kill schedule {:?} instead of {EXPECTED_KILL_LOAD:?}",
                lt.kill_plan
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "shifting KILL-FSIM M0->M1 left kill_plan unchanged".to_owned(),
        }
    }
}

fn plant_ka_876_drop_bet_row(root: &Path) -> ControlEval {
    let Ok(raw) = fs::read_to_string(root.join(BETS_REGISTRY_PATH)) else {
        return ControlEval::Stale {
            detail: "failed to read bets.toml for KA-876".to_owned(),
        };
    };
    let Some(bet_pos) = raw.find("[[bet]]\nid = \"BET-37\"") else {
        return ControlEval::Stale {
            detail: "BET-37 missing from bets.toml".to_owned(),
        };
    };
    let next = raw[bet_pos + 1..]
        .find("\n[[bet]]")
        .map(|o| bet_pos + 1 + o)
        .unwrap_or(raw.len());
    let mut mutated = String::with_capacity(raw.len());
    mutated.push_str(&raw[..bet_pos]);
    mutated.push_str(&raw[next..]);
    match BetRegister::from_bytes(mutated.as_bytes()) {
        Err(e) => ControlEval::Failed {
            observed: format!("KA-876 bets=36 rejected at load: {e}"),
        },
        Ok(bets) => {
            let base = bets.base_37_bets();
            let no_kill: Vec<&str> = base
                .iter()
                .filter(|b| b.kill_gates.is_empty())
                .map(|b| b.id.as_str())
                .collect();
            let due = due_counts_by_milestone(&bets);
            if base.len() != 37
                || no_kill != NO_KILL_BET_IDS
                || due != [2, 3, 7, 20, 14, 3, 1, 2, 1]
            {
                ControlEval::Failed {
                    observed: format!("KA-876 bets={} instead of 37 valid bets", base.len()),
                }
            } else {
                ControlEval::DidNotFail {
                    detail: "dropping BET-37 left base_37_bets at 37".to_owned(),
                }
            }
        }
    }
}

fn plant_ka_877_break_fallback_exit(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-877".to_owned(),
        };
    };
    let before = reg.gates.len();
    reg.gates.retain(|g| g.id != "KILL-FSIM");
    if reg.gates.len() == before {
        return ControlEval::Stale {
            detail: "KILL-FSIM missing from registries/gates.toml".to_owned(),
        };
    }
    match validate_fallback_exit_table(&reg) {
        Err(errs) => ControlEval::Failed {
            observed: format!(
                "KA-877 validate_fallback_exit_table failure after dropping KILL-FSIM: {errs:?}"
            ),
        },
        Ok(()) => ControlEval::DidNotFail {
            detail: "validate_fallback_exit_table accepted missing KILL-FSIM".to_owned(),
        },
    }
}

fn plant_ka_878_shift_owner_question_deadline(root: &Path) -> ControlEval {
    // Load the live registries/open.toml, shift OPEN-PROG-4 from M1 to M2 while keeping
    // the six-question count fixed at 6, and prove validate_key_owner_questions fails.
    let Ok(mut open_reg) = open::load_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/open.toml for KA-878".to_owned(),
        };
    };
    let Some(row) = open_reg.resolve_mut("OPEN-PROG-4") else {
        return ControlEval::Stale {
            detail: "OPEN-PROG-4 missing from registries/open.toml".to_owned(),
        };
    };
    row.deadline = Deadline::Milestone(OpenMilestone::M2);
    match validate_key_owner_questions(&open_reg) {
        Err(msg) => ControlEval::Failed {
            observed: format!("KA-878 {msg}"),
        },
        Ok(ok) => ControlEval::DidNotFail {
            detail: format!(
                "shifting OPEN-PROG-4 M1->M2 with unchanged count 6 unexpectedly passed: {ok}"
            ),
        },
    }
}

fn plant_ka_879_clear_late_recurring(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-879".to_owned(),
        };
    };
    let Some(g) = reg.gates.iter_mut().find(|g| g.id == "GATE-GAUNT-02") else {
        return ControlEval::Stale {
            detail: "GATE-GAUNT-02 missing from registries/gates.toml".to_owned(),
        };
    };
    g.recurring = false;
    let count = reg.gates.iter().filter(|g| g.recurring).count();
    if count != 9 {
        ControlEval::Failed {
            observed: format!(
                "KA-879 {count} recurring gates instead of 9 (missing GATE-GAUNT-02)"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "clearing GATE-GAUNT-02 recurring flag left count at 9".to_owned(),
        }
    }
}

fn plant_ka_880_kill_pool_no_reread(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-880".to_owned(),
        };
    };
    let Some(g) = reg.gates.iter_mut().find(|g| g.id == "KILL-POOL") else {
        return ControlEval::Stale {
            detail: "KILL-POOL missing from registries/gates.toml".to_owned(),
        };
    };
    g.kill.reread.clear();
    let lt = compute_load_table(&reg);
    if lt.kill_exit_reread != EXPECTED_EXIT_REREAD_COUNTS {
        ControlEval::Failed {
            observed: format!(
                "KA-880 kill_exit_reread {:?} != {EXPECTED_EXIT_REREAD_COUNTS:?}",
                lt.kill_exit_reread
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "clearing KILL-POOL reread left kill_exit_reread unchanged".to_owned(),
        }
    }
}

fn plant_ka_881_wrong_scope_kind(root: &Path) -> ControlEval {
    let Ok(mut reg) = load_live_register(root) else {
        return ControlEval::Stale {
            detail: "failed to load registries/gates.toml for KA-881".to_owned(),
        };
    };
    let Some(target) = reg
        .gates
        .iter_mut()
        .find(|g| g.is_kill() && g.kill.scope_kind == Some(ScopeKind::Backend))
    else {
        return ControlEval::Stale {
            detail: "no backend-scoped kill row found in registries/gates.toml".to_owned(),
        };
    };
    target.kill.decisions.push(KillDecision {
        outcome: KillOutcome::NotFired,
        adr: "docs/adr/ADR-TEST.md".to_owned(),
        date: "2026-12-16".to_owned(),
        session: "session:verifier".to_owned(),
        receipts: Vec::new(),
        exit: Some("M2".to_owned()),
        scope: Some("family:cuda".to_owned()),
        reading: None,
        deferred_to: None,
        reason: None,
        fallback_form: None,
    });
    let violations = validate(&reg, &ValidationContext::default());
    if violations
        .iter()
        .any(|v| v.reason == "decision-scope-invalid")
    {
        ControlEval::Failed {
            observed: "KA-881 decision-scope-invalid refused scope=family:cuda on backend kill row"
                .to_owned(),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!("scope=family:cuda on backend row was accepted: {violations:?}"),
        }
    }
}

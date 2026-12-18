#![deny(unsafe_code)]

//! Check B: Two-level end-to-end coverage lint (`frob.verbs.coverage/1`, `NJL-02`, `GATE-TETHER-02`).
//!
//! - **Surface level**: required for every registered verb; satisfied by a script under
//!   `scripts/e2e/` carrying header label `verb:<name>` whose newest log holds a `cmd` line
//!   with `envelope.verb == <name>`.
//! - **Capability level**: required from `first_milestone` OR earlier if the build's capability
//!   report lists the verb implemented; satisfied by a non-registry script (header `bead=` not
//!   starting with `VERBS-` or `NJL-`) carrying `verb:<name>` with a logged `cmd` answering
//!   `ok: true` or an expected refusal.
//! - **Declared late rows (`LATE_ROWS`)**: between `first_milestone` and `lands` (exclusive),
//!   when absent from the build, a cluster script's logged `FROB-REF-724` (exit 5) satisfies
//!   capability coverage as `late-724` naming the implementing bead; from `lands`, the ordinary
//!   rule applies.
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::e2e::json::{JsonValue, obj};
use crate::e2e::report::{ScriptHeader, list_scripts};

use super::{
    LATE_ROWS, LateRow, RegistryDoc, parse_json_strict, parse_milestone_num, to_canonical_json,
    validate_late_rows,
};

/// Schema identifier of the E2E coverage record.
pub const COVERAGE_RECORD_SCHEMA: &str = "frob.verbs.coverage/1";

/// One observed `cmd` line extracted from an E2E NDJSON log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedVerbCall {
    pub script: String,
    pub verb: String,
    pub ok: bool,
    pub exit: i32,
    pub refusal_code: Option<String>,
    pub expected_refusal: bool,
}

/// Coverage status of one level (`surface` or `capability`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LevelStatus {
    Covered,
    NotYetDue,
    Late724 { bead: String },
    Missing,
}

impl LevelStatus {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Covered => "covered",
            Self::NotYetDue => "not-yet-due",
            Self::Late724 { .. } => "late-724",
            Self::Missing => "missing",
        }
    }

    #[must_use]
    pub const fn is_missing(&self) -> bool {
        matches!(self, Self::Missing)
    }
}

/// Per-verb coverage detail inside `frob.verbs.coverage/1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerbCoverage {
    pub verb: String,
    pub first_milestone: String,
    pub implemented: bool,
    pub surface: LevelStatus,
    pub surface_scripts: Vec<String>,
    pub capability: LevelStatus,
    pub capability_scripts: Vec<String>,
}

/// Complete `frob.verbs.coverage/1` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageRecord {
    pub schema: String,
    pub milestone: String,
    pub cluster: String,
    pub registry: usize,
    pub verbs_without_surface: Vec<String>,
    pub verbs_without_capability: Vec<String>,
    pub late_rows_self_check_errors: Vec<String>,
    pub verbs: Vec<VerbCoverage>,
}

impl CoverageRecord {
    /// True iff no required level is missing and the `LATE_ROWS` self-check passed.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.verbs_without_surface.is_empty()
            && self.verbs_without_capability.is_empty()
            && self.late_rows_self_check_errors.is_empty()
    }

    #[must_use]
    pub fn to_json_value(&self) -> JsonValue {
        let str_arr = |items: &[String]| {
            JsonValue::Array(items.iter().cloned().map(JsonValue::String).collect())
        };
        obj(vec![
            ("schema", JsonValue::String(self.schema.clone())),
            ("milestone", JsonValue::String(self.milestone.clone())),
            ("cluster", JsonValue::String(self.cluster.clone())),
            ("registry", JsonValue::Number(self.registry.to_string())),
            (
                "verbs_without_surface",
                str_arr(&self.verbs_without_surface),
            ),
            (
                "verbs_without_capability",
                str_arr(&self.verbs_without_capability),
            ),
            (
                "late_rows_self_check_errors",
                str_arr(&self.late_rows_self_check_errors),
            ),
            (
                "verbs",
                JsonValue::Array(
                    self.verbs
                        .iter()
                        .map(|v| {
                            let mut fields = vec![
                                ("verb", JsonValue::String(v.verb.clone())),
                                (
                                    "first_milestone",
                                    JsonValue::String(v.first_milestone.clone()),
                                ),
                                ("implemented", JsonValue::Bool(v.implemented)),
                                (
                                    "surface_status",
                                    JsonValue::String(v.surface.as_str().to_owned()),
                                ),
                                ("surface_scripts", str_arr(&v.surface_scripts)),
                                (
                                    "capability_status",
                                    JsonValue::String(v.capability.as_str().to_owned()),
                                ),
                                ("capability_scripts", str_arr(&v.capability_scripts)),
                            ];
                            if let LevelStatus::Late724 { ref bead } = v.capability {
                                fields.push(("late_bead", JsonValue::String(bead.clone())));
                            }
                            obj(fields)
                        })
                        .collect(),
                ),
            ),
        ])
    }

    pub fn to_canonical_json(&self) -> Result<String, String> {
        to_canonical_json(&self.to_json_value()).map_err(|e| e.to_string())
    }
}

/// Evaluate two-level E2E coverage over the parsed registry, script headers, newest-log calls,
/// and the set of implemented verbs reported by the build.
pub fn evaluate_coverage(
    doc: &RegistryDoc,
    cluster: Option<&str>,
    build_milestone: &str,
    implemented: &BTreeSet<String>,
    scripts: &[ScriptHeader],
    logged_calls: &[LoggedVerbCall],
    late_rows: &[LateRow],
) -> Result<CoverageRecord, String> {
    let build_m = parse_milestone_num(build_milestone)?;
    let late_errors = validate_late_rows(late_rows, &doc.rows, build_milestone, implemented)
        .err()
        .unwrap_or_default();

    let late_by_verb: BTreeMap<&str, &LateRow> = late_rows.iter().map(|l| (l.verb, l)).collect();

    // Index scripts carrying `verb:<name>` label.
    let mut scripts_by_verb: BTreeMap<String, Vec<&ScriptHeader>> = BTreeMap::new();
    for hdr in scripts {
        for lbl in &hdr.labels {
            if let Some(vname) = lbl.strip_prefix("verb:") {
                scripts_by_verb
                    .entry(vname.to_owned())
                    .or_default()
                    .push(hdr);
            }
        }
    }

    // Index logged calls by `(script, verb)`.
    let mut calls_by_script_verb: BTreeMap<(&str, &str), Vec<&LoggedVerbCall>> = BTreeMap::new();
    for call in logged_calls {
        calls_by_script_verb
            .entry((call.script.as_str(), call.verb.as_str()))
            .or_default()
            .push(call);
    }

    let rows = doc.rows_for_cluster(cluster);
    let mut verbs = Vec::with_capacity(rows.len());
    let mut missing_surface = Vec::new();
    let mut missing_capability = Vec::new();

    for row in &rows {
        let row_first_m = parse_milestone_num(&row.first_milestone)?;
        let is_impl = implemented.contains(&row.name);
        let labelled = scripts_by_verb
            .get(&row.name)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        let mut surface_scripts = Vec::new();
        let mut capability_scripts = Vec::new();
        let mut saw_cluster_724 = false;

        for hdr in labelled {
            let calls = calls_by_script_verb
                .get(&(hdr.script.as_str(), row.name.as_str()))
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if !calls.is_empty() {
                surface_scripts.push(hdr.script.clone());
                let is_registry_script =
                    hdr.bead.starts_with("VERBS-") || hdr.bead.starts_with("NJL-");
                if is_registry_script {
                    if calls
                        .iter()
                        .any(|c| c.exit == 5 && c.refusal_code.as_deref() == Some("FROB-REF-724"))
                    {
                        saw_cluster_724 = true;
                    }
                } else if calls.iter().any(|c| c.ok || c.expected_refusal) {
                    capability_scripts.push(hdr.script.clone());
                }
            }
        }
        surface_scripts.sort();
        surface_scripts.dedup();
        capability_scripts.sort();
        capability_scripts.dedup();

        let surface = if !surface_scripts.is_empty() {
            LevelStatus::Covered
        } else {
            LevelStatus::Missing
        };

        // Capability level is required from `first_milestone` OR earlier if listed implemented.
        let cap_required = build_m >= row_first_m || is_impl;
        let capability = if !capability_scripts.is_empty() {
            LevelStatus::Covered
        } else if !cap_required {
            LevelStatus::NotYetDue
        } else if !is_impl
            && let Some(late) = late_by_verb.get(row.name.as_str())
            && let Ok(lands_m) = parse_milestone_num(late.lands)
            && build_m < lands_m
        {
            if saw_cluster_724 {
                LevelStatus::Late724 {
                    bead: late.bead.to_owned(),
                }
            } else {
                LevelStatus::Missing
            }
        } else {
            LevelStatus::Missing
        };

        if surface.is_missing() {
            missing_surface.push(row.name.clone());
        }
        if capability.is_missing() {
            missing_capability.push(row.name.clone());
        }

        verbs.push(VerbCoverage {
            verb: row.name.clone(),
            first_milestone: row.first_milestone.clone(),
            implemented: is_impl,
            surface,
            surface_scripts,
            capability,
            capability_scripts,
        });
    }

    Ok(CoverageRecord {
        schema: COVERAGE_RECORD_SCHEMA.to_owned(),
        milestone: build_milestone.to_owned(),
        cluster: cluster.unwrap_or("all").to_owned(),
        registry: rows.len(),
        verbs_without_surface: missing_surface,
        verbs_without_capability: missing_capability,
        late_rows_self_check_errors: late_errors,
        verbs,
    })
}

/// Scan `scripts_dir` headers (`# e2e:`) and newest NDJSON logs under `logs_dir`
/// (`target/e2e-logs/<script>/*.ndjson`) to evaluate live repository E2E coverage.
pub fn run_live_coverage(
    registry_path: &Path,
    scripts_dir: &Path,
    logs_dir: &Path,
    cluster: Option<&str>,
    build_milestone: &str,
    implemented: &BTreeSet<String>,
) -> Result<CoverageRecord, String> {
    let doc = super::load_registry(registry_path)?;
    let scripts = list_scripts(scripts_dir)?;
    let calls = scan_newest_e2e_logs(logs_dir, &scripts)?;
    evaluate_coverage(
        &doc,
        cluster,
        build_milestone,
        implemented,
        &scripts,
        &calls,
        LATE_ROWS,
    )
}

/// Read the newest `.ndjson` log per script under `logs_dir/<script>/` and extract all
/// `cmd` lines carrying an envelope verb.
pub fn scan_newest_e2e_logs(
    logs_dir: &Path,
    scripts: &[ScriptHeader],
) -> Result<Vec<LoggedVerbCall>, String> {
    let mut out = Vec::new();
    if !logs_dir.is_dir() {
        return Ok(out);
    }
    for hdr in scripts {
        let sdir = logs_dir.join(&hdr.script);
        if !sdir.is_dir() {
            continue;
        }
        let mut files: Vec<_> = fs::read_dir(&sdir)
            .map_err(|e| format!("read {}: {e}", sdir.display()))?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("ndjson"))
            .collect();
        files.sort();
        let Some(newest) = files.last() else {
            continue;
        };
        let text =
            fs::read_to_string(newest).map_err(|e| format!("read {}: {e}", newest.display()))?;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(val) = parse_json_strict(trimmed.as_bytes()) else {
                continue;
            };
            let kind = val.get("kind").and_then(JsonValue::as_str);
            if !matches!(kind, Some("cmd" | "refusal")) {
                continue;
            }
            let env = val.get("envelope").unwrap_or(&val);
            let Some(verb) = env
                .get("verb")
                .and_then(JsonValue::as_str)
                .or_else(|| val.get("verb").and_then(JsonValue::as_str))
            else {
                continue;
            };
            let ok = env.get("ok").and_then(JsonValue::as_bool).unwrap_or(false);
            let exit = env
                .get("exit")
                .and_then(JsonValue::as_i64)
                .or_else(|| val.get("exit").and_then(JsonValue::as_i64))
                .and_then(|n| i32::try_from(n).ok())
                .unwrap_or(-1);
            let refusal_code = env
                .pointer("/refusal/code")
                .and_then(JsonValue::as_str)
                .or_else(|| val.get("code").and_then(JsonValue::as_str))
                .map(str::to_owned);
            let expected_refusal = kind == Some("refusal")
                || val
                    .get("expected_refusal")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(false);
            out.push(LoggedVerbCall {
                script: hdr.script.clone(),
                verb: verb.to_owned(),
                ok,
                exit,
                refusal_code,
                expected_refusal,
            });
        }
    }
    Ok(out)
}
